use crate::{act::Spot, tip};
use rune::{Curve, El, Live, LiveText, Tx};
use std::{any::Any, cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::Duration};

pub(crate) trait Moves {
    fn wake(&self, clock: f64) -> Option<Duration>;
    fn redraws(&self) -> bool { false }
}

struct Kept { of: Spot, seen: bool, value: Rc<dyn Any> }

thread_local! {
    static DRAWN: RefCell<Vec<(Spot, Rc<dyn Moves>)>> = const { RefCell::new(vec![]) };
    static KEPT: RefCell<HashMap<String, Kept>> = RefCell::default();
}

pub(crate) fn begin(spot: &Spot) {
    DRAWN.with(|d| d.borrow_mut().retain(|(at, _)| at != spot));
    KEPT.with(|k| for k in k.borrow_mut().values_mut().filter(|k| k.of == *spot) { k.seen = false });
}

pub(crate) fn end(spot: &Spot) { KEPT.with(|k| k.borrow_mut().retain(|_, k| k.seen || k.of != *spot)) }

pub(crate) fn forget(spot: &Spot) {
    DRAWN.with(|d| d.borrow_mut().retain(|(at, _)| at != spot));
    KEPT.with(|k| k.borrow_mut().retain(|_, k| k.of != *spot));
}

pub(crate) fn nudge(spot: &Spot, tx: &mut Tx) { if DRAWN.with(|d| d.borrow().iter().any(|(at, _)| at == spot)) { tx.wake_after(Duration::ZERO) } }

pub(crate) fn wake(spot: &Spot, clock: f64, tx: &mut Tx) -> bool {
    let mine: Vec<_> = DRAWN.with(|d| d.borrow().iter().filter(|(at, _)| at == spot).map(|(_, m)| m.clone()).collect());
    if let Some(next) = mine.iter().filter_map(|m| m.wake(clock)).min() { tx.wake_after(next) }
    mine.iter().any(|m| m.redraws())
}

pub(crate) fn drawn(moves: Rc<dyn Moves>) { if let Some(spot) = tip::spot() { DRAWN.with(|d| d.borrow_mut().push((spot, moves))) } }

pub(crate) fn track<T: Moves + 'static>(key: impl Into<String>, make: impl FnOnce() -> T) -> Rc<T> { let key: String = key.into(); let value = kept(&key, make); drawn(value.clone()); value }

pub(crate) fn starts(e: El) -> El { e.on_layout_any(|_, tx| { tx.wake_after(Duration::ZERO); tx.live_only() }) }

pub(crate) fn kept<T: 'static>(key: &str, make: impl FnOnce() -> T) -> Rc<T> {
    let Some(spot) = tip::spot() else { return Rc::new(make()) };
    KEPT.with(|k| {
        let mut all = k.borrow_mut();
        let at = (0..).map(|n| format!("{} {} {key} {n}", spot.name, spot.screen.name)).find(|at| !all.get(at).is_some_and(|k| k.seen)).unwrap();
        let old = all.get_mut(&at).and_then(|k| { k.seen = true; k.value.clone().downcast().ok() });
        old.unwrap_or_else(|| { let value = Rc::new(make()); all.insert(at, Kept { of: spot, seen: true, value: value.clone() }); value })
    })
}

pub(crate) fn color(key: &str, to: rune::Color, curve: Curve) -> rune::live::Binding<rune::Color> {
    let live = kept(key, || Live::new(to));
    live.set(to);
    live.smooth_with(curve)
}

#[derive(Default)]
struct Run { id: Option<u64>, steps: Vec<([f32; 4], Curve)>, at: usize, from: [f32; 4], since: Option<f64> }

pub(crate) struct Lane { run: RefCell<Run>, pub(crate) now: Live<[f32; 4]> }

impl Lane {
    pub(crate) fn new() -> Self { Self { run: RefCell::default(), now: Live::new([0.0; 4]) } }
    pub(crate) fn start(&self, from: [f32; 4]) {
        let mut run = self.run.borrow_mut();
        if run.id.is_none() { self.now.set(from); run.id = Some(u64::MAX) }
    }
    pub(crate) fn play(&self, id: u64, steps: Vec<([f32; 4], Curve)>) {
        let mut run = self.run.borrow_mut();
        if run.id == Some(id) { return }
        let Some((last, _)) = steps.last() else { return };
        if run.id.is_none() { self.now.set(*last); *run = Run { id: Some(id), at: steps.len(), steps, ..Run::default() } } else { *run = Run { id: Some(id), steps, at: 0, from: self.now.get(), since: None } }
    }
}

pub(crate) fn left(curve: Curve, spent: f32) -> f32 {
    match curve {
        Curve::Tween { duration, easing } => 1.0 - easing.eval(spent / duration),
        Curve::Spring(s) => s.sample(1.0, 0.0, 0.0, spent).0,
        _ => 0.0,
    }
}

impl Moves for Lane {
    fn wake(&self, clock: f64) -> Option<Duration> {
        let mut run = self.run.borrow_mut();
        while let Some((to, curve)) = run.steps.get(run.at).copied() {
            let since = *run.since.get_or_insert(clock);
            let (spent, long) = (clock - since, f64::from(curve.logical_duration()));
            if clock.is_finite() && spent < long {
                let left = left(curve, spent as f32);
                self.now.set(std::array::from_fn(|i| to[i] + (run.from[i] - to[i]) * left));
                return Some(Duration::ZERO)
            }
            self.now.set(to);
            (run.from, run.at, run.since) = (to, run.at + 1, Some(since + long));
        }
        None
    }
}

pub(crate) struct Slide { lane: Lane, pub(crate) long: Cell<f32>, shown: Cell<f32> }

impl Slide {
    pub(crate) fn new() -> Self { Self { lane: Lane::new(), long: Cell::new(0.0), shown: Cell::new(0.0) } }
    pub(crate) fn glide(&self, to: f32, curve: Curve) -> f32 {
        self.lane.play(u64::from(to.to_bits()), vec![([to; 4], curve)]);
        self.shown.set(self.lane.now.get()[0]);
        self.shown.get()
    }
    pub(crate) fn to(&self, to: f32, curve: Curve) -> f32 {
        if self.lane.run.borrow().id.is_none() { self.lane.play(0, vec![([0.0; 4], curve)]) }
        self.glide(to, curve)
    }
}

impl Moves for Slide {
    fn wake(&self, clock: f64) -> Option<Duration> { self.lane.wake(clock) }
    fn redraws(&self) -> bool { self.lane.now.get()[0] != self.shown.get() }
}

pub(crate) struct Beat { every: f64, since: RefCell<Option<f64>>, pub(crate) now: Live<[f32; 4]> }

impl Beat { pub(crate) fn new(every: f32) -> Self { Self { every: f64::from(every).max(0.01), since: RefCell::default(), now: Live::new([0.0; 4]) } } }

impl Moves for Beat {
    fn wake(&self, clock: f64) -> Option<Duration> {
        if !clock.is_finite() { return None }
        let spent = clock - *self.since.borrow_mut().get_or_insert(clock);
        let count = (spent / self.every).floor();
        self.now.set([(count % 100_000.0) as f32, 0.0, 0.0, 0.0]);
        Some(Duration::from_secs_f64(((count + 1.0) * self.every - spent).max(0.001)))
    }
}

pub(crate) struct Shake { lane: Lane, pub(crate) now: Live<[f32; 2]> }

impl Shake {
    pub(crate) fn new() -> Self { Self { lane: Lane::new(), now: Live::new([0.0; 2]) } }
    pub(crate) fn turn(&self, id: u64, by: f32, curve: Curve) { self.lane.play(id, [1.0, -0.5, 0.25, 0.0].map(|k| ([k * by, 0.0, 0.0, 0.0], curve)).into()) }
}

impl Moves for Shake {
    fn wake(&self, clock: f64) -> Option<Duration> {
        let next = self.lane.wake(clock);
        let [x, y, ..] = self.lane.now.get();
        self.now.set([x, y]);
        next
    }
}

pub(crate) struct Blink { beat: Beat, pub(crate) lit: Live<f32> }

impl Blink { pub(crate) fn new(every: f32) -> Self { Self { beat: Beat::new(every), lit: Live::new(1.0) } } }

impl Moves for Blink {
    fn wake(&self, clock: f64) -> Option<Duration> {
        let next = self.beat.wake(clock);
        self.lit.set(1.0 - self.beat.now.get()[0] % 2.0);
        next
    }
}

pub(crate) type Words = Rc<dyn Fn(u32) -> String>;

pub(crate) struct Talk { beat: Beat, words: RefCell<Words>, pub(crate) now: LiveText }

impl Talk {
    pub(crate) fn new(every: f32) -> Self { Self { beat: Beat::new(every), words: RefCell::new(Rc::new(|_| String::new())), now: LiveText::new("") } }
    pub(crate) fn say(&self, words: Words) -> String {
        let now = words(self.beat.now.get()[0] as u32);
        self.words.replace(words);
        self.now.set_instant(now.as_str());
        now
    }
}

impl Moves for Talk {
    fn wake(&self, clock: f64) -> Option<Duration> {
        let next = self.beat.wake(clock)?;
        let words = self.words.borrow().clone();
        self.now.set_instant(words(self.beat.now.get()[0] as u32));
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Easing;

    #[test]
    fn a_lane_lands_first_then_plays_each_step_from_where_it_is() {
        let lane = Lane::new();
        let steps = |a: f32, b: f32| vec![([a; 4], Curve::tween(0.1, Easing::Linear)), ([b; 4], Curve::tween(0.2, Easing::Linear))];
        lane.play(1, steps(0.0, 1.0));
        assert_eq!((lane.now.get()[0], lane.wake(0.0)), (1.0, None));
        lane.play(2, steps(0.0, 2.0));
        assert_eq!(lane.wake(5.0), Some(Duration::ZERO));
        lane.wake(5.05);
        assert!((lane.now.get()[0] - 0.5).abs() < 0.01);
        lane.wake(5.2);
        assert!((lane.now.get()[0] - 1.0).abs() < 0.01, "{}", lane.now.get()[0]);
        lane.play(2, steps(9.0, 9.0));
        lane.play(3, steps(0.0, 4.0));
        lane.wake(6.0);
        assert!((lane.now.get()[0] - 1.0).abs() < 0.01);
        assert_eq!(lane.wake(f64::INFINITY), None);
        assert_eq!(lane.now.get()[0], 4.0);
    }

    #[test]
    fn a_shake_goes_out_and_back_and_a_blink_turns_off_and_on() {
        let shake = Shake::new();
        let line = Curve::tween(0.1, Easing::Linear);
        shake.turn(0, 8.0, line);
        assert_eq!((shake.wake(0.0), shake.now.get()), (None, [0.0; 2]));
        shake.turn(1, 8.0, line);
        shake.wake(1.0);
        let at = |t: f64| { shake.wake(1.0 + t); shake.now.get()[0].round() };
        assert_eq!([at(0.0999), at(0.1999), at(0.2999), at(0.5)], [8.0, -4.0, 2.0, 0.0]);
        let blink = Blink::new(0.5);
        let lit = |t: f64| { blink.wake(t); blink.lit.get() };
        assert_eq!([lit(1.0), lit(1.4), lit(1.6), lit(2.1)], [1.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn a_surface_made_again_starts_afresh() {
        let spot = Spot { name: "again", screen: crate::Screen { name: "one".into(), x: 0.0, y: 0.0, width: 1.0, height: 1.0, scale: 1.0 } };
        tip::drawing(&spot, false);
        let first = kept("lane", Lane::new);
        first.play(1, vec![([1.0; 4], Curve::Tween { duration: 0.1, easing: rune::Easing::Linear })]);
        drawn(first.clone());
        end(&spot);
        begin(&spot);
        assert!(Rc::ptr_eq(&first, &kept("lane", Lane::new)));
        drawn(first.clone());
        forget(&spot);
        assert!(!Rc::ptr_eq(&first, &kept("lane", Lane::new)) && DRAWN.with(|d| d.borrow().is_empty()));
    }

    #[test]
    fn words_change_with_the_beat() {
        let talk = Talk::new(0.1);
        assert_eq!(talk.say(Rc::new(|n| n.to_string())), "0");
        talk.wake(1.0);
        talk.wake(1.25);
        assert_eq!(&*talk.now.get(), "2");
    }

    #[test]
    fn a_beat_counts_and_sleeps_between() {
        let beat = Beat::new(0.16);
        assert_eq!(beat.wake(3.0).map(|d| d.as_micros().div_ceil(1000)), Some(160));
        assert_eq!(beat.now.get()[0], 0.0);
        let next = beat.wake(3.2).unwrap();
        assert_eq!(beat.now.get()[0], 1.0);
        assert!(next <= Duration::from_millis(121));
    }
}
