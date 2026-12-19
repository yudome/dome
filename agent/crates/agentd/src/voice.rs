use crate::Daemon;
use dome_core::{Ask, Event, Front, State};
use dome_voice::{Ears, Mic, answer, is_stop, level};
use std::{sync::{Arc, Mutex, atomic::Ordering}, time::{Duration, Instant}};

pub struct Voice { pub ears: Arc<Ears>, mic: Mutex<Option<Mic>>, secs: u64 }

pub fn action_word(q: &str) -> Option<&'static str> {
    let q = q.to_lowercase();
    ["destroy", "delete", "erase", "wipe"].into_iter().find(|w| q.contains(w))
}

impl Voice {
    pub fn new(ears: Ears, secs: u64) -> Arc<Self> { Arc::new(Voice { ears: Arc::new(ears), mic: Mutex::new(None), secs }) }

    async fn hear(&self, m: Mic) -> String {
        let pcm = m.stop();
        let e = self.ears.clone();
        tokio::task::spawn_blocking(move || e.transcribe(&pcm).unwrap_or_default()).await.unwrap_or_default()
    }

    pub fn ptt(self: Arc<Self>, d: Arc<Daemon>, down: bool) {
        tokio::spawn(async move {
            if down {
                let Ok(m) = Mic::start() else { d.s.events.send(Event::Status { text: "no microphone".into() }).ok(); return };
                *self.mic.lock().unwrap() = Some(m);
                d.s.events.send(Event::State { s: State::Listening }).ok();
                let start = Instant::now();
                loop {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let (lv, pcm) = match self.mic.lock().unwrap().as_ref() { Some(m) => (level(&m.tail(960)), m.samples()), None => return };
                    d.s.events.send(Event::Level { v: lv }).ok();
                    if start.elapsed() > Duration::from_millis(1500) && start.elapsed().as_millis() % 300 < 60 {
                        let e = self.ears.clone();
                        if tokio::task::spawn_blocking(move || e.done(&pcm, 0.8)).await.unwrap_or(false) { break }
                    }
                }
            }
            let Some(m) = self.mic.lock().unwrap().take() else { return };
            let text = self.hear(m).await;
            if text.is_empty() { d.s.events.send(Event::State { s: State::Idle }).ok(); return }
            let watch = self.clone().watch_stop(d.clone());
            let _ = d.ask(Ask { text, from: Front::Voice, cwd: None }).await;
            watch.abort();
        });
    }

    fn watch_stop(self: Arc<Self>, d: Arc<Daemon>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let Ok(m) = Mic::start() else { return };
                loop {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    let (e, pcm) = (self.ears.clone(), m.samples());
                    if tokio::task::spawn_blocking(move || e.done(&pcm, 0.4)).await.unwrap_or(false) { break }
                }
                if is_stop(&self.hear(m).await) {
                    d.s.stop.store(true, Ordering::Relaxed);
                    d.s.events.send(Event::Status { text: "stopped".into() }).ok();
                    return;
                }
            }
        })
    }

    pub async fn confirm(self: Arc<Self>, d: Arc<Daemon>, q: String) -> bool {
        let word = action_word(&q);
        let ask = match word { Some(w) => format!("{q} Say \"yes, {w}\" or no"), None => format!("{q} yes or no") };
        d.s.events.send(Event::Status { text: ask }).ok();
        for retry in [false, true] {
            if retry { d.s.events.send(Event::Status { text: "say yes or no".into() }).ok(); }
            d.s.events.send(Event::State { s: State::Listening }).ok();
            let Ok(m) = Mic::start() else { break };
            let end = Instant::now() + Duration::from_secs(self.secs);
            let mut spoke = false;
            while Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let (e, pcm) = (self.ears.clone(), m.samples());
                if tokio::task::spawn_blocking(move || e.done(&pcm, 0.6)).await.unwrap_or(false) { spoke = true; break }
            }
            if !spoke { drop(m.stop()); break }
            match answer(&self.hear(m).await, word) { Some(yes) => { d.s.events.send(Event::State { s: State::Acting }).ok(); return yes } None => continue }
        }
        d.s.events.send(Event::Status { text: "cancelled".into() }).ok();
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn risky_words() {
        assert_eq!(super::action_word("Destroy VM playground?"), Some("destroy"));
        assert_eq!(super::action_word("Save file?"), None);
    }
}
