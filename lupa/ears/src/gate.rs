pub const FRAME_SAMPLES: usize = 512;
pub const MARGIN: f32 = 0.012;
pub const RISE: f32 = 0.002;
pub const FALL: f32 = 0.25;
pub const HANGOVER_FRAMES: u32 = 5;

pub struct EnergyGate {
    floor: f32,
    frame: [f32; FRAME_SAMPLES],
    frame_len: usize,
    hangover: u32,
    open: bool,
}

impl Default for EnergyGate {
    fn default() -> Self {
        Self::new()
    }
}

impl EnergyGate {
    pub fn new() -> Self {
        Self {
            floor: 0.0,
            frame: [0.0; FRAME_SAMPLES],
            frame_len: 0,
            hangover: 0,
            open: false,
        }
    }

    pub fn floor(&self) -> f32 {
        self.floor
    }

    pub fn accept(&mut self, samples: &[f32]) -> bool {
        let mut completed = false;
        let mut open_any = false;
        for &sample in samples {
            self.frame[self.frame_len] = sample;
            self.frame_len += 1;
            if self.frame_len == FRAME_SAMPLES {
                self.frame_len = 0;
                completed = true;
                let sum: f32 = self.frame.iter().map(|value| value * value).sum();
                let rms = (sum / FRAME_SAMPLES as f32).sqrt();
                if rms > self.floor + MARGIN {
                    self.hangover = HANGOVER_FRAMES;
                    self.open = true;
                } else if self.hangover > 0 {
                    self.hangover -= 1;
                    self.open = true;
                } else {
                    self.open = false;
                }
                if rms < self.floor {
                    self.floor += FALL * (rms - self.floor);
                } else {
                    self.floor += RISE * (rms - self.floor);
                }
                if self.open {
                    open_any = true;
                }
            }
        }
        if completed { open_any } else { self.open }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amplitude: f32, freq: f32) -> [f32; FRAME_SAMPLES] {
        std::array::from_fn(|index| {
            let t = index as f32 / 16_000.0;
            amplitude * (2.0 * std::f32::consts::PI * freq * t).sin()
        })
    }

    #[test]
    fn opens_on_speech_onset_and_hangs_over() {
        let mut gate = EnergyGate::new();
        let quiet = [0.0f32; FRAME_SAMPLES];
        let speech = tone(0.15, 300.0);
        assert!(!gate.accept(&quiet));
        assert!(gate.accept(&speech));
        for _ in 0..HANGOVER_FRAMES {
            assert!(gate.accept(&quiet));
        }
        assert!(!gate.accept(&quiet));
    }

    #[test]
    fn skips_silence_and_adapts_to_steady_noise() {
        let mut gate = EnergyGate::new();
        let quiet = [0.0f32; FRAME_SAMPLES];
        for _ in 0..8 {
            assert!(!gate.accept(&quiet));
        }
        let fan = tone(0.03, 180.0);
        assert!(gate.accept(&fan));
        for _ in 0..1_200 {
            gate.accept(&fan);
        }
        assert!(!gate.accept(&fan), "floor={}", gate.floor());
        assert!(gate.accept(&tone(0.2, 440.0)));
    }

    #[test]
    fn opens_inside_a_partial_frame_chunk() {
        let mut gate = EnergyGate::new();
        let quiet = [0.0f32; 640];
        assert!(!gate.accept(&quiet));
        let mut chunk = [0.0f32; 640];
        for sample in &mut chunk[300..] {
            *sample = 0.2;
        }
        assert!(gate.accept(&chunk));
    }
}
