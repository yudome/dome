use crate::RATE;
use anyhow::Result;
use std::{io::Read, os::unix::net::UnixStream, path::Path, process::{Child, Command, Stdio}, sync::mpsc::Sender, time::Duration};

pub enum Mic { Here(Child), Far(UnixStream) }

impl Drop for Mic { fn drop(&mut self) { match self { Mic::Here(c) => { let _ = c.kill(); let _ = c.wait(); } Mic::Far(s) => { let _ = s.shutdown(std::net::Shutdown::Both); } } } }

pub fn floats(raw: &[u8]) -> Vec<f32> { raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).map(|v| if v.is_finite() { v } else { 0.0 }).collect() }

impl Mic {
    pub fn open<T: Send + 'static>(device: &str, output: bool, tx: Sender<T>, wrap: impl Fn(Option<Vec<f32>>) -> T + Send + 'static) -> Result<Self> {
        if device.starts_with('/') {
            let s = UnixStream::connect(device)?;
            hear(s.try_clone()?, tx, wrap);
            return Ok(Mic::Far(s));
        }
        let mut c = Command::new("pw-record");
        c.args(["--raw", "--rate", "16000", "--channels", "1", "--format", "f32", "--latency", "20ms", "--media-role", "Communication"]);
        if !device.is_empty() { c.args(["--target", device]); }
        if output { c.args(["-P", "{ stream.capture.sink = true }"]); }
        let mut child = c.arg("-").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        hear(child.stdout.take().unwrap(), tx, wrap);
        Ok(Mic::Here(child))
    }
}

fn hear<T: Send + 'static>(mut out: impl Read + Send + 'static, tx: Sender<T>, wrap: impl Fn(Option<Vec<f32>>) -> T + Send + 'static) {
    std::thread::spawn(move || {
        let mut buf = [0u8; RATE / 50 * 4];
        while out.read_exact(&mut buf).is_ok() { if tx.send(wrap(Some(floats(&buf)))).is_err() { return } }
        let _ = tx.send(wrap(None));
    });
}

pub struct File { child: Option<Child>, wav: Vec<f32>, at: usize }

impl Drop for File { fn drop(&mut self) { if let Some(c) = &mut self.child { let _ = c.kill(); let _ = c.wait(); } } }

impl File {
    pub fn open(path: &str) -> Result<Self> {
        anyhow::ensure!(Path::new(path).is_file(), "NoFile");
        if let Ok(wav) = wav(path) { return Ok(File { child: None, wav, at: 0 }) }
        let child = Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-i", path, "-vn", "-f", "f32le", "-ac", "1", "-ar", "16000", "-"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| anyhow::anyhow!("NoDecoder"))?;
        Ok(File { child: Some(child), wav: vec![], at: 0 })
    }

    pub fn read(&mut self) -> Result<Option<Vec<f32>>> {
        let Some(c) = &mut self.child else {
            let end = (self.at + RATE).min(self.wav.len());
            let part = self.wav[self.at..end].to_vec();
            self.at = end;
            return Ok((!part.is_empty()).then_some(part));
        };
        let mut buf = vec![];
        c.stdout.as_mut().unwrap().take(RATE as u64 * 4).read_to_end(&mut buf)?;
        if buf.is_empty() { anyhow::ensure!(c.wait()?.success(), "BadAudio"); return Ok(None) }
        Ok(Some(floats(&buf)))
    }
}

fn wav(path: &str) -> Result<Vec<f32>> {
    let mut f = std::fs::File::open(path)?;
    let mut head = [0u8; 12];
    f.read_exact(&mut head)?;
    anyhow::ensure!(&head[..4] == b"RIFF" && &head[8..] == b"WAVE" && f.metadata()?.len() < 64 << 20, "BadAudio");
    let mut b = vec![];
    f.read_to_end(&mut b)?;
    let (mut at, mut fmt) = (0, None);
    while at + 8 <= b.len() {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into()?) as usize;
        let body = &b[at + 8..(at + 8 + n).min(b.len())];
        if &b[at..at + 4] == b"fmt " && body.len() >= 16 { fmt = Some((u16::from_le_bytes([body[0], body[1]]), u16::from_le_bytes([body[2], body[3]]), u32::from_le_bytes(body[4..8].try_into()?), u16::from_le_bytes([body[14], body[15]]))) }
        if &b[at..at + 4] == b"data" {
            anyhow::ensure!(matches!(fmt, Some((1, 1, 16_000, 16))), "BadAudio");
            return Ok(body.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect());
        }
        at += 8 + n + n % 2;
    }
    anyhow::bail!("BadAudio")
}

pub const RETRY: Duration = Duration::from_millis(400);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_from_another_computer_comes_in_through_a_socket() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("m.sock");
        let l = std::os::unix::net::UnixListener::bind(&at).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _mic = Mic::open(at.to_str().unwrap(), false, tx, |p| p).unwrap();
        let mut s = l.accept().unwrap().0;
        std::io::Write::write_all(&mut s, &0.5f32.to_le_bytes().repeat(RATE / 50)).unwrap();
        assert_eq!(rx.recv().unwrap(), Some(vec![0.5; RATE / 50]));
        drop(s);
        assert_eq!(rx.recv().unwrap(), None);
    }

    pub fn make(rate: u32, n: usize) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt ".to_vec();
        b.extend(16u32.to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend(1u16.to_le_bytes());
        b.extend(rate.to_le_bytes()); b.extend((rate * 2).to_le_bytes()); b.extend(2u16.to_le_bytes()); b.extend(16u16.to_le_bytes());
        b.extend(b"data"); b.extend((n as u32 * 2).to_le_bytes());
        b.extend(std::iter::repeat_n(8192i16.to_le_bytes(), n).flatten());
        b
    }

    #[test]
    fn plain_wavs_need_no_decoder_and_a_missing_file_says_so() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.wav");
        std::fs::write(&p, make(16_000, 24_000)).unwrap();
        let mut f = File::open(p.to_str().unwrap()).unwrap();
        assert_eq!((f.read().unwrap().unwrap().len(), f.read().unwrap().unwrap().len(), f.read().unwrap()), (16_000, 8_000, None));
        std::fs::write(&p, make(48_000, 10)).unwrap();
        assert!(wav(p.to_str().unwrap()).is_err(), "other rates go to the decoder");
        assert_eq!(File::open("/nope.wav").err().unwrap().to_string(), "NoFile");
        assert_eq!(floats(&f32::NAN.to_le_bytes()), [0.0]);
    }
}
