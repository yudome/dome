use crate::{chat::Mood, look::Scheme};
use rune::{El, ElementShader, Live, ShaderPending, ShaderSpec, el};

const ROUND: f64 = 62.83185307179586;
const REACH: f32 = 417.0;

pub struct Face { now: Live<[f32; 4]>, eyes: Live<[f32; 4]>, wa: Live<[f32; 4]>, wb: Live<[f32; 4]>, weights: [f32; 8], at: [f32; 2], pub aim: [f32; 2], last: f64, clock: f64, beat: f64 }

impl Default for Face {
    fn default() -> Self {
        let weights = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        Face { now: Live::new([0.0, 0.0, 1.0, 1.0]), eyes: Live::new([0.0; 4]), wa: Live::new([1.0, 0.0, 0.0, 0.0]), wb: Live::new([0.0; 4]), weights, at: [0.0; 2], aim: [0.0; 2], last: 0.0, clock: 0.0, beat: 0.33 }
    }
}

fn lids(beat: f64) -> f64 { if beat >= 0.33 { 1.0 } else if beat < 0.07 { 1.0 - beat / 0.07 } else { 1.0 - (1.0 - (beat - 0.07) / 0.26).powi(3) } }

impl Face {
    pub fn point(&mut self, x: f32, y: f32) { self.aim = [(x / REACH).clamp(-1.0, 1.0), (-y / REACH).clamp(-1.0, 1.0)] }

    pub fn tick(&mut self, time: f64, mood: Mood, calm: bool) {
        let dt = (time - self.last).clamp(0.0, 0.05);
        self.last = time;
        let ease = |v: f32, to: f32, rate: f64| v + (to - v) * (1.0 - (-dt * rate).exp()) as f32;
        for (i, w) in self.weights.iter_mut().enumerate() { *w = ease(*w, if i == mood as usize { 1.0 } else { 0.0 }, 10.0) }
        for i in 0..2 { self.at[i] = ease(self.at[i], self.aim[i], 12.5) }
        if !calm { self.clock = (self.clock + dt) % ROUND }
        self.beat = (self.beat + dt) % 2.6;
        let open = if calm || matches!(mood, Mood::Error | Mood::Working | Mood::Done | Mood::Controlling) { 1.0 } else { lids(self.beat) };
        self.show(open as f32);
    }

    fn show(&self, open: f32) {
        let [a, b, c, d, e, f, g, h] = self.weights;
        self.now.set([self.clock as f32, 0.0, open, 1.0]);
        self.eyes.set([0.0, self.at[0], self.at[1], 0.0]);
        self.wa.set([a, b, c, d]);
        self.wb.set([e, f, g, h]);
    }

    pub fn settle(&mut self, mood: Mood) {
        self.weights = std::array::from_fn(|i| if i == mood as usize { 1.0 } else { 0.0 });
        self.show(1.0);
    }

    pub fn draw(&self, size: f32, s: &Scheme) -> El {
        paint(size, ElementShader::new(spec()).live_vec4(&self.now).live_vec4(&self.eyes).live_vec4(&self.wa).live_vec4(&self.wb), s)
    }
}

pub fn spec() -> ShaderSpec { ShaderSpec::new(include_str!("face.wgsl")) }

fn paint(size: f32, shader: ElementShader, s: &Scheme) -> El {
    let shader = [s.top, s.low, s.spot, s.dark].into_iter().fold(shader, |sh, c| sh.uniform_vec4([(c >> 16 & 255) as f32 / 255.0, (c >> 8 & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0]));
    el().size(size, size).fill(rune::Color::WHITE).shader(shader.pending(ShaderPending::Hidden))
}

pub fn still(size: f32, small: f32, s: &Scheme) -> El {
    paint(size, ElementShader::new(spec()).uniform_vec4([0.6, 0.0, 1.0, 0.53]).uniform_vec4([small, 0.0, 0.0, 0.0]).uniform_vec4([1.0, 0.0, 0.0, 0.0]).uniform_vec4([0.0; 4]), s)
}
