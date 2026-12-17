use std::hint::spin_loop;
use std::os::fd::IntoRawFd;
use std::thread;

use lupa_core::clock::now_ns;
use lupa_core::ring::{Consumer, Producer, Ring};
use rustix::io::dup;

use crate::recorder::Recorder;
use crate::runner::Bench;

pub struct CoreRing;

const SAMPLES: usize = 20_000;
const CAPACITY: usize = 4_096;

impl Bench for CoreRing {
    fn id(&self) -> &'static str {
        "core.ring_latency"
    }

    fn run(&self, recorder: &mut Recorder) {
        let Ok((mut producer, mut consumer)) = pair() else {
            return;
        };
        let handle = thread::spawn(move || {
            let mut local = Recorder::new();
            while local.len() < SAMPLES {
                match consumer.pop() {
                    Some(pushed) => local.record(now_ns().saturating_sub(pushed) as f64 / 1e6),
                    None => spin_loop(),
                }
            }
            local
        });
        for _ in 0..SAMPLES {
            while !producer.push(now_ns()) {
                spin_loop();
            }
        }
        if let Ok(local) = handle.join() {
            for &sample in local.samples() {
                recorder.record(sample);
            }
        }
    }
}

fn pair() -> std::io::Result<(Producer<u64>, Consumer<u64>)> {
    let ring = Ring::<u64>::create(CAPACITY)?;
    let shm = dup(ring.shm_fd())?.into_raw_fd();
    let event = dup(ring.event_fd())?.into_raw_fd();
    let other = unsafe { Ring::<u64>::from_raw_fds(shm, event)? };
    Ok((ring.into_producer(), other.into_consumer()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_one_sample_per_push() {
        let mut recorder = Recorder::new();
        CoreRing.run(&mut recorder);
        assert_eq!(recorder.len(), SAMPLES);
        assert_eq!(recorder.dropped(), 0);
    }
}
