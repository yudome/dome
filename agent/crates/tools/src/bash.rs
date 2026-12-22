use dome_core::{Ctx, Out, Result, Tier, Tool, clip, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize, JsonSchema)]
pub struct Bash { cmd: String, timeout_s: Option<u64> }

const READ_ONLY: &[&str] = &["ls", "cat", "head", "tail", "wc", "grep", "rg", "fd", "file", "stat", "du", "df", "pwd",
    "echo", "date", "which", "uname", "whoami", "free", "uptime", "lsblk", "ps", "pgrep", "realpath", "basename", "dirname", "tree"];

pub fn read_only(cmd: &str) -> bool {
    let first = cmd.split_whitespace().next().unwrap_or("");
    READ_ONLY.contains(&first) && !cmd.contains(['>', ';', '&', '`', '$', '(', '\n']) &&
        cmd.split('|').all(|p| p.split_whitespace().next().is_some_and(|w| READ_ONLY.contains(&w)))
}

impl Tool for Bash {
    const NAME: &'static str = "bash";
    const DESC: &'static str = "Run a bash command in the current folder (30 s timeout, output clipped).";
    fn reads(&self) -> bool { read_only(&self.cmd) }
    fn tier(&self, _: &Ctx) -> Tier { if read_only(&self.cmd) { Tier::Auto } else { Tier::Confirm } }
    fn say(&self) -> String { format!("Run `{}`", self.cmd) }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let child = tokio::process::Command::new("bash").arg("-c").arg(&self.cmd).current_dir(&cx.cwd)
            .stdin(std::process::Stdio::null()).kill_on_drop(true).output();
        let o = tokio::time::timeout(Duration::from_secs(self.timeout_s.unwrap_or(30)), child).await
            .map_err(|_| anyhow::anyhow!("timed out"))??;
        let mut s = String::from_utf8_lossy(&o.stdout).to_string();
        s.push_str(&String::from_utf8_lossy(&o.stderr));
        let code = o.status.code().unwrap_or(-1);
        Ok(format!("{}{}", if code == 0 { String::new() } else { format!("exit {code}\n") }, clip(&s, 60)).into())
    }
}
register!(Bash);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;
    #[test]
    fn allowlist() {
        assert!(read_only("ls -la ~/Downloads") && read_only("cat a | grep x | wc -l"));
        assert!(!read_only("rm -rf /") && !read_only("ls; rm x") && !read_only("cat a > b") && !read_only("echo $(rm x)") && !read_only("ls | sh"));
    }
    #[tokio::test]
    async fn runs_with_cap_and_timeout() {
        let cx = cx("bash");
        let (t, o) = run(&cx, "bash", serde_json::json!({"cmd":"pwd"})).await.unwrap();
        assert_eq!((t, o.text.trim()), (Tier::Auto, cx.cwd.canonicalize().unwrap().to_str().unwrap()));
        let (t, o) = run(&cx, "bash", serde_json::json!({"cmd":"seq 1 200; exit 3"})).await.unwrap();
        assert_eq!(t, Tier::Confirm);
        assert!(o.text.starts_with("exit 3\n1\n") && o.text.contains("140 lines hidden"), "{}", o.text);
        assert!(run(&cx, "bash", serde_json::json!({"cmd":"sleep 5","timeout_s":1})).await.is_err());
    }
}
