use crate::{Alpha, Color, Effect, Node, Part, Picture, Shader, effect, part::{Slot, el, part}, text, words};
use rune::{El, Pixels};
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
            let place = self.letters.0.places.get(&c.letter).copied().filter(|_| c.letter != ' ');
            let [low, high, ..] = place.unwrap_or(0).to_le_bytes();
            for (part, rgb) in [c.ink, c.back.unwrap_or(back), [low, high, if place.is_some() { 255 } else { 0 }]].into_iter().enumerate() { all[part * plane + i * 4..][..3].copy_from_slice(&rgb) }
        }
        all[plane * 3..][..3].copy_from_slice(&back);
        self.pixels.set(wide as u32, (rows * 3 + 1) as u32, all);
    }
    pub fn painted(&self, strength: f32, above: f32) -> Result<Picture, String> {
        let (Some((wide, high, cells)), Some((across, _, sheet))) = (self.pixels.to_rgba(), self.letters.0.picture.pixels().to_rgba()) else { return Err("nothing is drawn yet".into()) };
        let (wide, rows, across) = (wide as usize, (high as usize - 1) / 3, across as usize);
        let [columns, _, gw, gh] = self.letters.layout().map(|v| v as usize);
        let (w, h) = (wide * gw / 2, rows * gh / 2);
        let mut out = vec![[0.0; 3]; w * h];
        for (i, o) in out.iter_mut().enumerate() {
            let (x, y) = (i % w * 2, i / w * 2);
            let cell = |part: usize| &cells[((part * rows + y / gh) * wide + x / gw) * 4..][..3];
            let (which, ink, back) = (cell(2), cell(0), cell(1));
            let place = usize::from(which[0]) + usize::from(which[1]) * 256;
            let at = (place / columns * gh + y % gh) * across + place % columns * gw + x % gw;
            let cover = if which[2] < 128 { 0.0 } else { [at, at + 1, at + across, at + across + 1].iter().map(|p| f32::from(sheet[p * 4 + 3])).sum::<f32>() / 1020.0 };
            *o = std::array::from_fn(|c| (f32::from(back[c]) * (1.0 - cover) + f32::from(ink[c]) * cover) / 255.0);
        }
        let near = spread(half(&out, w, h, |c| {
            let t = ((c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722 - above) / (1.0 - above).max(0.001)).clamp(0.0, 1.0);
            c.map(|v| v * t * t * (3.0 - 2.0 * t))
        }), w / 2, h / 2);
        let far = spread(half(&near, w / 2, h / 2, |c| c), w / 4, h / 4);
        let glow = |x: usize, y: usize, c: usize| near[(y / 2).min(h / 2 - 1) * (w / 2) + (x / 2).min(w / 2 - 1)][c] + far[(y / 4).min(h / 4 - 1) * (w / 4) + (x / 4).min(w / 4 - 1)][c];
        let rgba = out.iter().enumerate().flat_map(|(i, o)| { let c = |c: usize| ((o[c] + glow(i % w, i / w, c) * strength).min(1.0) * 255.0).round() as u8; [c(0), c(1), c(2), 255] }).collect();
        Picture::from_rgba(w as u32, h as u32, rgba)
    }
}

fn half(from: &[[f32; 3]], w: usize, h: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> Vec<[f32; 3]> {
    (0..(w / 2) * (h / 2)).map(|i| {
        let at = i / (w / 2) * 2 * w + i % (w / 2) * 2;
        f(std::array::from_fn(|c| (from[at][c] + from[at + 1][c] + from[at + w][c] + from[at + w + 1][c]) / 4.0))
    }).collect()
}

fn spread(from: Vec<[f32; 3]>, w: usize, h: usize) -> Vec<[f32; 3]> {
    const SHARE: [f32; 5] = [0.2270, 0.1946, 0.1216, 0.0541, 0.0162];
    let pass = |from: &[[f32; 3]], long: usize, step: usize, place: &dyn Fn(usize) -> usize| (0..w * h).map(|i| {
        let at = place(i);
        std::array::from_fn(|c| (-4..=4isize).map(|o| from[i - at * step + at.saturating_add_signed(o).min(long - 1) * step][c] * SHARE[o.unsigned_abs()]).sum())
    }).collect::<Vec<[f32; 3]>>();
    let wide = pass(&from, w, 1, &|i| i % w);
    pass(&wide, h, w, &|i| i / w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_painted_grid_has_its_letters_and_their_glow() {
        let sheet = Picture::from_rgba(32, 32, (0..32 * 32).flat_map(|i| [255, 255, 255, if i % 32 < 16 { 0 } else { 255 }]).collect()).unwrap();
        let cells = Cells::new(Letters::picture(sheet, 2, " #").unwrap());
        let blank = Cell { letter: ' ', ink: [0; 3], back: None };
        cells.set(3, [0, 0, 10], &[blank, Cell { letter: '#', ink: [255, 255, 255], back: None }, blank]);
        let look = |strength| { let p = cells.painted(strength, 0.4).unwrap(); (p.size(), p.pixels().to_rgba().unwrap().2) };
        let ((w, h), plain) = look(0.0);
        let at = |rgba: &[u8], x: usize| rgba[(h as usize / 2 * w as usize + x) * 4..][..3].to_vec();
        assert_eq!(((w, h), at(&plain, 2), at(&plain, 12), at(&plain, 22)), ((24, 16), vec![0, 0, 10], vec![255, 255, 255], vec![0, 0, 10]));
        let lit = look(1.0).1;
        assert!(at(&lit, 6)[0] > at(&lit, 1)[0] && at(&lit, 6)[0] > 20, "{:?} {:?}", at(&lit, 6), at(&lit, 1));
    }
}

const ROOM: (f32, f32) = (0.75, 0.5);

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
        if strength.px() <= 0.0 { return self }
        let scene = self.inside.0;
        let pass = |stage: u8, inside: El| {
            let n: Node<S> = Shader::over(effect::BLOOM, Node::<S>::new(inside)).values([strength.px(), above.px(), f32::from(stage), 0.0]).fill().into();
            n.0
        };
        let corner = |e: El, wide: f32, high: f32| el().pin(Some(0.0), None, Some(0.0), None).w_frac(wide).h_frac(high).child(e);
        let half = corner(scene.clone(), 1.0 / ROOM.0, 1.0 / ROOM.1).origin(0.0, 0.0).scale(0.5);
        let spread = (0..4).fold(el().w_full().h_full().clip_corners([0.0; 4]).child(half), |inside, stage| pass(stage, inside));
        let glow = Node::<S>::new(pass(4, corner(spread, ROOM.0, ROOM.1)));
        Self { inside: crate::Box::layers().fill().child(Node::new(scene)).child(glow).into(), ..self }
    }
}

impl<S: 'static> From<Scene<S>> for Node<S> {
    fn from(s: Scene<S>) -> Self {
        let n: Node<S> = match s.tint { Some(c) => Shader::over(effect::TINT, s.inside).color(c).fill().into(), None => s.inside };
        Node::new(s.slot.put(n.0))
    }
}
