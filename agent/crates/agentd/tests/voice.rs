#![cfg(feature = "voice")]
use agentd::{Daemon, Parts, config::Session, voice::Voice};
use dome_core::{agent::Scripted, *};
use dome_voice::{Stt, level};
use std::{sync::{Arc, Mutex}, time::Duration};

struct Heard(&'static str);

impl Stt for Heard {
    fn transcribe(&self, pcm: &[f32]) -> anyhow::Result<String> { Ok(if level(pcm) > 0.02 { self.0.into() } else { String::new() }) }
    fn done(&self, pcm: &[f32], silence: f32) -> bool {
        let tail = (silence * 16_000.0) as usize;
        pcm.len() > tail && level(pcm) > 0.02 && level(&pcm[pcm.len() - tail..]) < 0.005
    }
}

fn daemon(turns: Vec<Turn>, dir: &std::path::Path) -> Arc<Daemon> {
    Daemon::new(Session { confirm_secs: 4, ..Default::default() }, Parts {
        model: Arc::new(Scripted(Mutex::new(turns))), tools: registry(), mem: Arc::new(dome_memory::Store::open(dir).unwrap()),
        screen: None, input: None, screen_rect: Rect { x: 0, y: 0, w: 1920, h: 1080 } })
}

#[tokio::test(flavor = "multi_thread")]
async fn spoken_confirms_and_push_to_talk_through_the_real_mic() {
    if std::env::var("DOME_TEST_MIC").is_err() { return }
    let dir = tempfile::tempdir().unwrap();
    let d = daemon(vec![Turn { text: "Opened it.".into(), ..Default::default() }], dir.path());

    assert!(Voice::new(Arc::new(Heard("yes, destroy")), 4).confirm(d.clone(), "Destroy VM playground?".into()).await);
    assert!(!Voice::new(Arc::new(Heard("yes")), 4).confirm(d.clone(), "Destroy VM playground?".into()).await, "risky needs the action word");
    assert!(Voice::new(Arc::new(Heard("yeah")), 4).confirm(d.clone(), "Save file?".into()).await);

    let mut rx = d.s.events.subscribe();
    let v = Voice::new(Arc::new(Heard("open my newest screenshot")), 4);
    v.ptt(d.clone(), true);
    let mut got = (false, false, String::new());
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while let Ok(e) = rx.recv().await {
            match e {
                Event::State { s: State::Listening } => got.0 = true,
                Event::Level { .. } => got.1 = true,
                Event::Reply { text, done: false, .. } => got.2.push_str(&text),
                Event::Reply { done: true, .. } => break,
                _ => {}
            }
        }
    }).await;
    assert_eq!(got, (true, true, "Opened it.".into()), "listened, showed the voice level, stopped on silence, asked, replied");
    let h = d.hist.lock().await;
    assert!(matches!(&h[0], Msg::User(t) if t.starts_with("open my newest screenshot")));
}
