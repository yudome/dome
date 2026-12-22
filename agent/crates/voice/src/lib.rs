#[cfg(feature = "whisper")] pub mod ears;
pub mod audio;
pub mod take;
pub mod work;

pub const RATE: usize = 16_000;

pub type Spans = Vec<(f32, f32)>;

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Hint { pub lang: String, pub langs: Vec<String>, pub words: String }

pub trait Stt: Send {
    fn spans(&mut self, pcm: &[f32]) -> anyhow::Result<Spans>;
    fn text(&mut self, pcm: &[f32], hint: &Hint) -> anyhow::Result<(String, String)>;
}

pub fn level(s: &[f32]) -> f32 {
    if s.is_empty() { return 0.0 }
    ((s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt() * 4.0).min(1.0)
}
