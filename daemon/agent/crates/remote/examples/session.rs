use dome_remote::{files, net::{self, Inbox, Reach, put}};
use serde_json::{Value, json};
use std::{path::Path, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::time::sleep;

const WORD: [(u16, bool); 8] = [(35, false), (18, false), (38, false), (38, false), (24, false), (30, true), (21, false), (39, false)];

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let link = std::env::args().nth(1).expect("a link");
    let (pc, code) = net::read_link(&link).expect("a dome link");
    let end = net::bind(iroh::SecretKey::generate(), &Reach::Free).await?;
    end.online().await;
    sleep(Duration::from_secs(2)).await;
    let line = end.connect(pc, net::ALPN).await?;
    let (mut w, r) = line.open_bi().await?;
    let mut inbox = Inbox::new(r, 16 << 20);
    put(&mut w, &json!({"v": net::VERSION, "pair": {"code": code, "name": "session test"}})).await?;
    let hello = inbox.next().await?.unwrap_or_default();
    println!("paired {}", hello["hello"]["id"].as_str().unwrap_or("?"));
    loop { let v = inbox.next().await?.expect("open"); if v["rights"]["preset"] == "full" { break } }
    println!("full rights, direct {}", net::direct(&line));
    let said = tokio::spawn(async move { while let Ok(Some(v)) = inbox.next().await { if v.get("agent").is_none() && v.get("pong").is_none() { println!("said {}", v.to_string().chars().take(200).collect::<String>()) } } });
    put(&mut w, &json!({"screen": {"run": 1, "output": "", "width": 1280, "height": 720, "fps": 30}})).await?;
    let seen = Arc::new(Mutex::new((0u32, 0u64, vec![])));
    let (from, to) = (line.clone(), seen.clone());
    tokio::spawn(async move { while let Ok(r) = from.accept_uni().await {
        let mut i = Inbox::new(r, 4096);
        let Ok(Some(h)) = i.next().await else { continue };
        let len = h["len"].as_u64().unwrap_or(0);
        if i.bytes(len as usize).await.is_err() { continue }
        let mut s = to.lock().unwrap(); s.0 += 1; s.1 += len; s.2.push(h["took"].as_u64().unwrap_or(0));
    } });
    sleep(Duration::from_secs(4)).await;
    let step = async |w: &mut _, v: Value| -> anyhow::Result<()> { put(w, &json!({"input": v})).await?; sleep(Duration::from_millis(40)).await; Ok(()) };
    step(&mut w, json!({"take": ""})).await?;
    sleep(Duration::from_secs(1)).await;
    step(&mut w, json!({"move": [0.5, 0.5]})).await?;
    for down in [true, false] { step(&mut w, json!({"button": [272, down]})).await? }
    for (code, shift) in WORD {
        if shift { step(&mut w, json!({"key": [42, true]})).await? }
        for down in [true, false] { step(&mut w, json!({"key": [code, down]})).await? }
        if shift { step(&mut w, json!({"key": [42, false]})).await? }
    }
    for down in [true, false] { step(&mut w, json!({"key": [28, down]})).await? }
    sleep(Duration::from_secs(5)).await;
    { let mut s = seen.lock().unwrap(); s.2.sort(); println!("pictures {} bytes {} made in {:?} us median", s.0, s.1, s.2.get(s.2.len() / 2)) }
    let here = std::env::temp_dir().join("dome-session");
    let _ = std::fs::remove_dir_all(&here);
    std::fs::create_dir_all(&here)?;
    std::fs::write(here.join("up.bin"), (0..50_000_000u32).map(|i| (i * 7 + i / 251) as u8).collect::<Vec<_>>())?;
    let t = Instant::now();
    let (mut a, b) = line.open_bi().await?;
    println!("give {:?} in {:?}", files::give(b, &mut a, &here.join("up.bin"), "~/Downloads", |_, _| Ok(())).await, t.elapsed());
    std::fs::rename(here.join("up.bin"), here.join("sent"))?;
    let t = Instant::now();
    let (mut a, b) = line.open_bi().await?;
    println!("fetch {:?} in {:?}", files::fetch(b, &mut a, "~/Downloads/up.bin", Path::new(&here), |_, _| Ok(())).await, t.elapsed());
    println!("same {}", std::fs::read(here.join("sent"))? == std::fs::read(here.join("up.bin"))?);
    let (mut a, b) = line.open_bi().await?;
    println!("key {:?}", files::fetch(b, &mut a, "~/.local/state/dome/server/identity", Path::new(&here), |_, _| Ok(())).await.map_err(|e| e.to_string()));
    put(&mut w, &json!({"call": {"n": 1, "name": "files", "args": {"path": "~"}}})).await?;
    put(&mut w, &json!({"call": {"n": 2, "name": "change", "args": {"do": "trash", "path": "~/Downloads/up.bin"}}})).await?;
    sleep(Duration::from_secs(2)).await;
    if std::env::args().nth(2).as_deref() == Some("lock") { put(&mut w, &json!({"call": {"n": 3, "name": "power", "args": {"do": "lock"}}})).await?; sleep(Duration::from_secs(4)).await }
    said.abort();
    line.close(0u32.into(), b"");
    end.close().await;
    Ok(())
}
