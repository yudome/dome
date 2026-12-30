use crate::{Hint, RATE, Spans};
use serde::Deserialize;

const CHECK: usize = RATE / 5;
const HELD: usize = RATE * 2;
const PARTIAL: usize = RATE * 2 / 5;
const ROLL: usize = RATE;
const LAP: usize = RATE * 3 / 2;
const PAUSE: f32 = 0.3;
const LONG: usize = RATE * 24;
pub const FULL: usize = RATE * 28;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Opts { pub id: u64, pub hold: bool, pub live: bool, pub silence: f32, pub wait: f32, pub max: f32, pub device: String, pub output: bool, #[serde(flatten)] pub hint: Hint }

#[derive(Debug, PartialEq)]
pub enum Job { Spans(Vec<f32>), Text { pcm: Vec<f32>, last: bool, cut: usize } }

#[derive(Debug, PartialEq)]
pub enum Say { Partial(String), Final(String) }

pub struct Take {
    pub o: Opts, buf: Vec<f32>, done: String, total: usize, checked: usize, read: usize,
    spans: Spans, seen: usize, ready: bool, heard: bool, quiet: usize, ending: bool, working: bool, pub paused: bool, pub lang: String, last: (usize, String),
    started_ms: i64, onset_ms: i64,
}

pub fn cut(spans: &Spans, len: usize) -> usize {
    let at = |s: f32| ((s * RATE as f32) as usize).min(len);
    let ends = spans.windows(2).map(|w| (w[1].0 - w[0].1, at((w[0].1 + w[1].0) / 2.0))).chain(spans.last().map(|l| (len as f32 / RATE as f32 - l.1, len)));
    ends.filter(|(gap, end)| *gap > 0.15 && *end > RATE * 8).max_by(|a, b| a.0.total_cmp(&b.0)).map_or(len, |g| g.1)
}

fn glue(a: &str, b: &str) -> String { if a.is_empty() || b.is_empty() { format!("{a}{b}") } else { format!("{a} {b}") } }

impl Take {
    pub fn new(o: Opts) -> Self {
        Take { o, buf: vec![], done: String::new(), total: 0, checked: 0, read: 0, spans: vec![], seen: 0, ready: false, heard: false, quiet: 0, ending: false, working: false, paused: false, lang: String::new(), last: Default::default(), started_ms: now_ms(), onset_ms: 0 }
    }

    pub fn onset(&self) -> i64 { if self.onset_ms > 0 { self.onset_ms } else { now_ms() } }

    pub fn push(&mut self, pcm: &[f32]) {
        if self.paused || self.ending { return }
        self.buf.extend_from_slice(pcm);
        self.total += pcm.len();
        if self.buf.len() > FULL + RATE * 30 { self.drop_front(self.buf.len() - FULL - RATE * 30); }
    }

    fn drop_front(&mut self, n: usize) {
        let n = n.min(self.buf.len());
        let by = n as f32 / RATE as f32;
        self.buf.drain(..n);
        if n > 0 { self.last = Default::default() }
        self.seen = self.seen.saturating_sub(n);
        self.spans.retain_mut(|s| { *s = ((s.0 - by).max(0.0), s.1 - by); s.1 > 0.0 });
    }

    fn from(&self) -> usize { self.seen.saturating_sub(LAP) }

    pub fn room(&self) -> bool { self.buf.len() < FULL }
    pub fn held(&self) -> usize { self.buf.len() }
    pub fn finish(&mut self) { self.ending = true }
    pub fn ending(&self) -> bool { self.ending }
    pub fn heard(&self) -> bool { self.heard }
    pub fn hint(&self) -> Hint { self.o.hint.clone() }

    pub fn next(&mut self) -> Option<Job> {
        if self.working { return None }
        if self.o.max > 0.0 && self.total as f32 / RATE as f32 >= self.o.max { self.ending = true }
        let n = self.buf.len();
        let job = if !self.ready {
            if !self.ending && self.total - self.checked < (if self.o.hold && !self.o.live { HELD } else { CHECK }) { return None }
            self.checked = self.total;
            Job::Spans(self.buf[self.from()..n].to_vec())
        } else if n >= LONG { let c = cut(&self.spans, n.min(FULL)); Job::Text { pcm: self.buf[..c].to_vec(), last: false, cut: c } }
        else { self.last.0 = n; Job::Text { pcm: self.buf.clone(), last: self.ending, cut: if self.ending { n } else { 0 } } };
        self.working = true;
        Some(job)
    }

    pub fn spans(&mut self, fresh: Spans, len: usize) -> Option<Say> {
        self.working = false;
        let secs = |n: usize| n as f32 / RATE as f32;
        let from = self.from();
        let (cut, len) = (secs(from), from + len);
        self.spans.retain_mut(|s| { s.1 = s.1.min(cut); s.0 < cut });
        for (a, b) in fresh.into_iter().map(|(a, b)| (a + cut, b + cut)) {
            match self.spans.last_mut() { Some(l) if a - l.1 < 0.1 => l.1 = b, _ => self.spans.push((a, b)) }
        }
        if self.onset_ms == 0 && let Some(first) = self.spans.first() {
            let abs = self.total.saturating_sub(self.buf.len()) as f32 / RATE as f32 + first.0;
            self.onset_ms = self.started_ms + (abs * 1000.0).round() as i64;
        }
        self.seen = len;
        let known = self.total - self.buf.len().saturating_sub(len);
        let Some(last) = self.spans.last().copied() else {
            let keep = if self.ending { 0 } else { ROLL };
            self.drop_front(len.min(self.buf.len()).saturating_sub(keep));
            if self.ending && self.buf.is_empty() { return Some(Say::Final(std::mem::take(&mut self.done))) }
            if self.ending { return None }
            let still = secs(known.saturating_sub(self.quiet));
            if !self.o.hold && ((!self.heard && still >= self.o.wait && self.o.wait > 0.0) || (self.heard && still >= self.o.silence)) { return Some(Say::Final(std::mem::take(&mut self.done))) }
            return None;
        };
        self.heard = true;
        self.quiet = known - len.saturating_sub((last.1 * RATE as f32) as usize).min(known);
        if !self.o.hold && self.o.silence > 0.0 && secs(known - self.quiet) >= self.o.silence { self.ending = true }
        if self.ending && !self.last.1.is_empty() && last.1 <= secs(self.last.0) { return Some(Say::Final(glue(&self.done, &self.last.1))) }
        let early = !self.o.hold && !self.o.live && secs(known - self.quiet) >= PAUSE && last.1 > secs(self.last.0);
        if self.ending || early || self.buf.len() >= LONG || (self.o.live && self.total - self.read >= PARTIAL.max(self.buf.len() / 8)) { self.read = self.total; self.ready = true; }
        None
    }

    pub fn text(&mut self, text: String, lang: String, last: bool, cut: usize) -> Option<Say> {
        (self.working, self.ready) = (false, false);
        if !lang.is_empty() { self.lang = lang }
        let all = glue(&self.done, &text);
        if !last && cut == 0 { self.last.1 = text }
        if cut > 0 { self.drop_front(cut); self.done = all.clone(); }
        if last && self.buf.is_empty() { return Some(Say::Final(std::mem::take(&mut self.done))) }
        (self.o.live && !all.is_empty()).then_some(Say::Partial(all))
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(o: Opts, secs: &[(f32, bool)], stop: bool) -> (Vec<String>, Option<String>, usize) {
        let (mut t, mut parts, mut most, mut chunks, mut longest) = (Take::new(o), vec![], 0, vec![], 0);
        for (s, loud) in secs { for _ in 0..(s * 50.0) as usize { chunks.push(vec![if *loud { 0.5 } else { 0.0 }; RATE / 50]) } }
        let mut feed = chunks.into_iter();
        loop {
            match feed.next() { Some(c) => t.push(&c), None if stop => t.finish(), None => { assert!(longest <= RATE * 2, "voice detection reads only what is new"); return (parts, None, most) } }
            most = most.max(t.held());
            while let Some(j) = t.next() {
                let say = match j {
                    Job::Spans(p) => { longest = longest.max(p.len()); let s = fake(&p); t.spans(s, p.len()) }
                    Job::Text { pcm, last, cut } => t.text(format!("{:.0}", pcm.iter().filter(|x| **x > 0.0).count() as f32 / RATE as f32), "en".into(), last, cut),
                };
                match say { Some(Say::Final(f)) => return (parts, Some(f), most), Some(Say::Partial(p)) => parts.push(p), None => {} }
            }
        }
    }

    fn fake(p: &[f32]) -> Spans {
        let mut out: Spans = vec![];
        for (i, c) in p.chunks(RATE / 50).enumerate() {
            if c[0] == 0.0 { continue }
            let (a, b) = (i as f32 / 50.0, (i + 1) as f32 / 50.0);
            match out.last_mut() { Some(l) if a - l.1 < 0.1 => l.1 = b, _ => out.push((a, b)) }
        }
        out
    }

    fn o(hold: bool) -> Opts { Opts { hold, live: true, silence: 0.8, wait: 5.0, max: 600.0, ..Default::default() } }

    #[test]
    fn speech_ends_after_a_pause_and_silence_sends_nothing() {
        let (parts, end, _) = run(o(false), &[(1.0, false), (3.0, true), (5.0, false)], false);
        assert_eq!(end.as_deref(), Some("3"));
        assert!(!parts.is_empty(), "it shows text while listening");
        assert_eq!(run(o(false), &[(9.0, false)], false).1.as_deref(), Some(""), "it gives up on silence");
    }

    #[test]
    fn long_speech_is_read_less_often_for_the_live_text() {
        let reads = |secs: f32| run(o(true), &[(secs, true)], false).0.len();
        let (short, long) = (reads(5.0), reads(23.0));
        assert!((8..=12).contains(&short) && (15..=25).contains(&long), "{short} {long}");
    }

    #[test]
    fn without_live_text_speech_is_read_in_the_pause_that_ends_it() {
        let reads = |hold, secs: &[(f32, bool)], stop| {
            let (mut t, mut spans, mut texts) = (Take::new(Opts { live: false, ..o(hold) }), 0, 0);
            let sound = secs.iter().flat_map(|(s, loud)| std::iter::repeat_n(Some(if *loud { 0.5 } else { 0.0 }), (s * 50.0) as usize));
            for v in sound.chain([None]) {
                match v { Some(v) => t.push(&[v; RATE / 50]), None if stop => t.finish(), None => {} }
                while let Some(j) = t.next() {
                    let say = match j {
                        Job::Spans(p) => { spans += 1; t.spans(fake(&p), p.len()) }
                        Job::Text { last, cut, .. } => { texts += 1; t.text("all".into(), "en".into(), last, cut) }
                    };
                    if say.is_some() { return (spans, texts, say) }
                }
            }
            (spans, texts, None)
        };
        assert_eq!(reads(false, &[(10.0, true), (2.0, false)], false).1, 1, "the read in the pause is the one that is used");
        let (_, texts, end) = reads(false, &[(10.0, true), (0.2, false), (5.0, true), (0.6, false), (3.0, true), (2.0, false)], false);
        assert_eq!((texts, end), (2, Some(Say::Final("all".into()))), "a breath reads nothing, a pause reads once, silence ends it");
        let (_, texts, end) = reads(false, &[(3.0, true), (0.6, false)], false);
        assert_eq!((texts, end), (1, None), "the text is ready before the silence is over");
        let (spans, texts, end) = reads(true, &[(20.0, true)], true);
        assert_eq!((texts, end), (1, Some(Say::Final("all".into()))));
        assert!(spans <= 11, "voice detection rests while the key is held: {spans}");
    }

    #[test]
    fn holding_waits_for_release() {
        assert_eq!(run(o(true), &[(2.0, true), (6.0, false)], false).1, None);
        assert_eq!(run(o(true), &[(2.0, true), (6.0, false), (2.0, true)], true).1.as_deref(), Some("4"));
        assert_eq!(run(o(true), &[], true).1.as_deref(), Some(""), "a tap says nothing");
        assert_eq!(run(o(true), &[(0.2, true)], true).1.as_deref(), Some("0"), "a short word is still read");
    }

    #[test]
    fn what_was_already_read_is_not_read_again() {
        let mut t = Take::new(o(true));
        t.push(&vec![0.5; RATE]);
        let read = |t: &mut Take| match t.next() { Some(Job::Spans(p)) => { let s = fake(&p); (0, t.spans(s, p.len())) } Some(Job::Text { last, cut, .. }) => (1, t.text("one".into(), "en".into(), last, cut)), None => (2, None) };
        assert_eq!((read(&mut t).0, read(&mut t).0), (0, 1));
        t.push(&vec![0.0; RATE]);
        t.finish();
        assert_eq!(read(&mut t), (0, Some(Say::Final("one".into()))));
        let mut t = Take::new(o(true));
        t.push(&vec![0.5; RATE]);
        assert_eq!((read(&mut t).0, read(&mut t).0), (0, 1));
        t.push(&vec![0.5; RATE]);
        t.finish();
        assert_eq!((read(&mut t).1, read(&mut t).0), (None, 1), "new words are read");
    }

    #[test]
    fn long_speech_is_read_in_bounded_parts() {
        let (_, end, most) = run(o(true), &[(15.0, true), (0.5, false), (15.0, true), (0.5, false), (15.0, true), (0.5, false), (15.0, true)], true);
        assert_eq!(end.unwrap().split(' ').map(|n| n.parse::<u32>().unwrap()).sum::<u32>(), 60);
        assert!(most <= FULL, "{most}");
        let (_, end, _) = run(Opts { max: 5.0, ..o(true) }, &[(30.0, true)], false);
        assert_eq!(end.as_deref(), Some("5"), "the limit ends it");
    }

    #[test]
    fn the_cut_falls_in_the_widest_pause() {
        assert_eq!(cut(&vec![(0.0, 10.0), (10.4, 15.0), (16.0, 25.0)], RATE * 25), (15.5 * RATE as f32) as usize);
        assert_eq!(cut(&vec![(0.0, 25.0)], RATE * 25), RATE * 25);
    }
}
