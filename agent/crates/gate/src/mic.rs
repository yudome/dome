use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tokio::{io::AsyncWriteExt, net::{UnixListener, UnixStream}, sync::mpsc::{UnboundedReceiver, UnboundedSender}, time::{sleep, timeout}};
use yudae_client::Client;

const HELD: usize = 16_000 * 4 * 30;
const TAIL: Duration = Duration::from_millis(150);
const WAIT: Duration = Duration::from_secs(5);

pub enum Sound { Pcm(Vec<u8>), Stop, Cancel }

pub fn sound(v: &Value) -> Option<Sound> {
    match v.as_str() {
        Some("stop") => Some(Sound::Stop),
        Some("cancel") => Some(Sound::Cancel),
        Some(_) => None,
        None => {
            let raw = STANDARD.decode(v["pcm"].as_str()?).ok()?;
            Some(Sound::Pcm(raw.chunks_exact(2).flat_map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).to_le_bytes()).collect()))
        }
    }
}

struct Spot(PathBuf);
impl Drop for Spot { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

pub async fn listen(desk: Client, rx: UnboundedReceiver<Sound>, say: UnboundedSender<Value>) {
    if let Err(e) = hear(&desk, rx, &say).await { let _ = say.send(json!({"mic": {"state": "failed", "text": e.to_string()}})); }
}

async fn hear(desk: &Client, mut rx: UnboundedReceiver<Sound>, say: &UnboundedSender<Value>) -> Result<()> {
    let spot = Spot(desk.sock.with_file_name(format!("lupa-mic-{}.sock", crate::keys::word()?)));
    let l = UnixListener::bind(&spot.0)?;
    let mut watch = desk.watch().await?;
    let id = desk.internal("speech", "remote", &json!({"mode": "start", "from": spot.0})).await?["id"].as_u64().context("the microphone could not start")?;
    let stop = |mode: &'static str| async move { desk.internal("speech", "remote", &json!({"mode": mode})).await };
    let (mut line, mut held, mut told): (Option<UnixStream>, Vec<u8>, Value) = (None, vec![], Value::Null);
    loop {
        let now = watch.state.get("speech").map_or(Value::Null, |s| s["remote"].clone());
        if now["id"] == id && now != told {
            told = now;
            let _ = say.send(json!({"mic": {"state": told["state"], "text": told["text"]}}));
            if told["state"] != "on" { return Ok(()) }
        }
        tokio::select! {
            s = l.accept(), if line.is_none() => { let mut s = s?.0; s.write_all(&held).await?; held.clear(); line = Some(s) }
            k = watch.next() => { k?; }
            m = rx.recv() => match m {
                Some(Sound::Pcm(b)) => match &mut line { Some(s) => { let _ = timeout(WAIT, s.write_all(&b)).await; } None if held.len() + b.len() <= HELD => held.extend(b), None => {} },
                Some(Sound::Stop) => {
                    if line.is_none() && let Ok(Ok((mut s, _))) = timeout(WAIT, l.accept()).await { s.write_all(&held).await?; line = Some(s) }
                    sleep(TAIL).await;
                    stop("stop").await?;
                }
                Some(Sound::Cancel) | None => { stop("cancel").await?; return Ok(()) }
            },
        }
    }
}
