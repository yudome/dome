use crate::{keys::hex, net::{Inbox, put}};
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::Connection;
use ring::digest::{Context as Hash, SHA256, digest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::ErrorKind, path::{Path, PathBuf}, time::{Duration, UNIX_EPOCH}};
use tokio::{fs::File, io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, SeekFrom}, time::timeout};

const PIECE: usize = 256 << 10;
const CHECK: u64 = 4 << 20;
const LISTED: usize = 50;
const ENTRIES: usize = 100_000;
const BIG: u64 = 10 << 20;
const LOOK: Duration = Duration::from_secs(1);
const STILL: Duration = Duration::from_secs(30);
pub const HEAD: usize = 16 << 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item { pub name: String, pub size: u64, pub changed: u64 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry { at: String, size: Option<u64> }

async fn tree(top: &Path) -> Result<Vec<Entry>> {
    let (mut all, mut open) = (vec![], vec![String::new()]);
    while let Some(at) = open.pop() {
        let mut dir = tokio::fs::read_dir(top.join(&at)).await?;
        while let Some(e) = dir.next_entry().await? {
            let kind = e.file_type().await?;
            let Ok(name) = e.file_name().into_string() else { continue };
            let one = if at.is_empty() { name } else { format!("{at}/{name}") };
            if kind.is_dir() { open.push(one.clone()); all.push(Entry { at: one, size: None }) } else if kind.is_file() { all.push(Entry { at: one, size: Some(e.metadata().await?.len()) }) }
            ensure!(all.len() <= ENTRIES, "that folder has too many files");
        }
    }
    all.sort_by(|a, b| (a.size.is_some(), &a.at).cmp(&(b.size.is_some(), &b.at)));
    Ok(all)
}

async fn folder(path: &Path) -> Result<()> {
    match tokio::fs::create_dir(path).await {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => { ensure!(tokio::fs::symlink_metadata(path).await?.is_dir(), "{} is in the way", path.display()); Ok(()) }
        r => Ok(r?),
    }
}

pub async fn item(path: &Path) -> Result<Item> {
    let m = tokio::fs::metadata(path).await?;
    ensure!(m.is_file(), "that is not a file");
    let changed = m.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
    Ok(Item { name: path.file_name().context("no name")?.to_string_lossy().into(), size: m.len(), changed })
}

fn plain(name: &str) -> bool { !name.is_empty() && name.len() < 200 && ![".", ".."].contains(&name) && !name.contains(['/', '\0']) }

fn part(folder: &Path, item: &Item) -> PathBuf {
    let mark = hex(&digest(&SHA256, format!("{} {} {}", item.name, item.size, item.changed).as_bytes()).as_ref()[..8]);
    folder.join(format!(".{mark}.dome-part"))
}

async fn hashed(f: &mut File, upto: u64) -> Result<Hash> {
    let (mut h, mut left, mut b) = (Hash::new(&SHA256), upto, vec![0; PIECE]);
    f.seek(SeekFrom::Start(0)).await?;
    while left > 0 {
        let n = f.read(&mut b[..left.min(PIECE as u64) as usize]).await?;
        ensure!(n > 0, "the file got shorter");
        h.update(&b[..n]);
        left -= n as u64;
    }
    Ok(h)
}

pub async fn send(path: &Path, item: &Item, from: u64, w: &mut (impl AsyncWrite + Unpin), mut go_on: impl FnMut(u64) -> Result<()>) -> Result<()> {
    ensure!(self::item(path).await? == *item, "the file changed");
    ensure!(from <= item.size, "too much is there already");
    let mut f = File::open(path).await?;
    let mut h = hashed(&mut f, from).await?;
    let (mut at, mut checked, mut b) = (from, from, vec![0; PIECE]);
    go_on(at)?;
    while at < item.size {
        let n = f.read(&mut b[..(item.size - at).min(PIECE as u64) as usize]).await?;
        ensure!(n > 0, "the file got shorter");
        h.update(&b[..n]);
        timeout(STILL, w.write_all(&b[..n])).await.context("the other side does not read")??;
        at += n as u64;
        if at - checked >= CHECK { checked = at; go_on(at)? }
    }
    w.write_all(h.finish().as_ref()).await?;
    go_on(at)
}

pub struct Taking { folder: PathBuf, item: Item, part: PathBuf, file: File, pub have: u64 }

impl Taking {
    pub async fn new(folder: &Path, item: Item) -> Result<Self> {
        ensure!(plain(&item.name), "that name can't be used");
        ensure!(tokio::fs::metadata(folder).await?.is_dir(), "that is not a folder");
        ensure!(tokio::fs::symlink_metadata(folder.join(&item.name)).await.is_err_and(|e| e.kind() == ErrorKind::NotFound), "{} is already there", item.name);
        let part = part(folder, &item);
        let file = tokio::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).custom_flags(NO_FOLLOW).mode(0o600).open(&part).await?;
        let have = file.metadata().await?.len();
        if have > item.size { file.set_len(0).await? }
        let have = if have > item.size { 0 } else { have };
        Ok(Taking { folder: folder.into(), item, part, file, have })
    }

    pub async fn take(mut self, r: &mut (impl AsyncRead + Unpin), mut go_on: impl FnMut(u64) -> Result<()>) -> Result<PathBuf> {
        let mut h = hashed(&mut self.file, self.have).await?;
        let (mut at, mut checked, mut b) = (self.have, self.have, vec![0; PIECE]);
        go_on(at)?;
        while at < self.item.size {
            let n = timeout(STILL, r.read(&mut b[..(self.item.size - at).min(PIECE as u64) as usize])).await.context("nothing came")??;
            ensure!(n > 0, "the copy was cut");
            self.file.write_all(&b[..n]).await?;
            h.update(&b[..n]);
            at += n as u64;
            if at - checked >= CHECK { checked = at; go_on(at)? }
        }
        let mut theirs = [0; 32];
        timeout(STILL, r.read_exact(&mut theirs)).await.context("nothing came")??;
        self.file.flush().await?;
        if h.finish().as_ref() != theirs {
            tokio::fs::remove_file(&self.part).await?;
            bail!("the copy is damaged and was thrown away");
        }
        self.file.sync_all().await?;
        go_on(at)?;
        self.place().await
    }

    async fn place(&self) -> Result<PathBuf> {
        let to = self.folder.join(&self.item.name);
        match tokio::fs::hard_link(&self.part, &to).await {
            Ok(()) => tokio::fs::remove_file(&self.part).await?,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => bail!("{} is already there", self.item.name),
            Err(_) => { ensure!(tokio::fs::symlink_metadata(&to).await.is_err(), "{} is already there", self.item.name); tokio::fs::rename(&self.part, &to).await? }
        }
        Ok(to)
    }
}

const NO_FOLLOW: i32 = if cfg!(target_os = "macos") { 0x100 } else if cfg!(target_arch = "aarch64") { 0x8000 } else { 0x20000 };

async fn place(daemon: &yudae_client::Client, args: &Value) -> Result<PathBuf> { Ok(daemon.internal("files", "place", args).await?["path"].as_str().context("no such place")?.into()) }

pub async fn answer(r: impl AsyncRead + Unpin, w: &mut (impl AsyncWrite + Unpin), may: impl Fn(bool) -> Result<()>, daemon: &yudae_client::Client) -> Result<Option<String>> {
    let mut inbox = Inbox::new(r, HEAD);
    let ask = timeout(STILL, inbox.next()).await.context("nothing was said")??.unwrap_or(Value::Null);
    if let Some(g) = ask.get("get") {
        may(false)?;
        let path = place(daemon, &json!({"path": g["path"].as_str().unwrap_or("")})).await?;
        let item = item(&path).await?;
        put(w, &json!({"item": item})).await?;
        let from = inbox.next().await?.context("nothing was said")?["from"].as_u64().context("no start")?;
        send(&path, &item, from, w, |_| may(false)).await?;
        return Ok(None);
    }
    if let Some(l) = ask.get("list") {
        may(false)?;
        let top = place(daemon, &json!({"path": l["path"].as_str().unwrap_or("")})).await?;
        let mut all = tree(&top).await?;
        let mut barred: Vec<String> = vec![];
        for e in &all { if e.size.is_none() && place(daemon, &json!({"path": top.join(&e.at)})).await.is_err() { barred.push(format!("{}/", e.at)) } }
        all.retain(|e| !barred.iter().any(|b| format!("{}/", e.at).starts_with(b)));
        for part in all.chunks(LISTED) { may(false)?; put(w, &json!({"has": part})).await? }
        put(w, &json!({"done": true})).await?;
        return Ok(None);
    }
    if let Some(m) = ask.get("make") {
        may(true)?;
        let name = m["name"].as_str().filter(|n| plain(n)).context("that name can't be used")?;
        let to = place(daemon, &json!({"path": m["folder"].as_str().unwrap_or(""), "name": name})).await?.join(name);
        folder(&to).await?;
        put(w, &json!({"done": to})).await?;
        return Ok(Some(to.to_string_lossy().into()));
    }
    let p = ask.get("put").context("not allowed from here")?;
    may(true)?;
    let item: Item = serde_json::from_value(p["item"].clone())?;
    let folder = place(daemon, &json!({"path": p["folder"].as_str().unwrap_or(""), "name": item.name})).await?;
    let taking = Taking::new(&folder, item).await?;
    put(w, &json!({"have": taking.have})).await?;
    let to = taking.take(inbox.rest(), |_| may(true)).await?;
    put(w, &json!({"done": to})).await?;
    Ok(Some(to.to_string_lossy().into()))
}

async fn said<R: AsyncRead + Unpin>(inbox: &mut Inbox<R>) -> Result<Value> {
    let v = timeout(STILL, inbox.next()).await.context("no answer")??.context("the connection ended")?;
    if let Some(e) = v["error"].as_str() { bail!("{e}") }
    Ok(v)
}

pub async fn fetch(r: impl AsyncRead + Unpin, w: &mut (impl AsyncWrite + Unpin), path: &str, folder: &Path, mut tell: impl FnMut(u64, u64) -> Result<()>) -> Result<PathBuf> {
    let mut inbox = Inbox::new(r, HEAD);
    put(w, &json!({"get": {"path": path}})).await?;
    let mut item: Item = serde_json::from_value(said(&mut inbox).await?["item"].clone())?;
    if let Some(name) = Path::new(path).file_name().and_then(|n| n.to_str()) { item.name = name.into() }
    let taking = Taking::new(folder, item).await?;
    put(w, &json!({"from": taking.have})).await?;
    let size = taking.item.size;
    taking.take(inbox.rest(), |at| tell(at, size)).await
}

pub async fn give(r: impl AsyncRead + Unpin, w: &mut (impl AsyncWrite + Unpin), path: &Path, folder: &str, mut tell: impl FnMut(u64, u64) -> Result<()>) -> Result<()> {
    let mut inbox = Inbox::new(r, HEAD);
    let item = item(path).await?;
    put(w, &json!({"put": {"folder": folder, "item": item}})).await?;
    let from = said(&mut inbox).await?["have"].as_u64().context("no start")?;
    send(path, &item, from, w, |at| tell(at, item.size)).await?;
    said(&mut inbox).await.map(|_| ())
}

pub async fn copy(line: &Connection, up: bool, path: &str, folder: &str, direct: impl Fn() -> bool, mut tell: impl FnMut(Option<(u64, u64)>)) -> Result<()> {
    if !up { tokio::fs::create_dir_all(folder).await? }
    loop {
        let (mut w, r) = line.open_bi().await?;
        let _ = w.set_priority(-1);
        let mut waits = false;
        let step = |at: u64, size: u64| {
            waits = size > BIG && at < size && !direct();
            ensure!(!waits, "waits for a direct line");
            tell(Some((at, size)));
            Ok(())
        };
        let done = if up { give(r, &mut w, Path::new(path), folder, step).await } else { fetch(r, &mut w, path, Path::new(folder), step).await.map(|_| ()) };
        if !waits { let _ = w.finish(); return done }
        let _ = w.reset(0u32.into());
        tell(None);
        loop {
            tokio::time::sleep(LOOK).await;
            ensure!(line.close_reason().is_none(), "the connection ended");
            if direct() { break }
        }
    }
}

async fn asked(line: &Connection, what: Value, mut each: impl FnMut(&Value) -> Result<()>) -> Result<()> {
    let (mut w, r) = line.open_bi().await?;
    put(&mut w, &what).await?;
    let mut inbox = Inbox::new(r, HEAD * 4);
    loop {
        let v = said(&mut inbox).await?;
        if v.get("done").is_some() { let _ = w.finish(); return Ok(()) }
        each(&v)?;
    }
}

pub async fn copy_folder(line: &Connection, up: bool, path: &str, to: &str, direct: impl Fn() -> bool, mut tell: impl FnMut(Option<(u64, u64)>)) -> Result<u64> {
    let name = Path::new(path).file_name().and_then(|n| n.to_str()).filter(|n| plain(n)).context("that folder has no name")?;
    let all = if up { tree(Path::new(path)).await? } else {
        let mut all: Vec<Entry> = vec![];
        asked(line, json!({"list": {"path": path}}), |v| {
            all.extend(serde_json::from_value::<Vec<Entry>>(v["has"].clone())?);
            ensure!(all.len() <= ENTRIES && all.iter().all(|e| e.at.split('/').all(plain)), "that folder can't be copied");
            Ok(())
        }).await?;
        tokio::fs::create_dir_all(to).await?;
        all
    };
    let top = format!("{}/{name}", to.trim_end_matches('/'));
    let size: u64 = all.iter().filter_map(|e| e.size).sum();
    let (mut before, mut kept) = (0, 0);
    tell(Some((0, size)));
    for at in std::iter::once(top.clone()).chain(all.iter().filter(|e| e.size.is_none()).map(|e| format!("{top}/{}", e.at))) {
        let (under, name) = at.rsplit_once('/').context("no folder")?;
        if up { asked(line, json!({"make": {"folder": under, "name": name}}), |_| Ok(())).await? } else { folder(Path::new(&at)).await? }
    }
    for e in &all {
        let Some(long) = e.size else { continue };
        let at = format!("{top}/{}", e.at);
        let r = copy(line, up, &format!("{path}/{}", e.at), at.rsplit_once('/').context("no folder")?.0, &direct, |now| tell(now.map(|n| (before + n.0.min(long), size)))).await;
        match r { Err(e) if e.to_string().ends_with("is already there") => kept += 1, r => r? }
        before += long;
        tell(Some((before, size)));
    }
    Ok(kept)
}
