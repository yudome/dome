use crate::link::Line;
use base64::{Engine, engine::general_purpose::STANDARD};
use rune::{AudioInputConfig, AudioInputError, AudioInputStream};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::{AtomicU32, Ordering::Relaxed}};

const RATE: u32 = 16_000;
const PART: usize = RATE as usize / 10 * 2;

pub struct Mic(AudioInputStream, Arc<AtomicU32>);
impl Drop for Mic { fn drop(&mut self) { self.0.stop() } }
impl Mic { pub fn level(&self) -> f32 { f32::from_bits(self.1.load(Relaxed)) } }

pub fn level(s: &[f32]) -> f32 { if s.is_empty() { 0.0 } else { ((s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt() * 4.0).min(1.0) } }

pub fn pack(held: &mut Vec<u8>, s: &[f32]) -> Option<Value> {
    held.extend(s.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    (held.len() >= PART).then(|| json!({"mic": {"pcm": STANDARD.encode(std::mem::take(held))}}))
}

pub fn open(line: Line) -> Result<Mic, String> {
    let held = Mutex::new(vec![]);
    let loud = Arc::new(AtomicU32::new(0));
    let heard = loud.clone();
    let config = AudioInputConfig::new(RATE, 1).on_samples(move |s| { heard.store(level(s).to_bits(), Relaxed); if let Ok(mut h) = held.lock() && let Some(v) = pack(&mut h, s) { let _ = line.send(Some(v)); } });
    AudioInputStream::open(config).map(|s| Mic(s, loud)).map_err(|e| match e {
        AudioInputError::PermissionDenied(_) => "Lupa may not use the microphone. Allow it in the settings of this computer.".into(),
        AudioInputError::DeviceNotFound(_) => "This computer has no microphone.".into(),
        e => e.to_string(),
    })
}
