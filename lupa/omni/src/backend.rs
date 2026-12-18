#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Audio(Vec<f32>),
    Image { rgba: Vec<u8>, w: u32, h: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PosRange {
    pub start: i32,
    pub end: i32,
}

pub trait Backend: Send + 'static {
    fn audio_rate(&self) -> u32;
    fn n_ctx(&self) -> u32;
    fn last_image_tokens(&self) -> u32;
    fn can_shift(&self) -> bool;
    fn is_recurrent(&self) -> bool;
    fn eval_parts(
        &mut self,
        parts: &[Part],
        add_special: bool,
        logits_last: bool,
    ) -> Result<PosRange, String>;
    fn sample(&mut self) -> Result<u32, String>;
    fn set_grammar(&mut self, grammar: Option<&str>) -> Result<(), String>;
    fn set_lora_scale(&mut self, _scale: f32) -> Result<(), String> {
        Ok(())
    }
    fn token_piece(&self, tok: u32) -> Vec<u8>;
    fn is_eog(&self, tok: u32) -> bool;
    fn decode_token(&mut self, tok: u32) -> Result<(), String>;
    fn seq_rm(&mut self, start: i32, end: i32) -> bool;
    fn seq_add(&mut self, start: i32, end: i32, delta: i32);
    fn n_past(&self) -> i32;
    fn set_n_past(&mut self, pos: i32);
    fn seq_pos_max(&self) -> i32;
    fn state_save(&mut self) -> Vec<u8>;
    fn state_load(&mut self, data: &[u8]) -> bool;
    fn clear(&mut self);
}
