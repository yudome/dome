use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

pub fn default_dir() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_CACHE_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(xdg).join("lupa");
    }
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".cache").join("lupa")
}

pub fn engine_log(dir: &Path) -> PathBuf {
    dir.join("engine.log")
}

pub fn app_log(dir: &Path) -> PathBuf {
    dir.join("lupa.log")
}

fn open_capped(path: &Path) -> io::Result<fs::File> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len >= MAX_LOG_BYTES {
        file.set_len(0)?;
    }
    Ok(file)
}

pub fn append(path: &Path, bytes: &[u8]) {
    let Ok(mut file) = open_capped(path) else {
        return;
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len.saturating_add(bytes.len() as u64) > MAX_LOG_BYTES {
        let _ = file.set_len(0);
    }
    let _ = file.write_all(bytes);
    let _ = file.flush();
}

pub fn line(dir: &Path, name: &str, message: &str) {
    let path = dir.join(name);
    let single: String = message
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .take(500)
        .collect();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let text = format!("{stamp} {single}\n");
    append(&path, text.as_bytes());
}

pub fn debug_enabled() -> bool {
    env::var_os("LUPA_DEBUG")
        .is_some_and(|value| !value.is_empty() && value != "0")
}

pub fn debug(dir: &Path, name: &str, message: &str) {
    if !debug_enabled() {
        return;
    }
    line(dir, name, &format!("debug {message}"));
}

pub fn spawn_pump<R: Read + Send + 'static>(mut reader: R, path: PathBuf) -> JoinHandle<()> {
    thread::Builder::new()
        .name("lupa-log-pump".to_owned())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(count) => append(&path, &buf[..count]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })
        .expect("spawn log pump")
}
