use crate::{Alpha, Color, Effect, Node, Part, Picture, Shader, effect, part::{Slot, part}, text, words};
use rune::Pixels;
use std::{collections::HashMap, sync::Arc};

struct Sheet { picture: Picture, across: u32, down: u32, places: HashMap<char, u32> }

#[derive(Clone)]
pub struct Letters(Arc<Sheet>);

impl Letters {
    pub fn picture(picture: Picture, across: u32, letters: &str) -> Result<Self, String> {
        let count = letters.chars().count() as u32;
        let down = count.div_ceil(across.max(1));
        let (w, h) = picture.size();
        if count == 0 || across == 0 || w % across != 0 || h % down != 0 { return Err(format!("{w}x{h} does not hold {count} letters in rows of {across}")) }
        Ok(Self(Arc::new(Sheet { picture, across, down, places: letters.chars().enumerate().map(|(i, c)| (c, i as u32)).collect() })))
    }
    pub fn drawn(letters: &str) -> Result<Self, String> {
        let across = letters.chars().count().min(32) as u32;
        Self::picture(words::sheet(letters, text::CODE.font(), across)?, across, letters)
    }
    fn count(&self) -> u32 { self.0.places.len() as u32 }
    fn layout(&self) -> [f32; 4] {
        let ((w, h), s) = (self.0.picture.size(), &self.0);
        [s.across as f32, s.down as f32, (w / s.across) as f32, (h / s.down) as f32]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell { pub letter: char, pub ink: [u8; 3], pub back: Option<[u8; 3]> }

#[derive(Clone)]
pub struct Cells { letters: Letters, pixels: Pixels }

impl Cells {
    pub fn new(letters: Letters) -> Self { Self { letters, pixels: Pixels::new() } }
    pub fn set(&self, columns: u16, back: [u8; 3], cells: &[Cell]) {
        let (wide, rows) = (usize::from(columns), cells.len() / usize::from(columns).max(1));
        if rows == 0 { return }
        let plane = wide * rows * 4;
        let mut all = vec![255; plane * 3 + wide * 4];
        for (i, c) in cells.iter().take(wide * rows).enumerate() {
            let place = self.letters.0.places.get(&c.letter).copied();
            let [low, high, ..] = place.unwrap_or(0).to_le_bytes();
            for (part, rgb) in [c.ink, c.back.unwrap_or(back), [low, high, if place.is_some() { 255 } else { 0 }]].into_iter().enumerate() { all[part * plane + i * 4..][..3].copy_from_slice(&rgb) }
        }
        all[plane * 3..][..3].copy_from_slice(&back);
        self.pixels.set(wide as u32, (rows * 3 + 1) as u32, all);
    }
}

pub struct Scene<S> { slot: Slot, inside: Node<S>, tint: Option<Color> }
part!(Scene<S>);

impl<S: 'static> Scene<S> {
    #[track_caller]
    pub fn new(inside: impl Into<Node<S>>) -> Self { Self { slot: Slot::new("Scene"), inside: inside.into(), tint: None } }
    #[track_caller]
    pub fn moving(e: Effect, colors: &[Color]) -> Self { Self::new(colors.iter().fold(Shader::new(e).moving(), |s, c| s.color(*c)).fill()) }
    #[track_caller]
    pub fn cells(c: &Cells) -> Self { Self::new(Shader::new(effect::LETTERS).values(c.letters.layout()).values([0.0; 4]).pixels(c.letters.0.picture.pixels()).pixels(&c.pixels).fill()) }
    pub fn ascii(self, letters: &Letters, rows: u16) -> Self {
        let inside = Shader::over(effect::LETTERS, self.inside).values(letters.layout()).values([f32::from(rows), letters.count() as f32, 0.0, 0.0]).pixels(letters.0.picture.pixels()).fill();
        Self { inside: inside.into(), ..self }
    }
    pub fn tint(self, c: Color) -> Self { Self { tint: Some(c), ..self } }
    pub fn bloom(self, strength: Alpha, above: Alpha) -> Self {
        let inside = Shader::over(effect::BLOOM, self.inside).values([strength.px(), above.px(), 0.0, 0.0]).fill();
        Self { inside: inside.into(), ..self }
    }
}

impl<S: 'static> From<Scene<S>> for Node<S> {
    fn from(s: Scene<S>) -> Self {
        let n: Node<S> = match s.tint { Some(c) => Shader::over(effect::TINT, s.inside).color(c).fill().into(), None => s.inside };
        Node::new(s.slot.put(n.0))
    }
}
