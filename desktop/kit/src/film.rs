use crate::{Picture, Screen};
use std::{path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}}, time::{Duration, Instant}};

const LATE: f64 = 0.5;
const NEAR: f64 = 1e-4;
const REWINDS: u32 = 3;
const LONGEST: Duration = Duration::from_millis(50);

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
enum Read { Frame(Frame, f64), End, Broken }

#[cfg(target_os = "linux")]
mod reel {
    use super::{Read, cover};
    use gstreamer::{self as gst, prelude::*};
    use gstreamer_app::AppSink;
    use std::path::Path;

    const WAIT: gst::ClockTime = gst::ClockTime::from_seconds(5);
    const PLAIN: &str = "video/x-raw,format=RGBA,pixel-aspect-ratio=1/1";

    pub struct Frame(gst::Sample);

    pub struct Reader { pipe: gst::Element, sink: AppSink, size: gst::Element, whole: (u32, u32), rate: f64 }

    fn shape(sample: &gst::Sample) -> Option<((u32, u32), f64)> {
        let caps = sample.caps()?.structure(0)?;
        let (w, h) = (caps.get::<i32>("width").ok()?, caps.get::<i32>("height").ok()?);
        let rate = caps.get::<gst::Fraction>("framerate").ok().filter(|f| f.numer() > 0 && f.denom() > 0).map_or(30.0, |f| f64::from(f.numer()) / f64::from(f.denom()));
        Some(((w.try_into().ok()?, h.try_into().ok()?), rate))
    }

    pub fn when(sample: &gst::Sample) -> Option<f64> {
        let at = sample.buffer()?.pts()?;
        let from = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
        from.to_stream_time(at).map(|at| at.nseconds() as f64 / 1e9)
    }

    impl Reader {
        pub fn open(path: &Path) -> Option<Self> {
            gst::init().ok()?;
            let pipe = gst::parse::launch(&format!("filesrc name=from ! decodebin ! videoconvert ! videoscale ! capsfilter name=size caps={PLAIN} ! appsink name=out sync=false max-buffers=1")).ok()?;
            let bin = pipe.downcast_ref::<gst::Bin>()?;
            bin.by_name("from")?.set_property("location", path.to_str()?);
            let size = bin.by_name("size")?;
            let sink = bin.by_name("out")?.downcast::<AppSink>().ok()?;
            let mut reader = Self { pipe, sink, size, whole: (0, 0), rate: 30.0 };
            reader.pipe.set_state(gst::State::Playing).ok()?;
            (reader.whole, reader.rate) = shape(&reader.sink.try_pull_preroll(WAIT)?)?;
            Some(reader)
        }
        pub fn long(&self) -> f64 { self.pipe.query_duration::<gst::ClockTime>().map_or(0.0, |d| d.nseconds() as f64 / 1e9) }
        pub fn fps(&self) -> f64 { self.rate }
        pub fn rewind(&self) { let _ = self.pipe.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::ClockTime::ZERO); }
        pub fn fit(&self, room: (u32, u32)) {
            if room.0 == 0 || room.1 == 0 { return }
            let (w, h) = cover(self.whole, room);
            let caps = gst::Caps::builder("video/x-raw").field("format", "RGBA").field("pixel-aspect-ratio", gst::Fraction::new(1, 1)).field("width", w as i32).field("height", h as i32).build();
            if self.size.property::<gst::Caps>("caps") != caps { self.size.set_property("caps", &caps) }
        }
        pub fn next(&self) -> Read {
            match self.sink.try_pull_sample(WAIT) {
                Some(sample) => match when(&sample) { Some(at) => Read::Frame(Frame(sample), at), None => Read::Broken },
                None if self.sink.is_eos() => Read::End,
                None => Read::Broken,
            }
        }
        pub fn paint(&self, frame: &Frame) -> Option<(u32, u32, Vec<u8>)> {
            let ((w, h), _) = shape(&frame.0)?;
            let dots = frame.0.buffer()?.map_readable().ok()?;
            Some((w, h, dots.get(..w as usize * h as usize * 4)?.to_vec()))
        }
    }

    impl Drop for Reader { fn drop(&mut self) { let _ = self.pipe.set_state(gst::State::Null); } }
}

#[cfg(not(target_os = "linux"))]
mod reel {
    use super::Read;
    use std::path::Path;

    pub struct Frame;
    pub struct Reader;

    impl Reader {
        pub fn open(_: &Path) -> Option<Self> { None }
        pub fn long(&self) -> f64 { 0.0 }
        pub fn fps(&self) -> f64 { 30.0 }
        pub fn rewind(&self) {}
        pub fn fit(&self, _: (u32, u32)) {}
        pub fn next(&self) -> Read { Read::Broken }
        pub fn paint(&self, _: &Frame) -> Option<(u32, u32, Vec<u8>)> { None }
    }
}

use reel::{Frame, Reader};

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

pub struct Still { pub source: PathBuf, pub again: bool, pub at: f64, pub settle_ms: f64, pub curve: f64, pub rest: PathBuf }

impl Film {
    pub fn play(first: Picture, what: Still) -> Self {
        let shared = Arc::new(Shared { picture: first, stop: AtomicBool::new(false), wide: AtomicU32::new(0), high: AtomicU32::new(0) });
        let to = shared.clone();
        std::thread::spawn(move || if !run(&to, &what) && let Err(why) = rest(&to, &what.rest) { eprintln!("film: {why}") });
        Self(shared)
    }
    pub fn picture(&self) -> &Picture { &self.0.picture }
    pub fn fit(&self, s: &Screen) {
        self.0.wide.fetch_max((s.width * s.scale) as u32, Relaxed);
        self.0.high.fetch_max((s.height * s.scale) as u32, Relaxed);
    }
}

impl Drop for Film { fn drop(&mut self) { self.0.stop.store(true, Relaxed) } }

fn rest(to: &Shared, path: &Path) -> Result<(), String> { to.picture.become_file(path, 3840) }

fn run(to: &Shared, what: &Still) -> bool {
    let Some(film) = Reader::open(&what.source) else { return false };
    let (long, fps) = (film.long(), film.fps());
    let course = Course::new(what.at, long, what.settle_ms.clamp(100.0, 10_000.0) / 1000.0, what.curve.clamp(1.0, 8.0));
    let (end, due) = if what.again { (f64::INFINITY, None) } else { (course.end, Some(course)) };
    let (mut began, mut rounds, mut rewinds) = (None::<Instant>, 0.0, 0);
    while !to.stop.load(Relaxed) {
        film.fit((to.wide.load(Relaxed), to.high.load(Relaxed)));
        let (frame, at) = match film.next() {
            Read::Frame(frame, at) => (frame, at + rounds * long),
            Read::End if long > 0.0 && rewinds < REWINDS => { film.rewind(); rounds += 1.0; rewinds += 1; continue }
            _ => break,
        };
        rewinds = 0;
        if at > end + NEAR { break }
        let due = due.map_or(at, |c| c.due(at));
        if let Some(from) = began && from.elapsed().as_secs_f64() > due + 1.0 / fps && at < end - LATE { continue }
        let Some((w, h, rgba)) = film.paint(&frame) else { break };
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_frame_is_timed_from_where_the_clip_starts() {
        use gstreamer as gst;
        gst::init().unwrap();
        let mut from = gst::FormattedSegment::<gst::ClockTime>::new();
        from.set_start(gst::ClockTime::from_mseconds(1000));
        from.set_time(gst::ClockTime::ZERO);
        let mut frame = gst::Buffer::new();
        frame.get_mut().unwrap().set_pts(gst::ClockTime::from_mseconds(1500));
        assert_eq!(reel::when(&gst::Sample::builder().buffer(&frame).segment(&from).build()), Some(0.5));
    }

    #[cfg(target_os = "linux")]
    fn clip(name: &str) -> PathBuf {
        use gstreamer::{self as gst, prelude::*};
        gst::init().unwrap();
        let clip = std::env::temp_dir().join(format!("kit-film-{name}-{}.avi", std::process::id()));
        let make = gst::parse::launch(&format!("videotestsrc num-buffers=60 ! video/x-raw,width=320,height=180,framerate=30/1 ! jpegenc ! avimux ! filesink location={}", clip.display())).unwrap();
        make.set_state(gst::State::Playing).unwrap();
        make.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(20), &[gst::MessageType::Eos]).unwrap();
        make.set_state(gst::State::Null).unwrap();
        clip
    }

    #[cfg(target_os = "linux")]
    fn shared() -> Shared { Shared { picture: Picture::from_rgba(1, 1, vec![0; 4]).unwrap(), stop: AtomicBool::new(false), wide: AtomicU32::new(160), high: AtomicU32::new(90) } }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_clip_takes_the_slowed_time_to_reach_its_still() {
        let clip = clip("still");
        let what = Still { source: clip.clone(), again: false, at: 1.0, settle_ms: 1500.0, curve: 3.0, rest: PathBuf::new() };
        let to = shared();
        let from = Instant::now();
        assert!(run(&to, &what));
        let took = from.elapsed().as_secs_f64();
        std::fs::remove_file(clip).unwrap();
        assert!((1.9..2.4).contains(&took), "{took}");
        assert_eq!(to.picture.size(), (160, 90));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_looping_clip_plays_until_it_is_dropped() {
        let clip = clip("loop");
        let what = Still { source: clip.clone(), again: true, at: 0.0, settle_ms: 1500.0, curve: 3.0, rest: PathBuf::new() };
        let to = Arc::new(shared());
        let theirs = to.clone();
        let playing = std::thread::spawn(move || run(&theirs, &what));
        std::thread::sleep(Duration::from_secs(8));
        assert!(!playing.is_finished(), "it stopped playing by itself");
        let from = Instant::now();
        to.stop.store(true, Relaxed);
        assert!(playing.join().unwrap());
        assert!(from.elapsed() < Duration::from_secs(1));
        std::fs::remove_file(clip).unwrap();
    }
}
