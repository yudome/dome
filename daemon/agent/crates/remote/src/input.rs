use crate::{AGAIN, PATIENCE};
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc::{UnboundedSender, unbounded_channel}, time::{Instant, sleep, timeout}};

const BYE: Duration = Duration::from_secs(1);
const BUTTONS: std::ops::RangeInclusive<u64> = 0x110..=0x117;
const FAR: f64 = 4000.0;

pub struct Hands(UnboundedSender<Value>);

impl Hands {
    pub fn new(program: PathBuf, output: &str, say: UnboundedSender<Value>) -> Self {
        let (tx, mut rx) = unbounded_channel::<Value>();
        let wish = json!({"output": crate::screen::plain(output)}).to_string();
        tokio::spawn(async move {
            let trouble = |why: String| { let _ = say.send(json!({"input": {"trouble": why}})); };
            let mut good: Option<Instant> = None;
            loop {
                let began = Instant::now();
                let mut child = match Command::new(&program).args(["hands", &wish]).stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn() { Ok(c) => c, Err(e) => return trouble(format!("mouse and keyboard can't be used here: {e}")) };
                let Some(mut to) = child.stdin.take() else { return };
                let over = loop {
                    tokio::select! {
                        v = rx.recv() => match v {
                            Some(v) => if to.write_all(format!("{v}\n").as_bytes()).await.is_err() { break false },
                            None => break true,
                        },
                        _ = child.wait() => break false,
                    }
                };
                drop(to);
                if timeout(BYE, child.wait()).await.is_err() { let _ = child.kill().await; }
                if over { return }
                if began.elapsed() > BYE { good = Some(Instant::now()) }
                if good.is_none_or(|g| g.elapsed() > PATIENCE) { return trouble("mouse and keyboard stopped working".into()) }
                sleep(AGAIN).await;
            }
        });
        Hands(tx)
    }

    pub fn press(&self, v: &Value) { if let Some(v) = shaped(v) { let _ = self.0.send(v); } }
}

fn shaped(v: &Value) -> Option<Value> {
    let pair = |k: &str| Some([v[k][0].as_f64()?, v[k][1].as_f64()?]);
    let push = |k: &str| Some((v[k][0].as_u64()?, v[k][1].as_bool()?));
    if v["release"] == true { return Some(json!({"release": true})) }
    if let Some((code, down)) = push("key") { return (1..=247).contains(&code).then(|| json!({"key": code, "down": down})) }
    if let Some((code, down)) = push("button") { return BUTTONS.contains(&code).then(|| json!({"button": code, "down": down})) }
    if let Some([x, y]) = pair("move") { return Some(json!({"x": x.clamp(0.0, 1.0), "y": y.clamp(0.0, 1.0)})) }
    pair("wheel").map(|[x, y]| json!({"wheel_x": x.clamp(-FAR, FAR), "wheel_y": y.clamp(-FAR, FAR)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_presses_within_bounds_get_through() {
        assert_eq!(shaped(&json!({"key": [30, true]})), Some(json!({"key": 30, "down": true})));
        assert_eq!(shaped(&json!({"move": [1.5, -2]})), Some(json!({"x": 1.0, "y": 0.0})));
        assert_eq!(shaped(&json!({"wheel": [0, 1e9]})), Some(json!({"wheel_x": 0.0, "wheel_y": 4000.0})));
        for bad in [json!({"key": [0, true]}), json!({"key": [248, true]}), json!({"key": ["a", true]}), json!({"button": [30, true]}), json!({"text": "rm"}), json!({"move": [1]}), json!(null)] { assert_eq!(shaped(&bad), None, "{bad}") }
    }
}
