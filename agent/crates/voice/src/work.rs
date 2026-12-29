use crate::{Hint, Spans, Stt, audio::{File, Mic, RETRY}, level, take::{Job, Opts, Say, Take}};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel}, time::{Duration, Instant}};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order { Start(Opts), Pause(u64), Resume(u64), Stop(u64), Cancel(u64), File { id: u64, path: String, #[serde(flatten)] hint: Hint } }

pub enum Input { Order(Order), Pcm(u64, Option<Vec<f32>>), Done(u64, Answer), NoModel, Closed }
pub enum Answer { Spans(Spans, usize), Text { text: String, lang: String, last: bool, cut: usize }, Failed(String) }

pub type Open = Box<dyn Fn(&Opts, u64, Sender<Input>) -> anyhow::Result<Box<dyn Send>>>;

pub fn mic() -> Open { Box::new(|o, turn, tx| Ok(Box::new(Mic::open(&o.device, o.output, tx, move |p| Input::Pcm(turn, p))?))) }

struct Live { take: Take, mic: Option<Box<dyn Send>>, turn: u64, last: Instant, lost: Option<Instant>, told: Instant }
struct Reading { take: Take, file: File, ended: bool }

const LOST: Duration = Duration::from_secs(5);

pub type Load = Box<dyn FnOnce() -> anyhow::Result<Box<dyn Stt>> + Send>;

pub fn run(load: Load, open: Open, tx: Sender<Input>, rx: Receiver<Input>, say: impl Fn(Value)) {
    let (jobs, work) = channel::<(u64, Job, Hint)>();
    let back = tx.clone();
    std::thread::spawn(move || {
        let mut stt = match load() { Ok(s) => s, Err(e) => { eprintln!("speech: {e}"); let _ = back.send(Input::NoModel); return } };
        while let Ok((id, job, hint)) = work.recv() {
        let r = match job {
            Job::Spans(p) => stt.spans(&p).map(|s| Answer::Spans(s, p.len())),
            Job::Text { pcm, last, cut } => stt.text(&pcm, &hint).map(|(text, lang)| Answer::Text { text, lang, last, cut }),
        };
        if back.send(Input::Done(id, r.unwrap_or_else(|e| Answer::Failed(e.to_string())))).is_err() { return }
        }
    });
    let (mut lives, mut files, mut busy, mut turn): ([Option<Live>; 2], VecDeque<Reading>, bool, u64) = ([None, None], VecDeque::new(), false, 0);
    loop {
        let got = rx.recv_timeout(Duration::from_millis(100));
        match got {
            Ok(Input::NoModel) => { say(json!({"ev":"error","id":0,"text":"NoSpeechModel"})); return }
            Ok(Input::Closed) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Input::Order(Order::Start(o))) => {
                let slot = usize::from(o.output);
                if let Some(l) = lives[slot].take() { say(json!({"ev":"ended","id":l.take.o.id})); }
                turn += 1;
                let now = Instant::now();
                match open(&o, turn, tx.clone()) {
                    Ok(m) => { say(json!({"ev":"listening","id":o.id})); lives[slot] = Some(Live { take: Take::new(o), mic: Some(m), turn, last: now, lost: None, told: now }) }
                    Err(e) => { eprintln!("mic: {e}"); say(json!({"ev":"error","id":o.id,"text":"NoMicrophone"})) }
                }
            }
            Ok(Input::Order(Order::Cancel(id))) => {
                let mut hit = false;
                for slot in &mut lives {
                    if slot.as_ref().is_some_and(|l| l.take.o.id == id) { *slot = None; hit = true }
                }
                let n = files.len();
                files.retain(|f| f.take.o.id != id);
                if hit || files.len() != n { say(json!({"ev":"ended","id":id})) }
            }
            Ok(Input::Order(Order::File { id, path, hint })) => match File::open(&path) {
                Ok(file) => files.push_back(Reading { take: Take::new(Opts { id, hold: true, hint, ..Default::default() }), file, ended: false }),
                Err(e) => say(json!({"ev":"error","id":id,"text":e.to_string()})),
            },
            Ok(Input::Order(o)) => {
                for l in lives.iter_mut().flatten() {
                    let id = l.take.o.id;
                    match &o {
                        Order::Stop(want) if *want == id => { l.take.finish(); l.mic = None; say(json!({"ev":"reading","id":id})) }
                        Order::Pause(want) if *want == id => { l.take.paused = true; l.mic = None; say(json!({"ev":"paused","id":id})) }
                        Order::Resume(want) if *want == id && l.take.paused => {
                            turn += 1;
                            match open(&l.take.o, turn, tx.clone()) {
                                Ok(m) => { l.take.paused = false; l.mic = Some(m); l.turn = turn; l.last = Instant::now(); say(json!({"ev":"listening","id":id})) }
                                Err(_) => say(json!({"ev":"error","id":id,"text":"NoMicrophone"})),
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Input::Pcm(t, pcm)) => if let Some(l) = lives.iter_mut().flatten().find(|l| l.turn == t && l.mic.is_some()) {
                match pcm {
                    Some(p) => {
                        (l.last, l.lost) = (Instant::now(), None);
                        l.take.push(&p);
                        if l.told.elapsed() >= Duration::from_millis(50) { l.told = Instant::now(); say(json!({"ev":"level","id":l.take.o.id,"v":(level(&p) * 1000.0).round() / 1000.0})) }
                    }
                    None => { l.mic = None; l.lost.get_or_insert_with(Instant::now); l.last = Instant::now(); }
                }
            },
            Ok(Input::Done(id, a)) => {
                busy = false;
                if let Some(slot) = lives.iter_mut().find(|l| l.as_ref().is_some_and(|l| l.take.o.id == id)) {
                    if apply(&mut slot.as_mut().unwrap().take, id, a, &say) { *slot = None }
                } else if let Some(i) = files.iter().position(|f| f.take.o.id == id) && apply(&mut files[i].take, id, a, &say) { files.remove(i); }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        for slot in lives.iter_mut() {
            let Some(l) = slot else { continue };
            if l.take.paused { continue }
            let since = *l.lost.get_or_insert(l.last);
            if l.mic.is_some() && l.last.elapsed() < Duration::from_secs(2) { l.lost = None }
            else if l.mic.is_none() && l.lost.is_some() && !l.take.ending() && l.last.elapsed() >= RETRY {
                l.last = Instant::now();
                turn += 1;
                if let Ok(m) = open(&l.take.o, turn, tx.clone()) { (l.mic, l.turn) = (Some(m), turn) }
            }
            if since.elapsed() >= LOST && l.lost.is_some() && !l.take.ending() {
                l.mic = None;
                if l.take.heard() { l.take.finish(); say(json!({"ev":"reading","id":l.take.o.id})) } else { say(json!({"ev":"error","id":l.take.o.id,"text":"NoMicrophone"})); *slot = None }
            }
        }
        if busy { continue }
        let mut started = false;
        for l in lives.iter_mut().flatten() {
            if let Some(j) = l.take.next() { busy = jobs.send((l.take.o.id, j, l.take.hint())).is_ok(); started = true; break }
        }
        if started { continue }
        if lives.iter().flatten().any(|l| l.take.ending()) { continue }
        if let Some(f) = files.front_mut() {
            while !f.ended && f.take.room() { match f.file.read() {
                Ok(Some(p)) => f.take.push(&p),
                Ok(None) => { f.ended = true; f.take.finish() }
                Err(e) => { say(json!({"ev":"error","id":f.take.o.id,"text":e.to_string()})); files.pop_front(); break }
            }}
            if let Some(f) = files.front_mut() && let Some(j) = f.take.next() { busy = jobs.send((f.take.o.id, j, f.take.hint())).is_ok() }
        }
    }
}

fn apply(t: &mut Take, id: u64, a: Answer, say: &impl Fn(Value)) -> bool {
    let was = t.ending();
    let at = t.onset();
    let out = match a {
        Answer::Spans(s, n) => t.spans(s, n),
        Answer::Text { text, lang, last, cut } => t.text(text, lang, last, cut),
        Answer::Failed(e) => { eprintln!("speech: {e}"); say(json!({"ev":"error","id":id,"text":"SpeechFailed"})); return true }
    };
    if !was && t.ending() { say(json!({"ev":"reading","id":id})) }
    match out {
        Some(Say::Partial(p)) => say(json!({"ev":"partial","id":id,"text":p})),
        Some(Say::Final(f)) => {
            let mut v = json!({"ev":"final","id":id,"text":f,"lang":t.lang});
            if t.o.output { v["at"] = at.into() }
            say(v);
            return true
        }
        None => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RATE;
    use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};

    struct Fake;
    impl Stt for Fake {
        fn spans(&mut self, p: &[f32]) -> anyhow::Result<Spans> {
            let loud: Vec<usize> = p.iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(i, _)| i).collect();
            Ok(loud.first().map(|a| (*a as f32 / RATE as f32, (*loud.last().unwrap() + 1) as f32 / RATE as f32)).into_iter().collect())
        }
        fn text(&mut self, _: &[f32], h: &Hint) -> anyhow::Result<(String, String)> { std::thread::sleep(Duration::from_millis(30)); Ok(("hola".into(), h.lang.clone())) }
    }

    struct Bench { tx: Sender<Input>, said: Arc<Mutex<Vec<Value>>>, opened: Arc<AtomicUsize> }

    impl Bench {
        fn new(tape: &'static [f32], fails: usize) -> Bench { Bench::both(tape, tape, fails, 0) }
        fn both(tape_in: &'static [f32], tape_out: &'static [f32], fails_in: usize, fails_out: usize) -> Bench {
            let (tx, rx) = channel();
            let said: Arc<Mutex<Vec<Value>>> = Default::default();
            let opened = Arc::new(AtomicUsize::new(0));
            let (s, o, t) = (said.clone(), opened.clone(), tx.clone());
            std::thread::spawn(move || run(Box::new(|| Ok(Box::new(Fake))), Box::new(move |opts, turn, tx| {
                let is_out = opts.output;
                let n = o.fetch_add(1, Ordering::SeqCst);
                let (tape, fails) = if is_out { (tape_out, fails_out) } else { (tape_in, fails_in) };
                std::thread::spawn(move || {
                    for v in tape { if tx.send(Input::Pcm(turn, Some(vec![*v; RATE / 10]))).is_err() { return } std::thread::sleep(Duration::from_millis(2)); }
                    if n < fails { let _ = tx.send(Input::Pcm(turn, None)); }
                });
                Ok(Box::new(()))
            }), t, rx, move |v| s.lock().unwrap().push(v)));
            Bench { tx, said, opened }
        }
        fn order(&self, v: Value) { self.tx.send(Input::Order(serde_json::from_value(v).unwrap())).unwrap() }
        fn wait(&self, ev: &str) -> Value {
            for _ in 0..800 { if let Some(v) = self.said.lock().unwrap().iter().find(|v| v["ev"] == ev) { return v.clone() } std::thread::sleep(Duration::from_millis(10)); }
            panic!("no {ev}: {:?}", self.said.lock().unwrap())
        }
        fn wait_for(&self, f: impl Fn(&[Value]) -> bool) -> Vec<Value> {
            for _ in 0..800 { let all = self.said.lock().unwrap().clone(); if f(&all) { return all } std::thread::sleep(Duration::from_millis(10)); }
            panic!("not seen: {:?}", self.said.lock().unwrap())
        }
        fn count(&self, ev: &str) -> usize { self.said.lock().unwrap().iter().filter(|v| v["ev"] == ev).count() }
    }

    const TALK: &[f32] = &[0.0, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    const SPEAK: &[f32] = &[0.0, 0.0, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];

    #[test]
    fn one_final_per_take_and_a_cancelled_one_stays_silent() {
        let b = Bench::new(TALK, 0);
        b.order(json!({"start":{"id":1,"silence":0.8,"wait":5.0,"lang":"es"}}));
        assert_eq!(b.wait("final"), json!({"ev":"final","id":1,"text":"hola","lang":"es"}));
        b.order(json!({"stop":1}));
        b.order(json!({"start":{"id":2,"hold":true}}));
        std::thread::sleep(Duration::from_millis(100));
        b.order(json!({"stop":2}));
        b.order(json!({"cancel":2}));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(b.count("final"), 1);
        assert_eq!(b.wait("ended")["id"], 2);
    }

    #[test]
    fn a_device_that_drops_out_is_opened_again() {
        let b = Bench::new(TALK, 1);
        b.order(json!({"start":{"id":1,"hold":true}}));
        for _ in 0..200 { if b.opened.load(Ordering::SeqCst) == 2 { break } std::thread::sleep(Duration::from_millis(10)); }
        assert_eq!(b.opened.load(Ordering::SeqCst), 2);
        b.order(json!({"stop":1}));
        assert_eq!(b.wait("final")["text"], "hola");
        assert_eq!(b.count("error"), 0);
    }

    #[test]
    fn no_sound_at_all_is_a_missing_microphone() {
        let b = Bench::new(&[], 0);
        b.order(json!({"start":{"id":1,"hold":true}}));
        assert_eq!(b.wait("error")["text"], "NoMicrophone");
    }

    #[test]
    fn a_file_waits_for_the_microphone_and_still_finishes() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.wav");
        let mut raw = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data".to_vec();
        raw.extend((RATE as u32 * 120).to_le_bytes());
        raw.extend(std::iter::repeat_n(8192i16.to_le_bytes(), RATE * 60).flatten());
        std::fs::write(&p, raw).unwrap();
        let b = Bench::new(TALK, 0);
        b.order(json!({"file":{"id":7,"path":p,"lang":"en"}}));
        b.order(json!({"start":{"id":8,"silence":0.8,"wait":5.0}}));
        for _ in 0..500 { if b.count("final") == 2 { break } std::thread::sleep(Duration::from_millis(10)); }
        let f: Vec<Value> = b.said.lock().unwrap().iter().filter(|v| v["ev"] == "final").cloned().collect();
        assert_eq!(f.iter().find(|v| v["id"] == 7).unwrap()["text"], "hola hola hola");
        b.order(json!({"file":{"id":9,"path":"/nope"}}));
        assert_eq!(b.wait("error")["text"], "NoFile");
    }

    #[test]
    fn the_microphone_and_the_computer_play_in_one_worker() {
        let b = Bench::both(TALK, SPEAK, 0, 0);
        b.order(json!({"start":{"id":1,"hold":true}}));
        b.order(json!({"start":{"id":2,"output":true,"silence":0.4,"wait":0.0}}));
        let all = b.wait_for(|v| v.iter().any(|e| e["ev"] == "final" && e["id"] == 2));
        assert!(all.iter().all(|e| !(e["ev"] == "ended" && e["id"] == 1)), "the microphone stays live: {all:?}");
        let out = all.iter().find(|e| e["ev"] == "final" && e["id"] == 2).unwrap();
        assert_eq!(out["text"], "hola");
        assert!(out["at"].as_i64().unwrap_or(0) > 1_600_000_000_000, "timed: {out}");
        assert_eq!(b.opened.load(Ordering::SeqCst), 2, "one model, two recorders");
        b.order(json!({"stop":1}));
        let done = b.wait_for(|v| v.iter().any(|e| e["ev"] == "final" && e["id"] == 1));
        assert!(done.iter().any(|e| e["ev"] == "final" && e["id"] == 1) && done.iter().all(|e| !(e["ev"] == "ended" && e["id"] == 1)), "ending the PC take only ends it");
    }
}
