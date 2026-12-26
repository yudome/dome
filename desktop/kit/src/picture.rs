use crate::{Node, Radius, part::{Slot, part}};
use rune::{Pixels, SurfaceFit};
use crate::part::el;
use std::{path::{Path, PathBuf}, sync::OnceLock};

static COPIES: OnceLock<PathBuf> = OnceLock::new();

fn bytes(path: &Path) -> Result<Vec<u8>, String> {
    let copy = COPIES.get().and_then(|root| Some(root.join(path.strip_prefix("/").ok()?))).filter(|p| p.exists());
    std::fs::read(copy.as_deref().unwrap_or(path)).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Clone)]
pub struct Picture(Pixels);

impl Picture {
    pub fn decode(bytes: &[u8], longest: u32) -> Result<Self, String> {
        let (w, h, rgba) = if bytes.windows(4).take(1024).any(|w| w == b"<svg") { rune::image::svg_rgba(bytes, longest) } else { rune::raster_rgba_contain(bytes, longest, longest, rune::ImageLimits::default()) }.map_err(|e| e.0)?;
        Self::from_rgba(w, h, rgba)
    }
    pub fn copies_in(root: PathBuf) { let _ = COPIES.set(root); }
    pub fn file(path: &Path, longest: u32) -> Result<Self, String> { Self::decode(&bytes(path)?, longest) }
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, String> {
        if width == 0 || height == 0 || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 { return Err(format!("{} bytes are not a {width}x{height} picture", rgba.len())) }
        Ok(Self(Pixels::from_rgba(width, height, rgba)))
    }
    pub fn show(&self, width: u32, height: u32, rgba: Vec<u8>) { self.0.set(width, height, rgba) }
    pub fn become_file(&self, path: &Path, longest: u32) -> Result<(), String> {
        let (w, h, rgba) = Self::file(path, longest)?.0.to_rgba().ok_or("the picture is empty")?;
        self.show(w, h, rgba);
        Ok(())
    }
    pub fn blurred_file(path: &Path, longest: u32, reach: u32) -> Result<Self, String> {
        let bytes = bytes(path)?;
        let (w, h, mut rgba) = rune::raster_rgba_contain(&bytes, longest, longest, rune::ImageLimits::default()).map_err(|e| e.0)?;
        for _ in 0..3 { blur(&mut rgba, w as usize, h as usize, reach as usize) }
        Self::from_rgba(w, h, rgba)
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.0.to_png().map_err(|e| e.0)?).map_err(|e| format!("{}: {e}", path.display()))
    }
    pub(crate) fn pixels(&self) -> &Pixels { &self.0 }
    pub fn size(&self) -> (u32, u32) { self.0.size() }
}

fn blur(rgba: &mut [u8], w: usize, h: usize, reach: usize) {
    let mut pass = |lines: usize, long: usize, at: &dyn Fn(usize, usize) -> usize| for line in 0..lines {
        for c in 0..4 {
            let old: Vec<u32> = (0..long).map(|i| u32::from(rgba[at(line, i) * 4 + c])).collect();
            let near = |i: isize| old[i.clamp(0, long as isize - 1) as usize];
            let mut sum: u32 = (-(reach as isize)..=reach as isize).map(near).sum();
            for i in 0..long {
                rgba[at(line, i) * 4 + c] = (sum / (2 * reach as u32 + 1)) as u8;
                sum = sum + near((i + reach + 1) as isize) - near(i as isize - reach as isize);
            }
        }
    };
    pass(h, w, &|y, x| y * w + x);
    pass(w, h, &|x, y| y * w + x);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_blur_spreads_an_edge_and_keeps_flat_parts() {
        let mut rgba: Vec<u8> = (0..20).flat_map(|x| [if x < 10 { 0 } else { 200 }, 0, 0, 255]).collect();
        super::blur(&mut rgba, 20, 1, 2);
        let red = |x: usize| rgba[x * 4];
        assert_eq!((red(0), red(9), red(10), red(19), rgba[3]), (0, 80, 120, 200, 255));
    }
}

pub struct Image { slot: Slot, picture: Picture, fit: SurfaceFit, radius: Option<Radius> }
part!(Image);

impl Image {
    #[track_caller]
    pub fn new(picture: &Picture) -> Self { Self { slot: Slot::new("Image"), picture: picture.clone(), fit: SurfaceFit::Fit, radius: None } }
    pub fn cover(mut self) -> Self { self.fit = SurfaceFit::Fill; self }
    pub fn radius(mut self, r: Radius) -> Self { self.radius = Some(r); self }
}

impl<S> From<Image> for Node<S> {
    fn from(i: Image) -> Self {
        let (w, h) = i.picture.size();
        crate::blame::picture(i.slot.mark, i64::from(w) * i64::from(h) * 4);
        let mut e = el().pixels_fit(&i.picture.0, i.fit).role("img");
        if let Some(r) = i.radius { e = e.radius(r.px()) }
        Node::new(i.slot.put(e))
    }
}
