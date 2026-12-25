use crate::{Node, Radius, part::{Slot, part}};
use rune::{Pixels, SurfaceFit};
use crate::part::el;
use std::path::Path;

#[derive(Clone)]
pub struct Picture(Pixels);

impl Picture {
    pub fn decode(bytes: &[u8], longest: u32) -> Result<Self, String> {
        let (w, h, rgba) = if bytes.windows(4).take(1024).any(|w| w == b"<svg") { rune::image::svg_rgba(bytes, longest) } else { rune::raster_rgba_contain(bytes, longest, longest, rune::ImageLimits::default()) }.map_err(|e| e.0)?;
        Self::from_rgba(w, h, rgba)
    }
    pub fn file(path: &Path, longest: u32) -> Result<Self, String> {
        Self::decode(&std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?, longest)
    }
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, String> {
        if width == 0 || height == 0 || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 { return Err(format!("{} bytes are not a {width}x{height} picture", rgba.len())) }
        Ok(Self(Pixels::from_rgba(width, height, rgba)))
    }
    pub(crate) fn pixels(&self) -> &Pixels { &self.0 }
    pub fn size(&self) -> (u32, u32) { self.0.size() }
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
