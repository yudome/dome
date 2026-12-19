use dome_core::{Element, Rect, Result};
use image::{Rgb, RgbImage, imageops};
use std::collections::HashMap;

#[cfg(feature = "onnx")] pub mod onnx;
#[cfg(feature = "ocrs")] pub mod ocr;

pub trait Detector: Send + Sync { fn detect(&self, img: &RgbImage) -> Result<Vec<Rect>>; }
pub trait Ocr: Send + Sync { fn read(&self, img: &RgbImage) -> Result<Vec<(Rect, String)>>; }

pub fn iou(a: &Rect, b: &Rect) -> f32 {
    let (x1, y1) = (a.x.max(b.x), a.y.max(b.y));
    let (x2, y2) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    let i = ((x2 - x1).max(0) * (y2 - y1).max(0)) as f32;
    i / ((a.w * a.h + b.w * b.h) as f32 - i).max(1.0)
}

fn inside(t: &Rect, b: &Rect) -> bool {
    let (cx, cy) = t.center();
    cx >= b.x && cx <= b.x + b.w && cy >= b.y && cy <= b.y + b.h
}

pub fn nms(mut v: Vec<(Rect, f32)>, thr: f32) -> Vec<Rect> {
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut keep: Vec<Rect> = vec![];
    for (r, _) in v { if keep.iter().all(|k| iou(k, &r) < thr) { keep.push(r) } }
    keep
}

pub fn letterbox(img: &RgbImage, size: u32) -> (Vec<f32>, f32, (u32, u32)) {
    let s = size as f32 / img.width().max(img.height()) as f32;
    let (w, h) = ((img.width() as f32 * s).round() as u32, (img.height() as f32 * s).round() as u32);
    let r = imageops::resize(img, w.max(1), h.max(1), imageops::FilterType::Triangle);
    let (px, py) = ((size - r.width()) / 2, (size - r.height()) / 2);
    let n = (size * size) as usize;
    let mut out = vec![114.0 / 255.0; 3 * n];
    for (x, y, p) in r.enumerate_pixels() {
        let i = ((y + py) * size + x + px) as usize;
        for c in 0..3 { out[c * n + i] = p[c] as f32 / 255.0 }
    }
    (out, s, (px, py))
}

pub fn decode(out: &[f32], n: usize, conf: f32, scale: f32, pad: (u32, u32)) -> Vec<(Rect, f32)> {
    (0..n).filter(|&i| out[4 * n + i] >= conf).map(|i| {
        let g = |k: usize| out[k * n + i];
        let (cx, cy) = ((g(0) - pad.0 as f32) / scale, (g(1) - pad.1 as f32) / scale);
        let (w, h) = (g(2) / scale, g(3) / scale);
        (Rect { x: (cx - w / 2.0) as i32, y: (cy - h / 2.0) as i32, w: w as i32, h: h as i32 }, out[4 * n + i])
    }).collect()
}

pub fn merge(icons: &[Rect], texts: &[(Rect, String)]) -> Vec<Element> {
    let mut used = vec![false; texts.len()];
    let mut els: Vec<(Rect, &str, String)> = icons.iter().map(|b| {
        let label: Vec<&str> = texts.iter().enumerate().filter(|(_, (t, _))| inside(t, b))
            .map(|(i, (_, s))| { used[i] = true; s.as_str() }).collect();
        (*b, if label.is_empty() { "icon" } else { "btn" }, label.join(" "))
    }).collect();
    els.extend(texts.iter().zip(&used).filter(|(_, u)| !**u).map(|((r, s), _)| (*r, "text", s.clone())));
    els.sort_by_key(|(r, ..)| (r.y / 12, r.x));
    els.into_iter().enumerate().map(|(i, (at, k, label))| Element { id: i as u32 + 1, kind: k.into(), label, at }).collect()
}

const DIGITS: [u16; 10] = [0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7249, 0x7BEF, 0x7BCF];

fn rect(img: &mut RgbImage, r: Rect, c: Rgb<u8>, fill: bool) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    for y in r.y.max(0)..(r.y + r.h).min(h) {
        for x in r.x.max(0)..(r.x + r.w).min(w) {
            if fill || x - r.x < 2 || y - r.y < 2 || r.x + r.w - x <= 2 || r.y + r.h - y <= 2 { img.put_pixel(x as u32, y as u32, c) }
        }
    }
}

pub fn mark(img: &RgbImage, els: &[Element]) -> RgbImage {
    let mut m = img.clone();
    let pal = [Rgb([255, 64, 129]), Rgb([0, 176, 255]), Rgb([255, 171, 0]), Rgb([0, 200, 83])];
    for e in els {
        let c = pal[e.id as usize % pal.len()];
        rect(&mut m, e.at, c, false);
        let s = e.id.to_string();
        let tag = Rect { x: e.at.x, y: (e.at.y - 14).max(0), w: s.len() as i32 * 8 + 4, h: 14 };
        rect(&mut m, tag, c, true);
        for (k, ch) in s.bytes().enumerate() {
            let bits = DIGITS[(ch - b'0') as usize];
            for py in 0..5 { for px in 0..3 {
                if bits >> (14 - (py * 3 + px)) & 1 == 1 {
                    rect(&mut m, Rect { x: tag.x + 2 + k as i32 * 8 + px * 2, y: tag.y + 2 + py * 2, w: 2, h: 2 }, Rgb([0, 0, 0]), true);
                }
            }}
        }
    }
    m
}

pub fn tiles(img: &RgbImage) -> Vec<u64> {
    let (tw, th) = (img.width().div_ceil(32), img.height().div_ceil(32));
    let mut h = vec![0xcbf29ce484222325u64; (tw * th) as usize];
    for (x, y, p) in img.enumerate_pixels() {
        let t = &mut h[((y / 32) * tw + x / 32) as usize];
        for b in p.0 { *t = (*t ^ b as u64).wrapping_mul(0x100000001b3) }
    }
    h
}

pub struct Blobs;

impl Detector for Blobs {
    fn detect(&self, img: &RgbImage) -> Result<Vec<Rect>> {
        let bg = *img.get_pixel(0, 0);
        let (w, h) = img.dimensions();
        let mut seen = vec![false; (w * h) as usize];
        let mut out = vec![];
        for sy in 0..h { for sx in 0..w {
            let i = (sy * w + sx) as usize;
            if seen[i] || *img.get_pixel(sx, sy) == bg { continue }
            let (mut x0, mut y0, mut x1, mut y1) = (sx, sy, sx, sy);
            let mut stack = vec![(sx, sy)];
            seen[i] = true;
            while let Some((x, y)) = stack.pop() {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < w && ny < h && !seen[(ny * w + nx) as usize] && *img.get_pixel(nx, ny) != bg {
                        seen[(ny * w + nx) as usize] = true; stack.push((nx, ny));
                    }
                }
            }
            if x1 - x0 >= 8 && y1 - y0 >= 8 { out.push(Rect { x: x0 as i32, y: y0 as i32, w: (x1 - x0 + 1) as i32, h: (y1 - y0 + 1) as i32 }) }
        }}
        Ok(out)
    }
}

pub struct Engine { pub det: Box<dyn Detector>, pub ocr: Option<Box<dyn Ocr>>, pub max_w: u32, cache: HashMap<String, (Vec<u64>, Vec<Element>)> }

pub struct Seen { pub marked: RgbImage, pub els: Vec<Element>, pub changed: bool }

impl Engine {
    pub fn new(det: Box<dyn Detector>, ocr: Option<Box<dyn Ocr>>) -> Self { Engine { det, ocr, max_w: 1280, cache: HashMap::new() } }

    pub fn see(&mut self, win: &str, img: &RgbImage) -> Result<Seen> {
        let t = tiles(img);
        let (els, changed) = match self.cache.get(win) {
            Some((old, els)) if *old == t => (els.clone(), false),
            _ => {
                let icons = self.det.detect(img)?;
                let texts = match &self.ocr { Some(o) => o.read(img)?, None => vec![] };
                (merge(&icons, &texts), true)
            }
        };
        self.cache.insert(win.into(), (t, els.clone()));
        let mut marked = mark(img, &els);
        if marked.width() > self.max_w {
            let h = marked.height() * self.max_w / marked.width();
            marked = imageops::resize(&marked, self.max_w, h, imageops::FilterType::Triangle);
        }
        Ok(Seen { marked, els, changed })
    }
}

pub fn png(img: &RgbImage) -> Result<Vec<u8>> {
    let mut v = std::io::Cursor::new(vec![]);
    img.write_to(&mut v, image::ImageFormat::Png)?;
    Ok(v.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect { Rect { x, y, w, h } }

    fn dialog() -> RgbImage {
        let mut img = RgbImage::from_pixel(400, 200, Rgb([240, 240, 240]));
        rect(&mut img, r(20, 140, 100, 30), Rgb([60, 120, 220]), true);
        rect(&mut img, r(280, 140, 100, 30), Rgb([200, 200, 200]), true);
        rect(&mut img, r(20, 20, 24, 24), Rgb([30, 30, 30]), true);
        img
    }

    #[test]
    fn nms_and_iou() {
        assert!((iou(&r(0, 0, 10, 10), &r(5, 0, 10, 10)) - 1.0 / 3.0).abs() < 1e-3);
        assert_eq!(nms(vec![(r(0, 0, 10, 10), 0.5), (r(1, 0, 10, 10), 0.9), (r(50, 50, 5, 5), 0.3)], 0.5), [r(1, 0, 10, 10), r(50, 50, 5, 5)]);
    }

    #[test]
    fn letterbox_and_decode_roundtrip() {
        let img = RgbImage::new(1280, 640);
        let (t, s, pad) = letterbox(&img, 640);
        assert_eq!((t.len(), s, pad), (3 * 640 * 640, 0.5, (0, 160)));
        let out = [100.0, 10.0, 222.5, 10.0, 100.0, 4.0, 25.0, 4.0, 0.9, 0.1];
        assert_eq!(decode(&out, 2, 0.3, s, pad), vec![(r(100, 100, 200, 50), 0.9)]);
    }

    #[test]
    fn merge_labels_buttons_and_orders() {
        let els = merge(&[r(280, 140, 100, 30), r(20, 140, 100, 30), r(20, 20, 24, 24)],
            &[(r(40, 148, 40, 14), "Save".into()), (r(300, 148, 50, 14), "Cancel".into()), (r(60, 24, 80, 14), "Settings".into())]);
        let got: Vec<_> = els.iter().map(|e| format!("{} {} {}", e.id, e.kind, e.label)).collect();
        assert_eq!(got, ["1 icon ", "2 text Settings", "3 btn Save", "4 btn Cancel"]);
    }

    #[test]
    fn engine_on_synthetic_screenshot_with_cache_and_marks() {
        let img = dialog();
        let mut e = Engine::new(Box::new(Blobs), None);
        e.max_w = 200;
        let s = e.see("w1", &img).unwrap();
        assert_eq!(s.els.iter().map(|e| e.at).collect::<Vec<_>>(), [r(20, 20, 24, 24), r(20, 140, 100, 30), r(280, 140, 100, 30)]);
        assert!(s.changed && s.marked.width() == 200 && s.marked.height() == 100);
        let full = mark(&img, &s.els);
        assert_ne!(full.get_pixel(20, 140), img.get_pixel(20, 140), "box drawn");
        assert_eq!(full.get_pixel(70, 155), img.get_pixel(70, 155), "inside untouched");
        assert!(!e.see("w1", &img).unwrap().changed, "unchanged pixels reuse elements");
        let mut img2 = img.clone();
        rect(&mut img2, r(200, 60, 40, 40), Rgb([0, 0, 0]), true);
        let s2 = e.see("w1", &img2).unwrap();
        assert!(s2.changed && s2.els.len() == 4);
        assert!(png(&s2.marked).unwrap().starts_with(b"\x89PNG"));
    }
}
