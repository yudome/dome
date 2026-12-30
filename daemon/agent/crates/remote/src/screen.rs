use crate::{AGAIN, PATIENCE, net::Inbox};
use anyhow::{Context, Result};
use iroh::endpoint::{Connection, VarInt};
use serde_json::{Value, json};
use std::{hash::{DefaultHasher, Hash, Hasher}, path::{Path, PathBuf}, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc::{UnboundedSender, unbounded_channel}, task::JoinSet, time::{Instant, sleep, timeout}};

pub const LINE: usize = 4 << 10;
pub const BIGGEST: usize = 32 << 20;
const LATE: Duration = Duration::from_millis(150);
const LEAST: f64 = 300_000.0;
const CALM: Duration = Duration::from_secs(1);
const DRIFT: f64 = 0.0002;
const FIRST: f64 = 8_000_000.0;

pub fn program() -> PathBuf {
    let beside = std::env::current_exe().ok().map(|p| p.with_file_name("yudaemond")).filter(|p| p.exists());
    beside.unwrap_or_else(|| "yudaemond".into())
}

pub struct Pace { pub rate: f64, top: f64, steady: Instant, full: f64, trip: Duration, path: u64 }

impl Pace {
    pub fn new(top: f64, now: Instant) -> Self { Pace { rate: FIRST.min(top), top, steady: now, full: top, trip: Duration::MAX, path: 0 } }

    pub fn trip(&mut self, now: Duration, path: u64) -> Duration {
        self.trip = if path == self.path { now.min(self.trip.saturating_add(self.trip.min(CALM).mul_f64(DRIFT))) } else { now };
        self.path = path;
        self.trip
    }

    fn ease(&mut self, by: f64) { self.full = self.rate; self.rate = (self.rate * by).max(LEAST) }

    pub fn late(&mut self, now: Instant) { if now >= self.steady || self.steady - now < CALM { self.ease(0.7); self.steady = now + CALM * 2 } }

    pub fn arrived(&mut self, took: Duration, trip: Duration, now: Instant) -> bool {
        let extra = took.saturating_sub(trip);
        let before = self.rate;
        if extra > LATE / 3 && now >= self.steady { self.ease(0.85); self.steady = now + CALM }
        else if extra < LATE / 5 && now >= self.steady + CALM && self.rate < self.top {
            let step = if (0.78..1.1).contains(&(self.rate / self.full)) { 1.03 } else { 1.15 };
            self.rate = (self.rate * step).min(self.top);
            self.steady = now;
        }
        before != self.rate
    }
}

pub fn most(trip: Duration, fps: f64) -> u64 { ((trip.as_secs_f64() * fps).ceil() as u64 + 2).min(32) }

pub fn plain(output: &str) -> String { output.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(40).collect() }

fn wish(v: &Value) -> Value {
    let n = |k: &str, usual: u64, most: u64| v[k].as_u64().unwrap_or(usual).min(most);
    let output = plain(v["output"].as_str().unwrap_or(""));
    json!({"output": output, "width": n("width", 1920, 7680), "height": n("height", 1080, 4320), "fps": n("fps", 60, 240).max(1), "h264": v["h264"] == true, "sharp": v["sharp"] == true, "window": [v["window"][0].as_u64().unwrap_or(0).min(7680), v["window"][1].as_u64().unwrap_or(0).min(4320)]})
}

fn limit(trip: Duration, key: bool, lost: u32) -> Duration { trip + LATE + if key { LATE / 2 * (1 + lost.min(20)) } else { Duration::ZERO } }

async fn deliver(line: Connection, head: Value, body: Vec<u8>, limit: Duration) -> (u64, Option<Duration>) {
    let n = head["n"].as_u64().unwrap_or(0);
    let start = Instant::now();
    let sent = async {
        let mut w = line.open_uni().await?;
        let _ = w.set_priority(1);
        let all = async {
            w.write_all(format!("{head}\n").as_bytes()).await?;
            w.write_all(&body).await?;
            w.finish()?;
            anyhow::Ok(w.stopped().await?.is_none())
        };
        let r = timeout(limit, all).await;
        if r.is_err() { let _ = w.reset(VarInt::from_u32(1)); }
        r?
    }.await;
    (n, matches!(sent, Ok(true)).then(|| start.elapsed()))
}

pub async fn show(line: Connection, program: PathBuf, ask: Value, say: UnboundedSender<Value>) {
    let (mut last, mut good) = (0, Instant::now());
    loop {
        let before = last;
        let end = stream(&line, &program, &ask, &say, &mut last).await;
        if line.close_reason().is_some() { return }
        if last > before { good = Instant::now() }
        if last == 0 || good.elapsed() > PATIENCE {
            let why = end.err().map_or("the screen can't be read here".into(), |e| format!("{e:#}"));
            let _ = say.send(json!({"screen": {"trouble": why}}));
            return;
        }
        sleep(AGAIN).await;
    }
}

async fn stream(line: &Connection, program: &Path, ask: &Value, say: &UnboundedSender<Value>, last: &mut u64) -> Result<()> {
    let mut wish = wish(ask);
    let fps = wish["fps"].as_f64().unwrap_or(60.0);
    let top = ask["rate"].as_f64().unwrap_or(40e6).clamp(LEAST, 100e6);
    let look = || line.paths().iter().find(|p| p.is_selected()).map_or((Duration::from_millis(50), 0), |p| { let mut h = DefaultHasher::new(); p.remote_addr().hash(&mut h); (p.rtt(), h.finish()) });
    let mut pace = Pace::new(top, Instant::now());
    let mut trip = pace.trip(look().0, look().1);
    (wish["rate"], wish["most"]) = (json!(pace.rate as u64), json!(most(trip, fps)));
    let mut child = Command::new(program).args(["screen", &wish.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().context("the screen can't be read here")?;
    let mut tell = child.stdin.take().context("no stdin")?;
    let mut out = Inbox::new(child.stdout.take().context("no stdout")?, LINE);
    let (heard, mut hear) = unbounded_channel::<(Value, Vec<u8>)>();
    let before = *last;
    let (say, run, older) = (say.clone(), ask["run"].clone(), wish["h264"].clone());
    let reader = async move {
        while let Some(mut v) = out.next().await? {
            match v.get_mut("picture") {
                Some(p) => {
                    p["run"] = run.clone();
                    p["h264"] = older.clone();
                    let len = p["len"].as_u64().unwrap_or(0) as usize;
                    anyhow::ensure!(len <= BIGGEST, "the picture is too big");
                    let body = out.bytes(len).await?;
                    if heard.send((p.clone(), body)).is_err() { break }
                }
                None => {
                    if let Some(why) = v["trouble"].as_str() { anyhow::bail!("{why}") }
                    let _ = say.send(v);
                }
            }
        }
        anyhow::Ok(())
    };
    tokio::pin!(reader);
    let mut going: JoinSet<(u64, Option<Duration>)> = JoinSet::new();
    let (mut broken, mut allowed, mut lost) = (0, 0, 0);
    loop {
        tokio::select! {
            r = &mut reader => return r,
            Some((mut head, body)) = hear.recv() => {
                if head["key"] == true { broken = 0 }
                let n = head["n"].as_u64().unwrap_or(0) + before;
                (head["n"], *last) = (json!(n), n);
                if broken > 0 { tell.write_all(format!("{}\n", json!({"done": n - before})).as_bytes()).await?; continue }
                let limit = limit(trip, head["key"] == true, lost);
                going.spawn(deliver(line.clone(), head, body, limit));
            }
            Some(Ok((n, took))) = going.join_next() => {
                let now = Instant::now();
                let (rtt, path) = look();
                trip = pace.trip(rtt, path);
                let mut order = json!({"done": n - before});
                match took {
                    Some(t) => { lost = 0; if pace.arrived(t, trip, now) { order["rate"] = json!(pace.rate as u64) } }
                    None => { lost += 1; if line.close_reason().is_some() { return Ok(()) } pace.late(now); broken = n; order["key"] = json!(true); order["rate"] = json!(pace.rate as u64) }
                }
                let room = most(trip, fps);
                if room != allowed { allowed = room; order["most"] = json!(room) }
                tell.write_all(format!("{order}\n").as_bytes()).await?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_falls_fast_when_late_and_climbs_slowly_when_calm() {
        let (t, trip) = (Instant::now(), Duration::from_millis(30));
        let at = |s: f64| t + Duration::from_secs_f64(s);
        let mut p = Pace::new(20e6, t);
        p.late(at(0.0));
        let low = p.rate;
        assert!(low < FIRST);
        assert!(!p.arrived(Duration::from_millis(35), trip, at(1.0)), "no climb right after trouble");
        assert!(p.arrived(Duration::from_millis(35), trip, at(3.5)) && p.rate > low);
        assert!(p.arrived(Duration::from_millis(150), trip, at(5.0)) && p.rate < low * 1.15);
        for i in 0..99 { p.late(at(10.0 + f64::from(i) * 3.0)) }
        assert_eq!(p.rate, LEAST);
        for i in 0..999 { p.arrived(trip, trip, at(400.0 + f64::from(i) * 3.0)); }
        assert_eq!(p.rate, 20e6);
    }

    fn run(line: f64, seconds: u64) -> (f64, f64) {
        let (t, base, fps) = (Instant::now(), 0.02, 60.0);
        let mut p = Pace::new(40e6, t);
        let (mut queue, mut worst, mut sent) = (0.0f64, 0.0f64, 0.0);
        for i in 0..seconds * 60 {
            let now = t + Duration::from_secs_f64(i as f64 / fps);
            let size = p.rate / fps;
            queue = (queue - line / fps).max(0.0);
            let took = Duration::from_secs_f64(base + (queue + size) / line);
            let trip = p.trip(Duration::from_secs_f64(base + queue / line), 1);
            if took > limit(trip, false, 0) { p.late(now); continue }
            queue += size;
            p.arrived(took, trip, now);
            if i > 600 { worst = worst.max(took.as_secs_f64() - base); sent += size }
        }
        (worst, sent / (seconds - 10) as f64)
    }

    #[test]
    fn a_line_that_fills_up_is_not_taken_for_a_long_one() {
        for line in [2e6, 5e6, 20e6] {
            let (worst, sent) = run(line, 600);
            assert!(worst < 0.15, "{line}: {worst} s of queue");
            assert!(sent > line * 0.7, "{line}: only {sent} used");
        }
        let t = Instant::now();
        let mut p = Pace::new(40e6, t);
        p.late(t);
        for i in 0..40 { p.arrived(Duration::ZERO, Duration::ZERO, t + Duration::from_secs(2 + i)); }
        assert_eq!(p.rate, 40e6, "one hiccup on a fast line is soon forgotten");
        let mut p = Pace::new(1e6, t);
        assert_eq!(p.trip(Duration::from_millis(5), 1), Duration::from_millis(5));
        assert!(p.trip(Duration::from_millis(80), 1) < Duration::from_millis(6));
        assert_eq!(p.trip(Duration::from_millis(80), 2), Duration::from_millis(80), "another path starts afresh");
    }

    #[test]
    fn what_is_asked_stays_within_bounds() {
        let w = wish(&json!({"output": "DP-1; rm", "width": 1e6 as u64, "fps": 9999, "rate": -1}));
        assert_eq!((w["output"].as_str(), w["width"].as_u64(), w["fps"].as_u64()), (Some("DP-1rm"), Some(7680), Some(240)));
        assert_eq!(most(Duration::from_millis(36), 60.0), 5);
    }
}
