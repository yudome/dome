use dome_remote::{rights::Right, sound};
use crate::Lupa;
use iroh::endpoint::Connection;
use rune::{AudioOutput, AudioOutputSpec, SampleFormat};
use rune_audio::OpusDecoder;
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::{Arc, LazyLock, Mutex, atomic::Ordering::Relaxed}, time::{Duration, Instant}};

const RATE: f64 = 48_000.0;
const FRAME: f64 = 1e6 / RATE;
const PART: usize = 480;
const SPARE: f64 = 15_000.0;
const MORE: f64 = 8_000.0;
const MOST: f64 = 60_000.0;
const FAR: f64 = 100_000.0;
const LONGEST: f64 = 500_000.0;
const FAINT: f32 = 1e-4;
const HUSH: f64 = 2_000_000.0;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
pub fn now() -> f64 { START.elapsed().as_secs_f64() * 1e6 }

#[derive(Default)]
pub struct Ear { held: VecDeque<[f32; 2]>, at: f64, part: f64, playing: bool, need: Option<f64>, heard: f64, loud: Option<f64>, spare: f64, pub picture: Option<f64>, pub ready: Option<f64>, pub apart: f64, pub gaps: u64 }

impl Ear {
    fn quiet(&mut self) { self.held.clear(); (self.part, self.playing) = (0.0, false) }

    pub fn hear(&mut self, at: f64, samples: &[f32], now: f64) {
        let late = now - at;
        if samples.iter().any(|s| s.abs() > FAINT) { self.loud = Some(at) }
        let need = self.need.get_or_insert(late);
        *need += (late - *need).clamp(-FAR, FAR) * if late > *need { 0.1 } else { 0.001 };
        let end = self.at + self.held.len() as f64 * FRAME;
        if !self.held.is_empty() && (at - end < -FAR || at - end > LONGEST) { self.quiet() }
        if self.held.is_empty() { (self.at, self.part, self.playing) = (at, 0.0, false) }
        else if at - end > FAR / 2.0 { self.held.extend(std::iter::repeat_n([0.0; 2], ((at - end) / FRAME) as usize)) }
        else { self.at += (at - end) * 0.02 }
        self.held.extend(samples.chunks_exact(2).map(|s| [s[0], s[1]]));
        while self.held.len() as f64 * FRAME > LONGEST * 2.0 { self.held.pop_front(); self.at += FRAME }
    }

    /// How long after its moment on the PC the sound is heard here right now, while something can be heard.
    pub fn earliest(&self) -> Option<f64> { (self.playing && self.loud.is_some_and(|l| self.at - l < HUSH)).then_some(self.heard) }

    fn lag(&self, ahead: f64) -> f64 {
        let least = self.need.unwrap_or(0.0) + ahead + SPARE + self.spare;
        self.ready.or(self.picture).map_or(least, |p| p.clamp(least, least + LONGEST / 2.0))
    }

    pub fn fill(&mut self, out: &mut [f32], now: f64, late: f64) {
        out.fill(0.0);
        if self.held.is_empty() { return }
        let heard_at = now + late;
        let want = heard_at - self.lag(late + (out.len() / 2) as f64 * FRAME);
        let mut off = self.at - want;
        let mut from = 0;
        if !self.playing || off.abs() > FAR {
            if off > 0.0 { from = (off / FRAME) as usize }
            else { let n = ((-off / FRAME) as usize).min(self.held.len()); self.held.drain(..n); self.at += n as f64 * FRAME }
            if from * 2 >= out.len() { return }
            (self.playing, off) = (true, 0.0);
        }
        self.heard = heard_at - self.at;
        if let Some(p) = self.picture { self.apart = heard_at - self.at - p }
        self.spare = (self.spare - out.len() as f64 / 2.0 / RATE * 100.0).max(0.0);
        let step = 1.0 - (off / 1e6 * 0.5).clamp(-0.01, 0.01);
        for o in out[from * 2..].chunks_exact_mut(2) {
            let (Some(a), Some(b)) = (self.held.front().copied(), self.held.get(1).copied()) else { self.gaps += 1; self.spare = (self.spare + MORE).min(MOST); self.quiet(); return };
            for c in 0..2 { o[c] = a[c] + (b[c] - a[c]) * self.part as f32 }
            self.part += step;
            while self.part >= 1.0 { self.part -= 1.0; self.held.pop_front(); self.at += FRAME }
        }
    }
}

pub struct Voice { run: u32, last: u32, decoder: OpusDecoder }

impl Voice {
    pub fn new(run: u32) -> Option<Self> { Some(Voice { run, last: 0, decoder: OpusDecoder::new(RATE as u32, 2).ok()? }) }

    pub fn read(&mut self, h: sound::Head, body: &[u8]) -> Vec<(f64, Vec<f32>)> {
        if h.n <= self.last { return vec![] }
        let lost = if self.last == 0 { 0 } else { (h.n - self.last - 1).min(3) };
        self.last = h.n;
        let mut all = vec![];
        for i in (1..=lost).rev() { let mut out = vec![]; if self.decoder.decode_plc(PART, &mut out).is_ok() { all.push((h.at as f64 - f64::from(i) * PART as f64 * FRAME, out)) } }
        let mut out = vec![];
        if self.decoder.decode_packet(body, &mut out).is_ok() { all.push((h.at as f64, out)) }
        all
    }
}

pub async fn listen(line: Connection, eye: crate::screen::Eye) {
    let mut voice: Option<Voice> = None;
    while let Ok(d) = line.read_datagram().await {
        let Some((head, body)) = sound::unpack(&d) else { continue };
        if head.run != eye.sound.load(Relaxed) { continue }
        if voice.as_ref().is_none_or(|v| v.run != head.run) { voice = Voice::new(head.run); *eye.ear.lock().unwrap_or_else(|e| e.into_inner()) = Ear::default() }
        let Some(v) = &mut voice else { return };
        let parts = v.read(head, body);
        let mut ear = eye.ear.lock().unwrap_or_else(|e| e.into_inner());
        for (at, samples) in parts { ear.hear(at, &samples, now()) }
    }
    std::future::pending().await
}

pub fn open(ear: Arc<Mutex<Ear>>) -> Result<AudioOutput, String> {
    let spec = AudioOutputSpec::new(SampleFormat::F32, RATE as u32, 2).target_latency(Duration::from_millis(10)).on_render(move |out, info| {
        let frames = out.len() / 2;
        ear.lock().unwrap_or_else(|e| e.into_inner()).fill(out, now(), info.latency_frames() as f64 * FRAME);
        frames
    });
    let out = AudioOutput::open(spec).map_err(|e| e.to_string())?;
    out.play();
    Ok(out)
}

impl Lupa {
    pub fn want_sound(&mut self, want: bool) {
        let want = want && !self.screen.mute && self.rights.has(Right::Sound);
        if want == self.screen.speaker.is_some() || want && !self.screen.sound_trouble.is_empty() { return }
        if !want { self.screen.speaker = None; self.screen.eye.sound.fetch_add(1, Relaxed); return self.say(json!({"sound": null})) }
        match open(self.screen.eye.ear.clone()) {
            Ok(o) => { let run = self.screen.eye.sound.fetch_add(1, Relaxed) + 1; self.screen.speaker = Some(o); self.say(json!({"sound": run})) }
            Err(why) => self.screen.sound_trouble = format!("No sound: {why}"),
        }
    }

    pub fn told_sound(&mut self, v: &Value) { if let Some(why) = v["trouble"].as_str() { self.screen.speaker = None; self.screen.sound_trouble = format!("No sound: {why}") } }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: usize = 480;

    fn part(at: f64) -> Vec<f32> { (0..PART).flat_map(|i| [((at + i as f64 * FRAME) / 1e6) as f32; 2]).collect() }

    fn run(seconds: usize, picture: f64, trip: impl Fn(usize) -> f64, drift: f64) -> (Ear, f64) {
        let mut e = Ear { picture: Some(picture), ..Ear::default() };
        let mut waiting: Vec<(f64, usize)> = (0..seconds * 100).map(|n| (((n + 1) as f64 * 10_000.0) * drift + trip(n), n)).collect();
        waiting.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut next, mut worst) = (0, 0.0f64);
        for i in 0..seconds * 100 {
            let t = i as f64 * 10_000.0;
            while next < waiting.len() && waiting[next].0 <= t { let at = waiting[next].1 as f64 * 10_000.0 * drift; e.hear(at, &part(at), waiting[next].0); next += 1 }
            e.fill(&mut [0.0; OUT * 2], t, 10_000.0);
            if t > 5e6 { worst = worst.max(e.apart.abs()) }
        }
        (e, worst)
    }

    #[test]
    fn sound_stays_with_the_picture_for_ten_minutes() {
        for drift in [1.0, 1.0002, 0.9998] {
            let (e, worst) = run(600, 70_000.0, |n| 20_000.0 + (n % 7) as f64 * 1500.0, drift);
            assert!(worst < 20_000.0, "{worst} us apart at {drift}");
            assert!(e.gaps <= 1, "{} gaps at {drift}", e.gaps);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs DOME_LINK, a link of a real computer"]
    async fn stays_together_with_a_real_computer() {
        use dome_remote::net::{self, Inbox, Reach, put};
        let (pc, code) = net::read_link(&std::env::var("DOME_LINK").unwrap()).unwrap();
        let minutes: u64 = std::env::var("DOME_MINUTES").map_or(1, |m| m.parse().unwrap());
        let end = net::bind(iroh::SecretKey::generate(), &Reach::Free).await.unwrap();
        end.online().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let line = end.connect(pc, net::ALPN).await.unwrap();
        let (mut w, r) = line.open_bi().await.unwrap();
        put(&mut w, &json!({"v": net::VERSION, "pair": {"code": code, "name": "sound test"}})).await.unwrap();
        let mut inbox = Inbox::new(r, 16 << 20);
        inbox.next().await.unwrap();
        let eye = crate::screen::Eye::default();
        eye.run.store(1, Relaxed);
        eye.sound.store(1, Relaxed);
        eye.calm.store(true, Relaxed);
        tokio::spawn(crate::screen::watch(line.clone(), eye.clone(), Arc::new(|| {})));
        tokio::spawn(listen(line.clone(), eye.clone()));
        put(&mut w, &json!({"screen": {"run": 1, "output": "", "width": 1280, "height": 720, "fps": 60}})).await.unwrap();
        put(&mut w, &json!({"sound": 1})).await.unwrap();
        let out = open(eye.ear.clone()).unwrap();
        out.set_muted(true);
        let (mut all, begun) = (vec![], Instant::now());
        while begun.elapsed() < Duration::from_secs(minutes * 60) {
            put(&mut w, &json!({"ping": 1})).await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
            if begun.elapsed() > Duration::from_secs(10) { all.push(eye.ear.lock().unwrap().apart / 1000.0) }
        }
        all.sort_by(f64::total_cmp);
        let ear = eye.ear.lock().unwrap();
        let out_of = all.iter().filter(|a| a.abs() > 50.0).count();
        println!("{out_of} of {} looks were over 50 ms apart", all.len());
        println!("apart in ms: {:.1} to {:.1}, half below {:.1}; {} gaps, picture lag {:?}, need {:?}, pictures {}, direct {}", all[0], all[all.len() - 1], all[all.len() / 2], ear.gaps, ear.picture, ear.need, eye.seen.lock().unwrap().pictures, net::direct(&line));
        assert!(all[0] > -50.0 && all[all.len() - 1] < 50.0);
    }

    #[test]
    fn a_picture_waits_for_sound_but_not_for_silence() {
        let mut e = Ear { picture: Some(20_000.0), ..Ear::default() };
        let mut go = |from: usize, till: usize, loud: bool| { for n in from..till { let at = n as f64 * 10_000.0; e.hear(at, &[if loud { 0.1 } else { 0.0 }; PART * 2], at + 10_000.0); e.fill(&mut [0.0; OUT * 2], at + 10_000.0, 10_000.0) } e.earliest().is_some() };
        assert_eq!([go(0, 300, false), go(300, 400, true), go(400, 500, false), go(500, 800, false)], [false, true, true, false]);
    }

    #[test]
    fn a_fast_picture_does_not_starve_the_sound() {
        let (e, worst) = run(60, 20_000.0, |n| 15_000.0 + (n % 5) as f64 * 2000.0, 1.0);
        assert!(worst < 50_000.0 && e.gaps <= 1, "{worst} {}", e.gaps);
    }

    #[test]
    fn a_pause_or_a_jump_in_time_is_caught_up() {
        let mut e = Ear { picture: Some(60_000.0), ..Ear::default() };
        for start in [0.0, 9e6, 3e6] {
            for i in 0..400 {
                let at = start + i as f64 * 10_000.0;
                e.hear(at, &part(at), at + 30_000.0);
                e.fill(&mut [0.0; OUT * 2], at + 30_000.0, 10_000.0);
            }
            assert!(e.apart.abs() < 25_000.0, "{} after {start}", e.apart);
        }
    }

    #[test]
    fn late_packets_are_dropped_and_lost_ones_are_filled() {
        let mut v = Voice::new(1).unwrap();
        let h = |n| sound::Head { run: 1, n, at: i64::from(n) * 10_000 };
        let quiet = [0xf4, 0xff, 0xfe];
        assert_eq!(v.read(h(5), &quiet).len(), 1);
        assert!(v.read(h(4), &quiet).is_empty());
        let got = v.read(h(8), &quiet);
        assert_eq!(got.iter().map(|g| g.0 as i64).collect::<Vec<_>>(), [60_000, 70_000, 80_000]);
        assert!(got.iter().all(|g| g.1.len() == PART * 2));
    }
}
