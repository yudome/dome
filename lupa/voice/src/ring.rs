use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

struct Drain {
    generation: u64,
    target: usize,
    done: Box<dyn FnOnce() + Send + 'static>,
}

pub(crate) struct Ring {
    slots: Box<[AtomicU32]>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
    generation: AtomicU64,
    drains: Mutex<Vec<Drain>>,
    drain_count: AtomicUsize,
}

fn reached(head: usize, target: usize) -> bool {
    head.wrapping_sub(target) as isize >= 0
}

impl Ring {
    pub(crate) fn new(capacity_samples: usize) -> Self {
        let cap = capacity_samples.next_power_of_two().max(256);
        let slots = (0..cap)
            .map(|_| AtomicU32::new(0))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            slots,
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
            drains: Mutex::new(Vec::new()),
            drain_count: AtomicUsize::new(0),
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn cut(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let tail = self.tail.load(Ordering::Acquire);
        self.head.store(tail, Ordering::Release);
        let mut drains = self.drains.lock().unwrap();
        drains.clear();
        self.drain_count.store(0, Ordering::Release);
    }

    pub(crate) fn on_drained(
        &self,
        generation: u64,
        done: Box<dyn FnOnce() + Send + 'static>,
    ) {
        let mut drains = self.drains.lock().unwrap();
        if self.generation.load(Ordering::Acquire) != generation {
            return;
        }
        let target = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Acquire);
        if reached(head, target) {
            drop(drains);
            done();
            return;
        }
        drains.push(Drain {
            generation,
            target,
            done,
        });
        self.drain_count.store(drains.len(), Ordering::Release);
        drop(drains);
        self.fire_drains();
    }

    fn fire_drains(&self) {
        if self.drain_count.load(Ordering::Acquire) == 0 {
            return;
        }
        let mut ready: Vec<Box<dyn FnOnce() + Send + 'static>> = Vec::new();
        {
            let mut drains = self.drains.lock().unwrap();
            let generation = self.generation.load(Ordering::Acquire);
            let head = self.head.load(Ordering::Acquire);
            let mut keep = Vec::with_capacity(drains.len());
            for drain in drains.drain(..) {
                if drain.generation != generation {
                    continue;
                }
                if reached(head, drain.target) {
                    ready.push(drain.done);
                } else {
                    keep.push(drain);
                }
            }
            *drains = keep;
            self.drain_count.store(drains.len(), Ordering::Release);
        }
        for done in ready {
            done();
        }
    }

    pub(crate) fn push(&self, samples: &[f32], generation: u64) -> bool {
        let cap = self.slots.len();
        let mut tail = self.tail.load(Ordering::Relaxed);
        for &sample in samples {
            loop {
                if self.generation.load(Ordering::Acquire) != generation {
                    return false;
                }
                let head = self.head.load(Ordering::Acquire);
                if tail.wrapping_sub(head) < cap {
                    break;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            self.slots[tail & self.mask].store(sample.to_bits(), Ordering::Relaxed);
            tail = tail.wrapping_add(1);
            self.tail.store(tail, Ordering::Release);
        }
        true
    }

    pub(crate) fn pull(&self, out: &mut [f32], seen_generation: &mut u64) -> bool {
        let current = self.generation.load(Ordering::Acquire);
        if current != *seen_generation {
            *seen_generation = current;
        }
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let avail = tail.wrapping_sub(head).min(out.len());
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = if i < avail {
                f32::from_bits(self.slots[head.wrapping_add(i) & self.mask].load(Ordering::Relaxed))
            } else {
                0.0
            };
        }
        if avail > 0 {
            self.head.store(head.wrapping_add(avail), Ordering::Release);
            self.fire_drains();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        tail.wrapping_sub(head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn round_trips_samples() {
        let ring = Ring::new(64);
        let stamp = ring.generation();
        let data: Vec<f32> = (0..40).map(|i| i as f32 * 0.01).collect();
        assert!(ring.push(&data, stamp));
        let mut out = [0.0f32; 40];
        let mut seen = stamp;
        assert!(ring.pull(&mut out, &mut seen));
        assert_eq!(out.as_slice(), data.as_slice());
        assert_eq!(ring.queued(), 0);
        let mut silence = [1.0f32; 8];
        assert!(!ring.pull(&mut silence, &mut seen));
        assert!(silence.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn wraps_around_capacity() {
        let ring = Ring::new(256);
        let stamp = ring.generation();
        let mut seen = stamp;
        let mut out = [0.0f32; 128];
        for round in 0..10 {
            let data: Vec<f32> = (0..100).map(|i| (round * 100 + i) as f32).collect();
            assert!(ring.push(&data, stamp));
            assert!(ring.pull(&mut out[..100], &mut seen));
            assert_eq!(out[..100], data[..]);
        }
    }

    #[test]
    fn blocks_when_full_and_resumes() {
        let ring = Arc::new(Ring::new(256));
        let stamp = ring.generation();
        let producer = {
            let ring = ring.clone();
            thread::spawn(move || {
                let data = [0.25f32; 512];
                ring.push(&data, stamp)
            })
        };
        thread::sleep(Duration::from_millis(10));
        assert_eq!(ring.queued(), 256);
        let mut out = [0.0f32; 256];
        let mut seen = stamp;
        assert!(ring.pull(&mut out, &mut seen));
        assert!(producer.join().unwrap());
        assert_eq!(ring.queued(), 256);
    }

    #[test]
    fn cut_drops_queued_frames_and_rejects_stale_writes() {
        let ring = Ring::new(256);
        let stamp = ring.generation();
        assert!(ring.push(&[0.5f32; 100], stamp));
        let mut seen = stamp;
        ring.cut();
        let mut out = [1.0f32; 100];
        assert!(!ring.pull(&mut out, &mut seen));
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(ring.queued(), 0);
        assert!(!ring.push(&[0.5f32; 10], stamp));
        assert_eq!(ring.queued(), 0);
        let fresh = ring.generation();
        assert!(ring.push(&[0.25f32; 10], fresh));
        let mut out = [0.0f32; 10];
        assert!(ring.pull(&mut out, &mut seen));
        assert!(out.iter().all(|&s| s == 0.25));
    }

    #[test]
    fn blocked_producer_wakes_on_cut() {
        let ring = Arc::new(Ring::new(256));
        let stamp = ring.generation();
        let producer = {
            let ring = ring.clone();
            thread::spawn(move || ring.push(&[0.5f32; 1024], stamp))
        };
        thread::sleep(Duration::from_millis(5));
        ring.cut();
        assert!(!producer.join().unwrap());
    }

    #[test]
    fn drain_callback_fires_when_ring_empties() {
        let ring = Ring::new(256);
        let stamp = ring.generation();
        assert!(ring.push(&[0.25f32; 100], stamp));
        let fired = Arc::new(AtomicUsize::new(0));
        let flag = fired.clone();
        ring.on_drained(
            stamp,
            Box::new(move || {
                flag.fetch_add(1, Ordering::AcqRel);
            }),
        );
        assert_eq!(fired.load(Ordering::Acquire), 0);
        let mut out = [0.0f32; 50];
        let mut seen = stamp;
        assert!(ring.pull(&mut out, &mut seen));
        assert_eq!(fired.load(Ordering::Acquire), 0);
        assert!(ring.pull(&mut out, &mut seen));
        assert_eq!(fired.load(Ordering::Acquire), 1);
        let mut extra = [0.0f32; 8];
        assert!(!ring.pull(&mut extra, &mut seen));
        assert_eq!(fired.load(Ordering::Acquire), 1);
    }

    #[test]
    fn drain_callback_waits_for_pull_and_drops_on_cut() {
        let ring = Ring::new(256);
        let stamp = ring.generation();
        assert!(ring.push(&[0.25f32; 100], stamp));
        let fired = Arc::new(AtomicUsize::new(0));
        let flag = fired.clone();
        ring.on_drained(
            stamp,
            Box::new(move || {
                flag.fetch_add(1, Ordering::AcqRel);
            }),
        );
        assert_eq!(fired.load(Ordering::Acquire), 0);
        let mut out = [0.0f32; 100];
        let mut seen = stamp;
        assert!(ring.pull(&mut out, &mut seen));
        assert_eq!(fired.load(Ordering::Acquire), 1);

        assert!(ring.push(&[0.25f32; 100], stamp));
        let flag = fired.clone();
        ring.on_drained(
            stamp,
            Box::new(move || {
                flag.fetch_add(1, Ordering::AcqRel);
            }),
        );
        ring.cut();
        assert_eq!(fired.load(Ordering::Acquire), 1);
        let fresh = ring.generation();
        let flag = fired.clone();
        ring.on_drained(
            fresh,
            Box::new(move || {
                flag.fetch_add(1, Ordering::AcqRel);
            }),
        );
        assert_eq!(fired.load(Ordering::Acquire), 2);
    }
}
