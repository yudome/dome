use dome_core::{Element, Rect, Result, Screen, View, Window};
use dome_eyes::Engine;
use futures::future::BoxFuture;
use image::RgbImage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, sync::{Arc, Mutex, MutexGuard}, time::{Duration, Instant}};
use tokio::io::AsyncBufReadExt;
use yudae_client::{Client, Reply};

mod tree;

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
pub fn event_socket() -> PathBuf { hypr_dir().join(".socket2.sock") }

const SETTLE: usize = 8;

#[derive(Deserialize)]
struct Frame { path: PathBuf, width: u32, height: u32, frame: u64, mark: String, #[serde(default)] pid: u32, window: Window }

fn load(f: &Frame) -> Result<RgbImage> {
    let raw = std::fs::read(&f.path);
    let _ = std::fs::remove_file(&f.path);
    let raw = raw?;
    anyhow::ensure!(raw.len() == f.width as usize * f.height as usize * 4, "the frame has a wrong size");
    let rgb = raw.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    RgbImage::from_raw(f.width, f.height, rgb).ok_or_else(|| anyhow::anyhow!("the frame has a wrong size"))
}

pub fn logical(els: Vec<Element>, px: (u32, u32), win: &Rect) -> Vec<Element> {
    let (sx, sy) = (win.w as f32 / px.0.max(1) as f32, win.h as f32 / px.1.max(1) as f32);
    let r = |v: i32, s: f32| (v as f32 * s).round() as i32;
    els.into_iter().map(|e| Element { at: Rect { x: r(e.at.x, sx), y: r(e.at.y, sy), w: r(e.at.w, sx).max(1), h: r(e.at.h, sy).max(1) }, ..e }).collect()
}

pub struct Desk { engine: Arc<Mutex<Engine>>, client: Client, marks: Mutex<HashMap<String, String>>, tree: tree::Tree }

impl Desk {
    pub fn new(engine: Engine, sock: PathBuf) -> Self { Desk { engine: Arc::new(Mutex::new(engine)), client: Client::new(sock), marks: Mutex::default(), tree: Default::default() } }

    async fn read(&self, action: &str, args: Value) -> Result<Value> {
        let cat = self.client.commands().await?;
        let cmd = cat.commands.get(action).ok_or_else(|| anyhow::anyhow!("{action} is unavailable in this yudaemond"))?;
        match self.client.call(cmd, &args).await? { Reply::Value(v) => Ok(v), Reply::Acknowledged => anyhow::bail!("{action} gave no answer") }
    }

    pub fn warm(&self, w: u32, h: u32) {
        let engine = self.engine.clone();
        std::thread::spawn(move || {
            let clock = Instant::now();
            if let Err(e) = engine.lock().unwrap_or_else(|e| e.into_inner()).warm(w, h) { eprintln!("eyes: not warmed up: {e:#}") }
            dome_core::trace("warm", clock, || json!({}));
        });
    }

    async fn frame(&self, win: Option<&str>, wait: u64) -> Result<(Frame, RgbImage)> {
        let since = win.and_then(|w| self.marks().get(w).cloned()).filter(|_| wait > 0);
        let args = match (win, since) { (Some(w), Some(s)) => json!({"window": w, "since": s, "wait": wait}), (Some(w), None) => json!({"window": w}), _ => json!({}) };
        let f: Frame = serde_json::from_value(self.read("screenshot.frame", args).await?)?;
        let img = load(&f)?;
        self.marks().insert(f.window.id.clone(), f.mark.clone());
        Ok((f, img))
    }

    async fn see(&self, win: Option<&str>, wait: u64, settled: bool) -> Result<View> {
        let clock = Instant::now();
        let (mut f, mut img) = self.frame(win, wait).await?;
        dome_core::trace("frame", clock, || json!({}));
        let clock = Instant::now();
        let mut moving = wait == 0 && self.engine().moving(&f.window.id, None, &img);
        for _ in 0..SETTLE {
            if !moving { break }
            tokio::time::sleep(Duration::from_millis(60)).await;
            let (nf, next) = self.frame(Some(&f.window.id), 0).await?;
            moving = self.engine().moving(&f.window.id, Some(&img), &next);
            (f, img) = (nf, next);
        }
        dome_core::trace("settle", clock, || json!({}));
        let engine = self.engine.clone();
        let (pid, title) = (f.pid, f.window.title.clone());
        let look = tokio::task::spawn_blocking(move || {
            let clock = Instant::now();
            let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
            let seen = match engine.blinked(&f.window.id, &img).filter(|_| settled) { Some(seen) => seen, None => engine.see(&f.window.id, &img)? };
            dome_core::trace("read", clock, || json!({"changed": seen.changed, "elements": seen.els.len()}));
            anyhow::Ok(View { frame: f.frame, els: logical(seen.els, img.dimensions(), &f.window.at), win: f.window, changed: seen.changed })
        });
        let clock = Instant::now();
        let (view, nodes) = tokio::join!(look, self.tree.read(pid, &title));
        let mut view = view??;
        let fits = tree::enrich(&mut view.els, &nodes);
        dome_core::trace("tree", clock, || json!({"nodes": nodes.len(), "fits": fits}));
        Ok(view)
    }

    fn marks(&self) -> MutexGuard<'_, HashMap<String, String>> { self.marks.lock().unwrap_or_else(|e| e.into_inner()) }

    fn engine(&self) -> MutexGuard<'_, Engine> { self.engine.lock().unwrap_or_else(|e| e.into_inner()) }
}

impl Screen for Desk {
    fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>> { Box::pin(async { Ok(serde_json::from_value(self.read("windows.list", json!({})).await?)?) }) }
    fn find<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Window>> { Box::pin(async move { Ok(serde_json::from_value(self.read("windows.find", json!({"name": name})).await?)?) }) }
    fn look<'a>(&'a self, win: Option<&'a str>) -> BoxFuture<'a, Result<View>> { Box::pin(self.see(win, 0, false)) }
    fn next<'a>(&'a self, win: &'a str, wait: u64, settled: bool) -> BoxFuture<'a, Result<View>> { Box::pin(self.see(Some(win), wait, settled)) }
    fn appears(&self, wait: u64) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = tokio::time::timeout(Duration::from_millis(wait), async {
                let Ok(s) = tokio::net::UnixStream::connect(event_socket()).await else { return };
                let mut lines = tokio::io::BufReader::new(s).lines();
                while let Ok(Some(l)) = lines.next_line().await { if l.starts_with("openwindow>>") { return } }
            }).await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn frames_are_read_once_and_scaled_to_the_window() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("1.rgba");
        std::fs::write(&path, [1u8, 2, 3, 255].repeat(8)).unwrap();
        let f = |path: &std::path::Path, height| Frame { path: path.into(), width: 4, height, frame: 1, mark: String::new(), pid: 0, window: Window { id: "0x1".into(), class: "".into(), title: "".into(), at: Rect { x: -9, y: 7, w: 2, h: 1 }, focused: true } };
        let img = load(&f(&path, 2)).unwrap();
        assert_eq!((img.dimensions(), img.get_pixel(3, 1).0, path.exists()), ((4, 2), [1, 2, 3], false));
        std::fs::write(&path, [0u8; 9]).unwrap();
        assert!(load(&f(&path, 2)).is_err() && !path.exists(), "a bad frame is dropped too");
        let e = Element { id: 1, kind: "btn".into(), label: "x".into(), at: Rect { x: 300, y: 150, w: 90, h: 30 }, sure: 1.0, changed: false };
        assert_eq!(logical(vec![e], (1500, 900), &Rect { x: 5, y: 5, w: 1000, h: 600 })[0].at, Rect { x: 200, y: 100, w: 60, h: 20 });
    }
}
