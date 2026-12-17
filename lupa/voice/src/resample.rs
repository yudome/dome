pub(crate) struct Linear {
    primed: bool,
    last: f32,
    t: f64,
    step: f64,
}

impl Linear {
    pub(crate) fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            primed: false,
            last: 0.0,
            t: 0.0,
            step: src_rate as f64 / dst_rate as f64,
        }
    }

    pub(crate) fn feed(&mut self, x: f32, mut emit: impl FnMut(f32)) {
        if !self.primed {
            self.primed = true;
            self.last = x;
            self.t = 0.0;
        }
        while self.t < 1.0 {
            emit(self.last + (x - self.last) * self.t as f32);
            self.t += self.step;
        }
        self.t -= 1.0;
        self.last = x;
    }
}

pub(crate) fn resample(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let mut out = Vec::with_capacity(samples.len() * dst_rate as usize / src_rate as usize + 2);
    let mut r = Linear::new(src_rate, dst_rate);
    for &x in samples {
        r.feed(x, |v| out.push(v));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|&s| (s * s) as f64).sum::<f64>() / v.len() as f64).sqrt() as f32
    }

    #[test]
    fn resample_scales_length_and_keeps_tone() {
        let src = sine(440.0, 24_000, 24_000);
        let out = resample(&src, 24_000, 16_000);
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{}", out.len());
        let r = rms(&out[1000..15_000]);
        assert!((r - 0.707).abs() < 0.05, "rms {r}");
    }

    #[test]
    fn same_rate_is_identity() {
        let src = vec![0.1, -0.2, 0.3];
        assert_eq!(resample(&src, 24_000, 24_000), src);
    }
}
