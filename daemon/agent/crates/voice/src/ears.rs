use crate::{Hint, RATE, Spans, Stt};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{io::{BufRead, BufReader, Write}, path::PathBuf, process::{Child, ChildStdin, ChildStdout, Command, Stdio}};

pub struct Ears { child: Child, to: Option<ChildStdin>, from: BufReader<ChildStdout> }

fn python() -> PathBuf {
    let system = PathBuf::from("/etc/dome/speech/bin/python");
    if cfg!(target_os = "linux") && system.is_file() { return system }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("dome/speech/bin/python")
}

impl Ears {
    pub fn load(model: &str) -> Result<Self> { Self::start(&python(), include_str!("ears.py"), model) }

    fn start(python: &PathBuf, script: &str, model: &str) -> Result<Self> {
        let mut child = Command::new(python).args(["-I", "-c", script, model]).env("ORT_DISABLE_TELEMETRY", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
            .with_context(|| format!("{}: enable dome.features.speech on NixOS or provide a speech environment", python.display()))?;
        let mut ears = Ears { to: child.stdin.take(), from: BufReader::new(child.stdout.take().unwrap()), child };
        ears.reply()?;
        Ok(ears)
    }

    fn reply(&mut self) -> Result<Value> {
        let mut line = String::new();
        anyhow::ensure!(self.from.read_line(&mut line)? > 0, "the speech engine stopped");
        let v: Value = serde_json::from_str(&line)?;
        match v["error"].as_str() { Some(e) => anyhow::bail!("{e}"), None => Ok(v) }
    }

    fn ask(&mut self, mut order: Value, pcm: &[f32]) -> Result<Value> {
        order["n"] = pcm.len().into();
        let to = self.to.as_mut().unwrap();
        writeln!(to, "{order}")?;
        to.write_all(&pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>())?;
        to.flush()?;
        self.reply()
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.wait();
    }
}

impl Stt for Ears {
    fn spans(&mut self, pcm: &[f32]) -> Result<Spans> {
        if pcm.len() < RATE / 20 { return Ok(vec![]) }
        Ok(serde_json::from_value(self.ask(json!({"do":"spans"}), pcm)?["spans"].take())?)
    }

    fn text(&mut self, pcm: &[f32], h: &Hint) -> Result<(String, String)> {
        let v = self.ask(json!({"do":"text","lang":h.lang,"langs":h.langs,"words":h.words}), pcm)?;
        Ok((v["text"].as_str().unwrap_or("").into(), v["lang"].as_str().unwrap_or("en").into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_goes_over_whole_and_errors_come_back() {
        let script = "import sys,json,struct\nprint('{}',flush=True)\nwhile l:=sys.stdin.buffer.readline():\n o=json.loads(l); d=struct.unpack('<%df'%o['n'],sys.stdin.buffer.read(o['n']*4))\n print(json.dumps({'error':'bad'} if sys.argv[1]=='x' else {'spans':[[0,sum(d)]]} if o['do']=='spans' else {'text':o['words'],'lang':o['langs'][0]}),flush=True)";
        let python = PathBuf::from("python3");
        let mut e = Ears::start(&python, script, "m").unwrap();
        assert_eq!(e.spans(&vec![0.5; 1600]).unwrap(), [(0.0, 800.0)]);
        let hint = Hint { langs: vec!["es".into()], words: "año".into(), ..Default::default() };
        assert_eq!(e.text(&[0.0; 20000], &hint).unwrap(), ("año".into(), "es".into()));
        assert_eq!(Ears::start(&python, script, "x").unwrap().text(&[0.0], &hint).unwrap_err().to_string(), "bad");
        assert!(Ears::start(&python, "print('{\"error\":\"no GPU\"}')", "m").is_err_and(|e| e.to_string() == "no GPU"));
    }
}
