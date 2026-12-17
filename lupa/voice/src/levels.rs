use std::sync::atomic::{AtomicU32, Ordering};

const CENTERS: [f32; 5] = [125.0, 350.0, 1000.0, 2800.0, 7000.0];
const Q: f32 = 1.2;

pub(crate) struct Levels {
    seq: AtomicU32,
    bands: [AtomicU32; 5],
}

impl Levels {
    pub(crate) fn new() -> Self {
        Self {
            seq: AtomicU32::new(0),
            bands: [const { AtomicU32::new(0) }; 5],
        }
    }

    pub(crate) fn zero(&self) {
        self.publish([0.0; 5]);
    }

    pub(crate) fn publish(&self, v: [f32; 5]) {
        self.seq.fetch_add(1, Ordering::AcqRel);
        for (slot, val) in self.bands.iter().zip(v) {
            slot.store(val.to_bits(), Ordering::Relaxed);
        }
        self.seq.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn load(&self) -> [f32; 5] {
        loop {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 & 1 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let v = std::array::from_fn(|i| {
                f32::from_bits(self.bands[i].load(Ordering::Relaxed))
            });
            let s2 = self.seq.load(Ordering::Acquire);
            if s1 == s2 {
                return v;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn bandpass(f0: f32, fs: f32) -> Self {
        let w0 = 2.0 * std::f32::consts::PI * f0 / fs;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * Q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b2: -alpha / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = -self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

pub(crate) struct Bands {
    filters: [Biquad; 5],
}

impl Bands {
    pub(crate) fn new(fs: u32) -> Self {
        let fs = fs as f32;
        Self {
            filters: std::array::from_fn(|i| Biquad::bandpass(CENTERS[i], fs)),
        }
    }

    pub(crate) fn process(&mut self, pcm: &[f32]) -> [f32; 5] {
        if pcm.is_empty() {
            return [0.0; 5];
        }
        let mut acc = [0.0f64; 5];
        for &x in pcm {
            for (i, f) in self.filters.iter_mut().enumerate() {
                let y = f.run(x);
                acc[i] += (y * y) as f64;
            }
        }
        let n = pcm.len() as f64;
        std::array::from_fn(|i| ((acc[i] / n).sqrt() as f32).min(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, amp: f32, fs: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / fs as f32;
                amp * (2.0 * std::f32::consts::PI * freq * t).sin()
            })
            .collect()
    }

    #[test]
    fn tone_lands_in_its_band() {
        let fs = 24000;
        for (expected, freq) in [(0, 125.0), (2, 1000.0), (4, 7000.0)] {
            let mut bands = Bands::new(fs);
            let pcm = sine(freq, 0.5, fs, 4800);
            let v = bands.process(&pcm);
            let peak = v
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0;
            assert_eq!(peak, expected, "freq {freq}: {v:?}");
            assert!(v[expected] > 0.2, "freq {freq}: {v:?}");
        }
    }

    #[test]
    fn snapshot_is_zeroed_and_monotonic() {
        let levels = Levels::new();
        assert_eq!(levels.load(), [0.0; 5]);
        let mut bands = Bands::new(24000);
        let v = bands.process(&sine(1000.0, 0.5, 24000, 2400));
        levels.publish(v);
        let snap = levels.load();
        assert_eq!(snap, v);
        levels.zero();
        assert_eq!(levels.load(), [0.0; 5]);
    }
}
