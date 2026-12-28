use crate::{Node, part::{Slot, el, part}};
use rune::{Player, PlayerState, SurfaceFit};
use std::{path::Path, sync::{Arc, Weak, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};

const LOOK: Duration = Duration::from_millis(15);
const FRAME: f64 = 1.0 / 30.0;
const INTO_THE_FRAME: f64 = 0.001;

#[derive(Clone, Copy)]
pub struct Still { pub at: f64, pub settle_ms: f64, pub curve: f64 }

#[derive(Clone, Copy)]
struct Course { end: f64, slow: f64, settle: f64, curve: f64 }

impl Course {
    fn new(still: Still, long: f64) -> Self {
        let (settle, curve) = (still.settle_ms.clamp(100.0, 10_000.0) / 1000.0, still.curve.clamp(1.0, 8.0));
        let travel = settle / curve;
        let rounds = if long > 0.0 { ((travel - still.at) / long - 1e-9).ceil().max(0.0) } else { 0.0 };
        let end = if long > 0.0 { still.at + rounds * long } else { still.at.max(travel) };
        Self { end, slow: end - travel, settle, curve }
    }
    fn rate(self, since: f64) -> f64 { (1.0 - (since / self.settle).clamp(0.0, 1.0)).powf(self.curve - 1.0) }
}

#[derive(Clone)]
pub struct Clip(Arc<Player>, Arc<AtomicBool>);

impl Clip {
    pub fn play(path: &Path, still: Option<Still>, volume: f32, failed: impl FnOnce() + Send + 'static) -> Self {
        let player = Arc::new(Player::file(path));
        player.set_looping(true);
        player.set_muted(volume <= 0.0);
        player.set_volume(volume);
        player.play();
        let (watched, landed) = (Arc::downgrade(&player), Arc::new(AtomicBool::new(false)));
        let lands = landed.clone();
        std::thread::spawn(move || watch(&watched, &lands, still, volume, failed));
        Self(player, landed)
    }
    pub fn hold(&self, on: bool) {
        if on { self.0.pause() } else if !self.1.load(Relaxed) { self.0.play() }
    }
}

fn faded(volume: f32, through: f64) -> f32 { volume * (1.0 - through.clamp(0.0, 1.0)).powi(2) as f32 }

fn slowed(since: Option<f64>, passed: f64, shown: f64, slow: f64) -> Option<f64> {
    since.map(|s| s + passed).or((shown >= slow).then_some(0.0))
}

fn watch(player: &Weak<Player>, landed: &AtomicBool, still: Option<Still>, volume: f32, failed: impl FnOnce()) {
    let (mut slowing, mut tick, mut rounds, mut last) = (None, Instant::now(), 0.0, 0.0);
    while let Some(p) = player.upgrade() {
        let passed = std::mem::replace(&mut tick, Instant::now()).elapsed().as_secs_f64();
        match (p.state(), still) {
            (PlayerState::Failed(_), _) => return failed(),
            (PlayerState::Playing, None) => return,
            (PlayerState::Playing, Some(still)) => {
                let long = p.duration().unwrap_or(0.0);
                let course = Course::new(still, long);
                let now = p.time();
                if now + long / 2.0 < last { rounds += 1.0 }
                last = now;
                let shown = now + rounds * long;
                slowing = slowed(slowing, passed, shown, course.slow);
                let since = slowing.unwrap_or(0.0);
                if since >= course.settle || shown >= course.end + p.frame_duration().unwrap_or(FRAME) / 2.0 {
                    landed.store(true, Relaxed);
                    p.pause();
                    return p.seek(still.at + INTO_THE_FRAME);
                }
                p.set_rate(course.rate(since) as f32);
                if slowing.is_some() { p.set_volume(faded(volume, since / course.settle)) }
            }
            _ => {}
        }
        drop(p);
        std::thread::sleep(LOOK);
    }
}

pub struct Video { slot: Slot, player: Arc<Player> }
part!(Video);

impl Video {
    #[track_caller]
    pub fn new(clip: &Clip) -> Self { Self { slot: Slot::new("Video"), player: clip.0.clone() } }
}

impl<S> From<Video> for Node<S> {
    fn from(v: Video) -> Self { Node::new(v.slot.put(el().video(&*v.player, SurfaceFit::Fill).role("img"))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_spent_paused_is_not_part_of_the_slow_down() {
        assert_eq!(slowed(None, 0.5, 1.0, 2.0), None);
        assert_eq!(slowed(None, 0.5, 2.0, 2.0), Some(0.0));
        assert_eq!(slowed(Some(0.3), 0.25, 2.1, 2.0), Some(0.55));
    }

    #[test]
    fn a_video_slows_down_onto_its_still() {
        let still = Still { at: 2.0, settle_ms: 1500.0, curve: 3.0 };
        let c = Course::new(still, 6.0);
        assert_eq!((c.end, c.slow, c.rate(0.0), c.rate(1.5)), (2.0, 1.5, 1.0, 0.0));
        let played: f64 = (0..1500).map(|ms| c.rate((f64::from(ms) + 0.5) / 1000.0) / 1000.0).sum();
        assert!((c.slow + played - c.end).abs() < 1e-3, "{played}");
        assert_eq!(Course::new(Still { at: 0.2, ..still }, 6.0).end, 6.2, "too near the start, so one round more");
        assert_eq!((faded(0.8, 0.0), faded(0.8, 0.5), faded(0.8, 2.0)), (0.8, 0.2, 0.0));
    }
}
