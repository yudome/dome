use crate::data::Backdrop;
use kit::{Picture, Screen};
use std::{ffi::{CString, c_char, c_int, c_void}, path::Path, ptr::NonNull, sync::{Arc, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}}, time::{Duration, Instant}};

const LATE: f64 = 0.5;
const NEAR: f64 = 1e-4;
const REWINDS: u32 = 3;
const LONGEST: Duration = Duration::from_millis(50);

#[allow(unsafe_code)]
unsafe extern "C" {
    fn vd_open(path: *const c_char, hardware: c_int) -> *mut c_void;
    fn vd_close(film: *mut c_void);
    fn vd_seek(film: *mut c_void, seconds: f64) -> c_int;
    fn vd_duration(film: *mut c_void) -> f64;
    fn vd_fps(film: *mut c_void) -> f64;
    fn film_frame(film: *mut c_void, at: *mut f64, end: *mut c_int) -> *mut c_void;
    fn film_size(frame: *const c_void, wide: *mut c_int, high: *mut c_int);
    fn film_paint(frame: *mut c_void, rgba: *mut u8, wide: c_int, high: c_int) -> c_int;
}

struct Reader(NonNull<c_void>);

enum Read { Frame(NonNull<c_void>, f64), End, Broken }

#[allow(unsafe_code)]
impl Reader {
    fn open(path: &str) -> Option<Self> {
        let path = CString::new(path).ok()?;
        NonNull::new(unsafe { vd_open(path.as_ptr(), 1) }).map(Self)
    }
    fn long(&self) -> f64 { unsafe { vd_duration(self.0.as_ptr()) } }
    fn fps(&self) -> f64 { let fps = unsafe { vd_fps(self.0.as_ptr()) }; if fps > 0.0 { fps } else { 30.0 } }
    fn rewind(&self) { unsafe { vd_seek(self.0.as_ptr(), 0.0) }; }
    fn next(&self) -> Read {
        let (mut at, mut end) = (0.0, 0);
        match NonNull::new(unsafe { film_frame(self.0.as_ptr(), &mut at, &mut end) }) { Some(frame) => Read::Frame(frame, at), None if end == 1 => Read::End, None => Read::Broken }
    }
    fn paint(&self, frame: NonNull<c_void>, room: (u32, u32)) -> Option<(u32, u32, Vec<u8>)> {
        let (mut w, mut h) = (0, 0);
        unsafe { film_size(frame.as_ptr(), &mut w, &mut h) };
        let (wide, high) = cover((w.try_into().ok()?, h.try_into().ok()?), room);
        let mut rgba = vec![255; wide as usize * high as usize * 4];
        (unsafe { film_paint(frame.as_ptr(), rgba.as_mut_ptr(), wide as c_int, high as c_int) } == 0).then_some(())?;
        for dot in rgba.as_chunks_mut::<4>().0 { dot[3] = 255 }
        Some((wide, high, rgba))
    }
}

#[allow(unsafe_code)]
impl Drop for Reader { fn drop(&mut self) { unsafe { vd_close(self.0.as_ptr()) } } }

fn cover((w, h): (u32, u32), (wide, high): (u32, u32)) -> (u32, u32) {
    if wide == 0 || high == 0 { return (w.max(2), h.max(2)) }
    let scale = (f64::from(wide) / f64::from(w)).max(f64::from(high) / f64::from(h)).min(1.0);
    let part = |v: u32| ((f64::from(v) * scale) as u32).max(2);
    (part(w), part(h))
}

#[derive(Clone, Copy)]
struct Course { end: f64, settle: f64, curve: f64 }

impl Course {
    fn new(still: f64, long: f64, settle: f64, curve: f64) -> Self {
        let travel = settle / curve;
        let rounds = if long > 0.0 { ((travel - still) / long - 1e-9).ceil().max(0.0) } else { 0.0 };
        Self { end: if long > 0.0 { still + rounds * long } else { still.max(travel) }, settle, curve }
    }
    fn due(self, t: f64) -> f64 {
        let travel = self.settle / self.curve;
        let slow = self.end - travel;
        if t <= slow { return t }
        slow + self.settle * (1.0 - (1.0 - ((t - slow) / travel).min(1.0)).powf(1.0 / self.curve))
    }
}

struct Shared { picture: Picture, stop: AtomicBool, wide: AtomicU32, high: AtomicU32 }

pub struct Film(Arc<Shared>);

impl Film {
    pub fn play(first: Picture, what: &Backdrop) -> Self {
        let shared = Arc::new(Shared { picture: first, stop: AtomicBool::new(false), wide: AtomicU32::new(0), high: AtomicU32::new(0) });
        let (to, what) = (shared.clone(), what.clone());
        std::thread::spawn(move || if !run(&to, &what) && let Err(why) = rest(&to, &what.rest) { eprintln!("lock: {why}") });
        Self(shared)
    }
    pub fn picture(&self) -> &Picture { &self.0.picture }
    pub fn fit(&self, s: &Screen) {
        self.0.wide.fetch_max((s.width * s.scale) as u32, Relaxed);
        self.0.high.fetch_max((s.height * s.scale) as u32, Relaxed);
    }
}

impl Drop for Film { fn drop(&mut self) { self.0.stop.store(true, Relaxed) } }

fn rest(to: &Shared, path: &str) -> Result<(), String> { to.picture.become_file(Path::new(path), 3840) }

fn run(to: &Shared, what: &Backdrop) -> bool {
    let Some(film) = Reader::open(&what.source) else { return false };
    let (long, fps) = (film.long(), film.fps());
    let course = Course::new(what.still, long, what.settle_ms.clamp(100.0, 10_000.0) / 1000.0, what.curve.clamp(1.0, 8.0));
    let (end, due) = if what.again { (f64::INFINITY, None) } else { (course.end, Some(course)) };
    let (mut began, mut rounds, mut rewinds) = (None::<Instant>, 0.0, 0);
    while !to.stop.load(Relaxed) {
        let (frame, at) = match film.next() {
            Read::Frame(frame, at) => (frame, at + rounds * long),
            Read::End if long > 0.0 && rewinds < REWINDS => { film.rewind(); rounds += 1.0; rewinds += 1; continue }
            _ => break,
        };
        rewinds = 0;
        if at > end + NEAR { break }
        let due = due.map_or(at, |c| c.due(at));
        if let Some(from) = began && from.elapsed().as_secs_f64() > due + 1.0 / fps && at < end - LATE { continue }
        let Some((w, h, rgba)) = film.paint(frame, (to.wide.load(Relaxed), to.high.load(Relaxed))) else { break };
        let from = *began.get_or_insert_with(Instant::now);
        while !to.stop.load(Relaxed) && let Some(left) = Duration::from_secs_f64(due.max(0.0)).checked_sub(from.elapsed()) && !left.is_zero() { std::thread::sleep(left.min(LONGEST)) }
        to.picture.show(w, h, rgba);
    }
    began.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_slows_down_and_stops_on_its_still() {
        let c = Course::new(2.0, 6.0, 1.5, 3.0);
        assert_eq!((c.end, c.due(1.0), c.due(2.0)), (2.0, 1.0, 3.0));
        assert!(c.due(1.9) > 1.9 && c.due(1.9) < 3.0);
        assert_eq!(Course::new(0.2, 6.0, 1.5, 3.0).end, 6.2, "too near the start, so one round more");
    }

    #[test]
    fn frames_are_never_larger_than_they_need() {
        assert_eq!(cover((3840, 2160), (2560, 1440)), (2560, 1440));
        assert_eq!(cover((1280, 720), (2560, 1440)), (1280, 720));
        assert_eq!(cover((3840, 2160), (0, 0)), (3840, 2160));
    }
}
