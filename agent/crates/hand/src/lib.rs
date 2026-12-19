use base64::Engine as _;
use dome_core::{Act, Element, Img, Input, Rect, Result, Screen, Window};
use dome_eyes::Engine;
use futures::future::BoxFuture;
use serde_json::Value;
use std::{path::PathBuf, sync::Mutex};
use tokio::{io::AsyncWriteExt, net::UnixStream, process::Command};

pub fn hypr_dir() -> PathBuf {
    let rt = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let hypr = rt.join("hypr");
    match std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        Ok(sig) if !sig.is_empty() => hypr.join(sig),
        _ => newest_instance(&hypr).unwrap_or(hypr),
    }
}

pub fn newest_instance(hypr: &std::path::Path) -> Option<PathBuf> {
    std::fs::read_dir(hypr).ok()?.flatten().map(|e| e.path()).filter(|p| p.join(".socket.sock").exists())
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
}
pub fn plugin_socket() -> PathBuf { hypr_dir().join(".socket.sock") }
pub fn event_socket() -> PathBuf { hypr_dir().join(".socket2.sock") }

pub async fn plugin(sock: &PathBuf, cmd: &str) -> Result<String> {
    let mut s = UnixStream::connect(sock).await?;
    s.write_all(format!("/{cmd}").as_bytes()).await?;
    let mut out = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut s, &mut out).await?;
    anyhow::ensure!(out.trim() == "ok", "dome-hypr: {}", out.trim());
    Ok(out)
}

pub fn command(win: &str, act: &Act) -> Option<String> {
    Some(match act {
        Act::Click { x, y, button } => format!("dome click {win} {x} {y} {button}"),
        Act::Scroll { x, y, dy } => format!("dome scroll {win} {x} {y} {dy}"),
        Act::Key { combo } => format!("dome key {win} {combo}"),
        Act::Focus => format!("dome focus {win}"),
        Act::Border { color } => format!("dome border {win} {}", color.as_deref().unwrap_or("none")),
        Act::Type { text } if !text.contains('\n') => format!("dome type {win} {text}"),
        Act::Type { .. } => return None,
    })
}

async fn sh(cmd: &str, args: &[&str]) -> Result<Vec<u8>> {
    let o = Command::new(cmd).args(args).output().await?;
    anyhow::ensure!(o.status.success(), "{cmd}: {}", String::from_utf8_lossy(&o.stderr).trim());
    Ok(o.stdout)
}

pub fn parse_clients(j: &str) -> Result<Vec<Window>> {
    let v: Vec<Value> = serde_json::from_str(j)?;
    Ok(v.iter().filter(|c| c["mapped"].as_bool().unwrap_or(true)).map(|c| Window {
        id: c["address"].as_str().unwrap_or_default().into(),
        class: c["class"].as_str().unwrap_or_default().into(),
        title: c["title"].as_str().unwrap_or_default().into(),
        at: Rect { x: c["at"][0].as_i64().unwrap_or(0) as i32, y: c["at"][1].as_i64().unwrap_or(0) as i32,
            w: c["size"][0].as_i64().unwrap_or(0) as i32, h: c["size"][1].as_i64().unwrap_or(0) as i32 },
        focused: c["focusHistoryID"].as_i64() == Some(0),
    }).collect())
}

pub fn wtype_args(combo: &str) -> Vec<String> {
    let parts: Vec<&str> = combo.split('+').collect();
    let (mods, key) = parts.split_at(parts.len() - 1);
    let m: Vec<String> = mods.iter().map(|m| match m.to_lowercase().as_str() { "super" | "win" | "meta" => "logo".into(), x => x.to_string() }).collect();
    let mut a = vec![];
    for x in &m { a.extend(["-M".to_string(), x.clone()]) }
    a.extend(["-k".to_string(), key[0].to_string()]);
    for x in m.iter().rev() { a.extend(["-m".to_string(), x.clone()]) }
    a
}

pub fn is_terminal(class: &str) -> bool {
    let c = class.to_lowercase();
    ["ghostty", "kitty", "foot", "alacritty", "wezterm", "konsole", "terminal", "dome.harness"].iter().any(|t| c.contains(t))
}

pub struct Desk { pub engine: Mutex<Engine>, pub sock: PathBuf, plugin: tokio::sync::OnceCell<bool> }

impl Desk {
    pub fn new(engine: Engine) -> Self { Self::with_socket(engine, plugin_socket()) }
    pub fn with_socket(engine: Engine, sock: PathBuf) -> Self { Desk { engine: Mutex::new(engine), sock, plugin: Default::default() } }

    pub async fn has_plugin(&self) -> bool { *self.plugin.get_or_init(|| async { plugin(&self.sock, "dome ping").await.is_ok() }).await }

    async fn windows_now(&self) -> Result<Vec<Window>> { parse_clients(&String::from_utf8(sh("hyprctl", &["clients", "-j"]).await?)?) }

    async fn window(&self, id: Option<&str>) -> Result<Window> {
        let ws = self.windows_now().await?;
        ws.into_iter().find(|w| id.map_or(w.focused, |i| w.id == i || w.class == i)).ok_or_else(|| anyhow::anyhow!("no such window"))
    }

    async fn paste(&self, win: &str, text: &str) -> Result<()> {
        let old = sh("wl-paste", &["--no-newline"]).await.ok();
        let mut c = Command::new("wl-copy").stdin(std::process::Stdio::piped()).spawn()?;
        c.stdin.take().unwrap().write_all(text.as_bytes()).await?;
        c.wait().await?;
        let class = self.window(Some(win)).await.map(|w| w.class).unwrap_or_default();
        self.send(win, Act::Key { combo: if is_terminal(&class) { "ctrl+shift+v" } else { "ctrl+v" }.into() }).await?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        if let Some(o) = old {
            let mut c = Command::new("wl-copy").stdin(std::process::Stdio::piped()).spawn()?;
            c.stdin.take().unwrap().write_all(&o).await?;
            c.wait().await?;
        }
        Ok(())
    }

    async fn act_now(&self, win: &str, act: Act) -> Result<()> {
        if let Act::Type { text } = &act && (text.chars().count() > 200 || text.contains('\n')) { return self.paste(win, text).await }
        self.send(win, act).await
    }

    async fn send(&self, win: &str, act: Act) -> Result<()> {
        if self.has_plugin().await && let Some(c) = command(win, &act) { return plugin(&self.sock, &c).await.map(|_| ()) }
        sh("hyprctl", &["dispatch", "focuswindow", &format!("address:{win}")]).await?;
        match act {
            Act::Type { text } => { sh("wtype", &["--", &text]).await?; }
            Act::Key { combo } => { sh("wtype", &wtype_args(&combo).iter().map(String::as_str).collect::<Vec<_>>()).await?; }
            Act::Focus | Act::Border { .. } => {}
            _ => anyhow::bail!("clicks need the dome-hypr plugin"),
        }
        Ok(())
    }
}

impl Screen for Desk {
    fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>> { Box::pin(self.windows_now()) }
    fn look<'a>(&'a self, win: Option<&'a str>) -> BoxFuture<'a, Result<(Img, Vec<Element>, Window)>> {
        Box::pin(async move {
            let w = self.window(win).await?;
            let g = format!("{},{} {}x{}", w.at.x, w.at.y, w.at.w, w.at.h);
            let png = sh("grim", &["-g", &g, "-t", "png", "-"]).await?;
            let img = image::load_from_memory(&png)?.to_rgb8();
            let seen = self.engine.lock().unwrap().see(&w.id, &img)?;
            let els = seen.els.into_iter().map(|mut e| { e.at.x += w.at.x; e.at.y += w.at.y; e }).collect();
            let b64 = base64::engine::general_purpose::STANDARD.encode(dome_eyes::png(&seen.marked)?);
            Ok((Img { mime: "image/png".into(), b64 }, els, w))
        })
    }
}

impl Input for Desk {
    fn act<'a>(&'a self, win: &'a str, act: Act) -> BoxFuture<'a, Result<()>> { Box::pin(self.act_now(win, act)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_hyprctl_clients() {
        let j = r#"[{"address":"0x55d1","mapped":true,"at":[10,40],"size":[800,600],"class":"thunar","title":"Home","focusHistoryID":0},
                    {"address":"0x77","mapped":false,"at":[0,0],"size":[1,1],"class":"x","title":"","focusHistoryID":3}]"#;
        let w = parse_clients(j).unwrap();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0], Window { id: "0x55d1".into(), class: "thunar".into(), title: "Home".into(), at: Rect { x: 10, y: 40, w: 800, h: 600 }, focused: true });
    }
    #[test]
    fn finds_hyprland_without_its_env() {
        let d = tempfile::tempdir().unwrap();
        for (i, sig) in ["old", "new"].iter().enumerate() {
            let p = d.path().join(sig);
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join(".socket.sock"), "").unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + i as u64);
            std::fs::File::open(&p).unwrap().set_modified(t).unwrap();
        }
        std::fs::create_dir(d.path().join("stale")).unwrap();
        assert_eq!(newest_instance(d.path()).unwrap(), d.path().join("new"));
    }

    #[test]
    fn combos_for_wtype() {
        assert_eq!(wtype_args("ctrl+shift+v"), ["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"]);
        assert_eq!(wtype_args("Return"), ["-k", "Return"]);
        assert!(is_terminal("com.mitchellh.ghostty") && !is_terminal("thunar"));
    }
    #[tokio::test]
    async fn sends_acts_to_plugin_command() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join(".socket.sock");
        let l = tokio::net::UnixListener::bind(&sock).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move { loop {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 512];
            let n = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await.unwrap();
            let cmd = String::from_utf8_lossy(&buf[..n]).to_string();
            let reply = if cmd.starts_with("/dome scroll") { "err: no window" } else { "ok" };
            tx.send(cmd).unwrap();
            s.write_all(reply.as_bytes()).await.unwrap();
        }});
        let desk = Desk::with_socket(Engine::new(Box::new(dome_eyes::Blobs), None), sock);
        desk.act("0x1", Act::Click { x: 5, y: 6, button: 0 }).await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), "/dome ping");
        assert_eq!(rx.recv().await.unwrap(), "/dome click 0x1 5 6 0");
        desk.act("0x1", Act::Border { color: Some("rgb(ff55aa)".into()) }).await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), "/dome border 0x1 rgb(ff55aa)");
        assert!(desk.act("0x1", Act::Scroll { x: 0, y: 0, dy: 1 }).await.unwrap_err().to_string().contains("no window"));
    }
}
