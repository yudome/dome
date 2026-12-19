use anyhow::Result;

#[cfg(feature = "mic")] mod mic;
#[cfg(feature = "mic")] pub use mic::Mic;
#[cfg(feature = "whisper")] mod ears;
#[cfg(feature = "whisper")] pub use ears::Ears;

pub const RATE: u32 = 16_000;

pub trait Stt: Send + Sync {
    fn transcribe(&self, pcm: &[f32]) -> Result<String>;
    fn done(&self, pcm: &[f32], silence: f32) -> bool;
}

pub fn resample(input: &[f32], channels: usize, rate: u32) -> Vec<f32> {
    let mono: Vec<f32> = input.chunks(channels.max(1)).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
    if rate == RATE || mono.is_empty() { return mono }
    let step = rate as f64 / RATE as f64;
    let n = (mono.len() as f64 / step) as usize;
    (0..n).map(|i| {
        let p = i as f64 * step;
        let (a, t) = (p as usize, (p - p.floor()) as f32);
        mono[a] * (1.0 - t) + mono.get(a + 1).copied().unwrap_or(mono[a]) * t
    }).collect()
}

pub fn level(s: &[f32]) -> f32 {
    if s.is_empty() { return 0.0 }
    ((s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt() * 4.0).min(1.0)
}

pub fn ended(segs: &[(f32, f32)], len: f32, silence: f32) -> bool {
    segs.last().is_some_and(|&(_, end)| len - end >= silence)
}

pub fn answer(text: &str, action: Option<&str>) -> Option<bool> {
    let words: Vec<String> = text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    let has = |l: &[&str]| words.iter().any(|w| l.contains(&w.as_str()));
    let no = has(&["no", "nope", "cancel", "stop", "dont", "don"]);
    let yes = has(&["yes", "yeah", "yep", "sure", "ok", "okay"]) || text.to_lowercase().contains("do it");
    match (yes, no) {
        (_, true) => Some(false),
        (true, false) => match action { Some(a) if !words.iter().any(|w| w == &a.to_lowercase()) => None, _ => Some(true) },
        _ => None,
    }
}

pub fn is_stop(text: &str) -> bool {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "stop")
}

pub fn load_wav_16k(path: &str) -> Result<Vec<f32>> {
    let b = std::fs::read(path)?;
    anyhow::ensure!(b.len() > 44 && &b[..4] == b"RIFF" && &b[8..12] == b"WAVE", "not a wav file");
    let ch = u16::from_le_bytes([b[22], b[23]]) as usize;
    let rate = u32::from_le_bytes([b[24], b[25], b[26], b[27]]);
    let data = b.windows(4).position(|w| w == b"data").ok_or_else(|| anyhow::anyhow!("no data chunk"))? + 8;
    let s: Vec<f32> = b[data..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    Ok(resample(&s, ch, rate))
}

#[cfg(all(test, feature = "mic"))]
mod mic_test {
    #[test]
    fn captures_from_the_default_input() {
        if std::env::var("DOME_TEST_MIC").is_err() { return }
        let m = crate::Mic::start().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let pcm = m.stop();
        assert!(pcm.len() > 30_000, "{}", pcm.len());
        assert!(crate::level(&pcm[..8000]) < 0.01, "silence first");
        assert!(crate::level(&pcm[17_000..33_000]) > 0.1, "then speech");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spoken_confirms() {
        assert_eq!(answer("Yes.", None), Some(true));
        assert_eq!(answer("yeah do it", None), Some(true));
        assert_eq!(answer("no, cancel that", None), Some(false));
        assert_eq!(answer("um what", None), None);
        assert_eq!(answer("yes", Some("destroy")), None, "risky needs the action word");
        assert_eq!(answer("Yes, destroy!", Some("destroy")), Some(true));
        assert_eq!(answer("yes no", None), Some(false), "any no wins");
        assert!(is_stop("Stop!") && !is_stop("stopwatch"));
    }
    #[test]
    fn resample_and_level() {
        let st: Vec<f32> = (0..96).flat_map(|i| [i as f32, i as f32]).collect();
        let r = resample(&st, 2, 48_000);
        assert_eq!(r.len(), 32);
        assert_eq!(r[1], 3.0);
        assert_eq!(level(&[0.0; 10]), 0.0);
        assert!(level(&[0.5; 10]) > 0.9);
    }
    #[test]
    fn end_of_speech() {
        assert!(!ended(&[], 3.0, 0.6), "no speech yet");
        assert!(!ended(&[(0.2, 2.8)], 3.0, 0.6));
        assert!(ended(&[(0.2, 2.0)], 3.0, 0.6));
    }
    #[test]
    fn reads_wav() {
        let d = std::env::temp_dir().join(format!("dome-{}.wav", std::process::id()));
        let samples: Vec<i16> = (0..48_00).map(|i| ((i as f32 * 0.1).sin() * 8000.0) as i16).collect();
        let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        b.extend(16u32.to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend(1u16.to_le_bytes());
        b.extend(48_000u32.to_le_bytes()); b.extend(96_000u32.to_le_bytes()); b.extend(2u16.to_le_bytes()); b.extend(16u16.to_le_bytes());
        b.extend(b"data"); b.extend((samples.len() as u32 * 2).to_le_bytes());
        for s in &samples { b.extend(s.to_le_bytes()) }
        std::fs::write(&d, b).unwrap();
        assert_eq!(load_wav_16k(d.to_str().unwrap()).unwrap().len(), 1600);
        std::fs::remove_file(d).unwrap();
    }
}
