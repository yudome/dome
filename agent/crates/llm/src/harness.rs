use dome_core::{Fault, Halt, Kind, Turn, Usage, serde_json::{self, Value}};
use genai::chat::{ChatRequest, ChatRole};
use std::{path::{Path, PathBuf}, process::Stdio, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::Command, time::timeout};

const CONFIG: &str = r#"{"autoupdate":false,"share":"disabled","permission":{"*":"ask"}}"#;
const QUIET: Duration = Duration::from_secs(60);
const RULE: &str = "Write the next assistant message now, as plain text: the one JSON object that the instructions ask for. The tools listed in the instructions all work and are how you see and do things on this computer: you use one by writing its JSON as your text, and its result comes back in the next message. Never make a function call yourself, not even one with the same name: those reach an empty folder and always fail.";

type Got<T> = std::result::Result<T, Fault>;

fn program(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain([home.join(".local/bin"), home.join(".opencode/bin")]).map(|d| d.join(name)).find_map(|p| p.canonicalize().ok().filter(|p| p.is_file()))
}

pub fn there() -> bool { program("opencode").is_some() && program("bwrap").is_some() }

pub fn words(req: &ChatRequest) -> String {
    let mut out = format!("<instructions>\n{}\n</instructions>\n", req.system.as_deref().unwrap_or(""));
    for m in &req.messages {
        let who = if m.role == ChatRole::Assistant { "assistant" } else { "user" };
        out += &format!("\n<{who}>\n{}\n</{who}>\n", m.content.joined_texts().unwrap_or_default());
    }
    out + "\n" + RULE
}

fn command(run: &Path, cage: &Path, dir: &Path, model: &str) -> Command {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let own = run.parent().unwrap_or(run);
    let mut c = Command::new(cage);
    c.args(["--die-with-parent", "--unshare-pid", "--new-session", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run/user", "--tmpfs"]).arg(home)
        .arg("--ro-bind").args([own, own]).arg("--bind").args([dir, Path::new("/tmp/lupa")]).args(["--chdir", "/tmp/lupa", "--"]).arg(run)
        .args(["run", "--standalone", "--archived", "--format", "json", "--model"]).arg(format!("opencode/{model}"));
    c.env_clear().envs(["PATH", "HOME", "LANG"].iter().filter_map(|k| Some((k, std::env::var_os(k)?)))).env("OPENCODE_CONFIG_CONTENT", CONFIG);
    for k in ["DATA", "CONFIG", "STATE", "CACHE"] { c.env(format!("XDG_{k}_HOME"), format!("/tmp/lupa/{}", k.to_lowercase())); }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    c
}

pub fn hear(t: &mut Turn, v: &Value) -> Got<bool> {
    match v["type"].as_str().unwrap_or("") {
        "step_start" => t.text.clear(),
        "text" => t.text += v["part"]["text"].as_str().unwrap_or(""),
        "step_finish" => {
            let n = |p: &str| v["part"]["tokens"].pointer(p).and_then(Value::as_u64).unwrap_or(0);
            t.usage += Usage { input: n("/input") + n("/cache/read"), output: n("/output") + n("/reasoning"), cached: n("/cache/read"), ..Default::default() };
            match v["part"]["reason"].as_str() { Some("tool-calls") => return Ok(false), Some("length") => t.stop = Halt::Cut, Some("content-filter") => t.stop = Halt::Refused, _ => {} }
            return Ok(true)
        }
        "error" => {
            let e = &v["error"];
            let kind = match e["status"].as_u64() { Some(401 | 403) => Kind::Key, Some(429) => Kind::Limit, Some(500..) => Kind::Outage, _ => Kind::Rejected };
            return Err(Fault::new(kind, format!("OpenCode: {}", e["message"].as_str().or(e["data"]["message"].as_str()).unwrap_or("no reason given"))))
        }
        _ => {}
    }
    Ok(false)
}

pub async fn ask(model: &str, id: &str, req: &ChatRequest) -> Got<Turn> {
    let unready = |e: String| Fault::new(Kind::Unready, e);
    let (Some(run), Some(cage)) = (program("opencode"), program("bwrap")) else { return Err(unready("OpenCode and bubblewrap are needed for this model".into())) };
    let dir = tempfile::tempdir().map_err(|e| unready(e.to_string()))?;
    let mut child = command(&run, &cage, dir.path(), model).spawn().map_err(|e| unready(format!("OpenCode: {e}")))?;
    let (mut to, from) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
    let said = words(req);
    let write = async move { let _ = to.write_all(said.as_bytes()).await; };
    let read = async {
        let (mut t, mut lines) = (Turn { by: id.into(), ..Default::default() }, BufReader::new(from).lines());
        loop {
            let line = timeout(QUIET, lines.next_line()).await.map_err(|_| Fault::new(Kind::TimedOut, ""))?;
            let Ok(Some(line)) = line else { return Err(Fault::new(Kind::Outage, "OpenCode stopped before the answer")) };
            if let Ok(v) = serde_json::from_str(&line) && hear(&mut t, &v)? { return Ok(t) }
        }
    };
    let (_, t) = tokio::join!(write, read);
    let _ = child.kill().await;
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_last_words_count_and_a_refusal_is_told() {
        let mut t = Turn::default();
        let step = |why: &str| json!({"type": "step_finish", "part": {"reason": why, "tokens": {"input": 10, "output": 2, "reasoning": 1, "cache": {"read": 5}}}});
        for (v, done) in [(json!({"type": "text", "part": {"text": "let me look"}}), false), (step("tool-calls"), false), (json!({"type": "step_start"}), false), (json!({"type": "text", "part": {"text": "{\"say\":\"hi\"}"}}), false), (step("stop"), true)] { assert_eq!(hear(&mut t, &v).unwrap(), done) }
        assert_eq!((t.text.as_str(), t.usage.input, t.usage.output, t.usage.cached), ("{\"say\":\"hi\"}", 30, 6, 10));
        let e = hear(&mut t, &json!({"type": "error", "error": {"status": 429, "message": "Free usage limit reached."}})).unwrap_err();
        assert!(e.kind == Kind::Limit);
    }

    #[test]
    fn the_home_folder_and_the_desktop_are_out_of_reach() {
        let c = command(Path::new("/opt/oc/opencode"), Path::new("/usr/bin/bwrap"), Path::new("/tmp/x"), "m-free");
        let args: Vec<String> = c.as_std().get_args().map(|a| a.to_string_lossy().into()).collect();
        let home = std::env::var("HOME").unwrap();
        for hidden in [home.as_str(), "/run/user", "/tmp"] { assert!(args.windows(2).any(|w| w == ["--tmpfs", hidden]), "{hidden}") }
        assert!(args.ends_with(&["--model".into(), "opencode/m-free".into()]) && !args.contains(&"--auto".into()));
    }
}
