use dome_core::{Ctx, Out, Result, Tier, Tool, clip, home, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{collections::{HashSet, VecDeque}, os::unix::fs::MetadataExt, path::{Path, PathBuf}, process::Stdio, time::Duration};
use tokio::io::AsyncReadExt;

const MOST: u64 = 12_000;
const FOLDERS: usize = 2000;
const COVERS: usize = 400;

#[derive(Deserialize, JsonSchema)]
pub struct Bash {
    command: String,
    /// True when it must change something or use the network. The user must say yes each time. To move, rename or edit files use files, which can be undone
    #[serde(default)] change: bool,
}

fn entries(dir: &Path) -> impl Iterator<Item = (PathBuf, bool)> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| (e.path(), e.file_name().to_string_lossy().starts_with('.'))) }

fn hidden(home: &Path, at: &Path, named: Vec<PathBuf>) -> Vec<PathBuf> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.into());
    let (home, at) = (&*real(home), &*real(at));
    let normal = |p: &Path| (p.is_dir() || p.is_file()) && !home.starts_with(p) && !at.starts_with(p);
    let mut all: Vec<PathBuf> = entries(home).filter(|e| e.1).filter_map(|e| e.0.canonicalize().ok()).filter(|p| normal(p)).collect();
    let (most, mut met) = (all.len() + COVERS, HashSet::new());
    let mut next: VecDeque<(PathBuf, u64)> = [home.into(), at.into()].into_iter().chain(named).filter_map(|p: PathBuf| { let dev = p.metadata().ok()?.dev(); Some((p, dev)) }).collect();
    while let Some((dir, dev)) = next.pop_front() && met.len() < FOLDERS {
        if !met.insert(dir.clone()) { continue }
        for (path, dot) in entries(&dir) {
            let Ok(m) = path.symlink_metadata() else { continue };
            if !dot { if m.is_dir() && m.dev() == dev { next.push_back((path, dev)) } continue }
            if dir == home || all.len() >= most { continue }
            if !m.is_symlink() { if normal(&path) { all.push(path) } continue }
            if let Ok(p) = path.canonicalize() && p.is_file() && (p.starts_with(home) || p.starts_with(at)) { all.push(p) }
        }
    }
    all
}

fn named(cx: &Ctx, home: &Path, command: &str) -> Vec<PathBuf> {
    command.replace("$HOME", "~").split(|c: char| c.is_whitespace() || "'\"=;|&<>(){}".contains(c)).filter(|w| !w.is_empty()).take(50).filter_map(|w| {
        let p = crate::path(cx, w).canonicalize().ok()?;
        let p = if p.is_dir() { p } else { p.parent()?.into() };
        ([home, &cx.cwd].iter().any(|r| p.starts_with(r)) || ["/run/media", "/mnt", "/media"].iter().any(|r| p.starts_with(r))).then_some(p).filter(|p| !p.strip_prefix(home).unwrap_or(p).iter().any(|c| c.to_string_lossy().starts_with('.')))
    }).collect()
}

fn cage(home: &Path, cwd: &Path, named: Vec<PathBuf>) -> Vec<String> {
    let mut a: Vec<String> = ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run", "--unshare-all", "--die-with-parent", "--new-session", "--clearenv"].map(String::from).into();
    if Path::new("/run/media").is_dir() { a.extend(["--ro-bind", "/run/media", "/run/media"].map(String::from)) }
    let at = if cwd.to_string_lossy().contains("/.") { home } else { cwd };
    for p in [home, at] { a.extend(["--ro-bind".into(), p.display().to_string(), p.display().to_string()]) }
    for p in hidden(home, at, named) {
        a.extend(if p.is_dir() { vec!["--tmpfs".into()] } else { vec!["--ro-bind".into(), "/dev/null".into()] });
        a.push(p.display().to_string());
    }
    for (k, v) in [("HOME", home.display().to_string()), ("PATH", "/usr/bin:/bin".into()), ("LANG", "C.UTF-8".into())].into_iter().chain(folders()) { a.extend(["--setenv".into(), k.into(), v]) }
    a.extend(["--chdir".into(), at.display().to_string()]);
    a
}

fn folders() -> impl Iterator<Item = (&'static str, String)> {
    ["DOWNLOAD", "DOCUMENTS", "PICTURES", "MUSIC", "VIDEOS", "DESKTOP"].into_iter().filter_map(|n| Some((n, crate::user_dir(n)?.display().to_string())))
}

struct Family(i32);

impl Drop for Family { fn drop(&mut self) { if self.0 > 1 { unsafe { libc::kill(-self.0, libc::SIGKILL); } } } }

impl Tool for Bash {
    const NAME: &'static str = "bash";
    const DESC: &'static str = "Run a terminal command. It can look at files and the system but change nothing, without network. Hidden files are covered, but not deep inside big folders. For files prefer files, which can be undone.";
    fn reads(&self) -> bool { !self.change }
    fn tier(&self, _: &Ctx) -> Tier { if self.change { Tier::Confirm } else { Tier::Auto } }
    fn say(&self) -> String { if self.change { format!("Run `{}`", self.command) } else { format!("look: `{}`", self.command) } }
    async fn run(self, cx: Ctx) -> Result<Out> {
        if self.change && cx.input().is_ok() { crate::daemon::changeable(&yudae_client::Client::new(crate::daemon::socket())).await? }
        let mut c = tokio::process::Command::new(if self.change { "bash" } else { "bwrap" });
        if !self.change {
            let (cx, command) = (cx.clone(), self.command.clone());
            c.args(tokio::task::spawn_blocking(move || cage(&home(), &cx.cwd, named(&cx, &home(), &command))).await?).arg("bash");
        }
        let secs = if self.change { 120 } else { 20 };
        let mut child = c.args(["-c", &format!("exec 2>&1\n{}", self.command)]).envs(folders()).env_remove("CREDENTIALS_DIRECTORY").current_dir(&cx.cwd)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).process_group(0).spawn()?;
        let mut family = Family(child.id().map_or(0, |id| id as i32));
        let (mut raw, out) = (vec![], child.stdout.take().unwrap());
        let code = tokio::time::timeout(Duration::from_secs(secs), async {
            let mut out = out.take(MOST);
            out.read_to_end(&mut raw).await?;
            if self.change { tokio::io::copy(&mut out.into_inner(), &mut tokio::io::sink()).await?; }
            else if raw.len() as u64 == MOST { child.start_kill()?; child.wait().await?; return Ok(0) }
            Ok::<_, std::io::Error>(child.wait().await?.code().unwrap_or(-1))
        }).await.map_err(|_| anyhow::anyhow!("timed out after {secs} s"))??;
        family.0 = 0;
        let raw = String::from_utf8_lossy(&raw);
        anyhow::ensure!(!raw.contains("PRIVATE KEY"), "refused: that shows a private key");
        let text = clip(&dome_memory::redact(&raw), 120);
        anyhow::ensure!(!self.change || code == 0, "exit {code}\n{text}");
        Ok(match (code, text.is_empty()) { (0, true) => "no output".into(), (0, false) => text, _ => format!("exit {code}\n{text}") }.into())
    }
}
register!(Bash);

#[cfg(test)]
mod tests {
    use crate::testing::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_stopped_command_takes_its_children_along_and_a_finished_one_does_not() {
        let cx = cx("bash-family");
        let pid = |f: &str| std::fs::read_to_string(cx.cwd.join(f)).ok().filter(|p| p.ends_with('\n'))?.trim().parse::<i32>().ok();
        let zombie = |p: i32| std::fs::read_to_string(format!("/proc/{p}/stat")).is_ok_and(|s| s.rsplit(") ").next().is_some_and(|s| s.starts_with('Z')));
        let alive = |p: i32| unsafe { libc::kill(p, 0) == 0 } && !zombie(p);
        run(&cx, "bash", json!({"command": "sleep 30 >/dev/null 2>&1 & echo $! > kept", "change": true})).await.unwrap();
        let kept = pid("kept").unwrap();
        tokio::select! {
            _ = run(&cx, "bash", json!({"command": "sleep 30 & echo $! > child; wait", "change": true})) => panic!("it ended"),
            _ = async { while pid("child").is_none() { tokio::time::sleep(std::time::Duration::from_millis(10)).await } } => {}
        }
        let child = pid("child").unwrap();
        for _ in 0..100 { if !alive(child) { break } tokio::time::sleep(std::time::Duration::from_millis(20)).await }
        let left = alive(kept);
        unsafe { libc::kill(kept, libc::SIGKILL); }
        assert!(!alive(child) && left);
    }

    #[test]
    fn hidden_files_are_found_below_home_and_devices_are_left_alone() {
        let cx = cx("bash-hidden");
        let home = cx.cwd.canonicalize().unwrap();
        for d in ["work/app/.git", "work/.cache", ".config/a", "shared"] { std::fs::create_dir_all(home.join(d)).unwrap() }
        for f in ["work/.env", "work/app/.env", "work/app/a.txt", "shared/env", ".top"] { std::fs::write(home.join(f), "x").unwrap() }
        for (to, at) in [("/dev/null", ".bash_history"), ("/dev/null", "work/.null"), ("../shared/env", "work/.linked"), ("../shared", "work/.folder"), (".", ".self"), ("/usr/bin/env", "work/.tool")] { std::os::unix::fs::symlink(to, home.join(at)).unwrap() }
        let mut got: Vec<String> = super::hidden(&home, &home.join("work"), vec![]).iter().map(|p| p.strip_prefix(&home).unwrap_or(p).display().to_string()).collect();
        got.sort();
        assert_eq!(got, [".config", ".top", "shared/env", "work/.cache", "work/.env", "work/app/.env", "work/app/.git"]);
        let cx = dome_core::Ctx { cwd: home.clone(), ..cx };
        assert_eq!(super::named(&cx, &home, "cat 'work/app/a.txt' shared /etc .config/a nope"), [home.join("work/app"), home.join("shared")]);
    }

    #[cfg(target_os = "linux")]
    use dome_core::{Tier, home};

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn looking_is_locked_in_and_changing_asks() {
        let cx = cx("bash");
        std::fs::write(cx.cwd.join("a.txt"), "one\ntwo\n").unwrap();
        let (tier, out) = run(&cx, "bash", json!({"command": "rm a.txt", "change": true})).await.unwrap();
        assert_eq!((tier, out.text.as_str(), cx.cwd.join("a.txt").exists()), (Tier::Confirm, "no output", false));
        if std::process::Command::new("bwrap").args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run", "--unshare-all", "true"]).status().map_or(true, |s| !s.success()) { return }
        let go = async |s: &str| run(&cx, "bash", json!({"command": s})).await.map(|r| { assert_eq!(r.0, Tier::Auto); r.1.text });
        assert_eq!(go("n=$(echo x | wc -l); echo $n; false || echo b >&2").await.unwrap().trim(), "1\nb");
        assert!(go("exit 3").await.unwrap().starts_with("exit 3"));
        let hidden = home().join(".bash-test");
        std::fs::write(&hidden, "hush").unwrap();
        std::fs::write(cx.cwd.join(".env"), "hush").unwrap();
        let _ = std::os::unix::fs::symlink("/dev/null", home().join(".null-test"));
        let seen = go("cat ~/bash/.env; ls /none 2>/dev/null; echo ok").await.unwrap();
        assert!(seen.trim().ends_with("\nok") && seen.contains("Permission denied") && !seen.contains("hush") && !seen.contains("/none"), "{seen}");
        let seen = go("cat ~/.bash-test; touch ~/made; rm ~/.bash-test; ls /run; cat < /dev/tcp/1.1.1.1/53; env").await.unwrap();
        std::fs::remove_file(&hidden).expect("still there");
        assert!(!seen.contains("hush") && !home().join("made").exists() && !seen.contains("CREDENTIALS") && !seen.contains("yudaemond.sock"), "{seen}");
        assert!(go("echo -----BEGIN PRIVATE KEY-----").await.is_err());
        assert!(go("yes").await.unwrap().len() <= 12_100);
    }
}
