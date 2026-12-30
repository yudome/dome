use crate::{Ocr, Text, onnx};
use dome_core::{Rect, Result};
use image::{Rgb, RgbImage, imageops};
use ort::{session::Session, value::Tensor};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Mutex, OnceLock}};

const TALL: u32 = 48;
const WIDTHS: [u32; 5] = [128, 256, 512, 1024, 1920];
const BATCH: usize = 8;
const PIECE: u32 = 1600;
const OVER: u32 = 64;
const KNOWN: usize = 2000;

type Line = (u32, u32, u64);

#[derive(Default)]
struct Known { new: HashMap<Line, (String, f32)>, old: HashMap<Line, (String, f32)> }

impl Known {
    fn get(&mut self, k: &Line) -> Option<(String, f32)> {
        let v = self.new.get(k).cloned().or_else(|| self.old.remove(k))?;
        self.put(*k, v.clone());
        Some(v)
    }
    fn put(&mut self, k: Line, v: (String, f32)) {
        if self.new.len() >= KNOWN && !self.new.contains_key(&k) { self.old = std::mem::take(&mut self.new) }
        self.new.insert(k, v);
    }
}

pub struct Paddle { det: Mutex<Session>, rec: Mutex<Session>, chars: Vec<String>, known: Mutex<Known> }

pub struct Late { dir: PathBuf, ocr: OnceLock<Option<Paddle>> }

impl Late {
    pub fn new(dir: PathBuf) -> Self { Late { dir, ocr: OnceLock::new() } }
}

impl Ocr for Late {
    fn read(&self, img: &RgbImage) -> Result<Vec<Text>> {
        self.ocr.get_or_init(|| Paddle::load(&self.dir).map_err(|e| eprintln!("eyes: no text reading, {}: {e:#}", self.dir.display())).ok()).as_ref().map_or(Ok(vec![]), |o| o.read(img))
    }
}

impl Paddle {
    pub fn load(dir: &Path) -> Result<Self> {
        let open = |n: &str| onnx::open(&dir.join(n).to_string_lossy());
        Ok(Paddle { det: Mutex::new(open("det.onnx")?), rec: Mutex::new(open("rec.onnx")?), chars: chars(&std::fs::read_to_string(dir.join("rec.yml"))?)?, known: Default::default() })
    }

    fn lines(&self, img: &RgbImage) -> Result<Vec<Rect>> {
        let (across, down) = (cuts(img.width(), 0), cuts(img.height(), OVER));
        let mut out: Vec<Rect> = vec![];
        for (top, tall) in &down {
            let mut row: Vec<Rect> = vec![];
            for (left, wide) in &across {
                let part = imageops::crop_imm(img, *left, *top, *wide, *tall).to_image();
                let core = |r: &Rect| { let y = r.center().1; (*top == 0 || y >= (OVER / 2) as i32) && (top + tall == img.height() || y < (tall - OVER / 2) as i32) };
                for r in self.find(&part)?.into_iter().filter(core) { seam(&mut row, crate::shifted(&r, (*left as i32, *top as i32)), *left as i32) }
            }
            out.append(&mut row);
        }
        Ok(out)
    }

    fn find(&self, img: &RgbImage) -> Result<Vec<Rect>> {
        let (w, h) = (img.width().next_multiple_of(128), img.height().next_multiple_of(128));
        let input = planes(img, w, h, |v, c| (v / 255.0 - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c]);
        let mut det = self.det.lock().unwrap();
        let out = det.run(ort::inputs![Tensor::from_array(([1usize, 3, h as usize, w as usize], input))?])?;
        let (_, heat) = out[0].try_extract_tensor::<f32>()?;
        Ok(boxes(heat, w as usize, h as usize))
    }
}

fn cuts(long: u32, over: u32) -> Vec<(u32, u32)> {
    let n = long.div_ceil(PIECE).max(1);
    let step = long.div_ceil(n);
    (0..n).map(|i| (i * step, (step + over).min(long - i * step))).collect()
}

fn seam(row: &mut Vec<Rect>, r: Rect, at: i32) {
    let level = |o: &Rect| (o.y + o.h).min(r.y + r.h) - o.y.max(r.y) > o.h.min(r.h) / 2;
    match row.iter_mut().find(|o| at > 0 && r.x <= at + 4 && o.x + o.w >= at - 4 && o.x < at && level(o)) { Some(o) => *o = crate::join(*o, r), None => row.push(r) }
}

fn planes(img: &RgbImage, w: u32, h: u32, f: impl Fn(f32, usize) -> f32) -> Vec<f32> {
    let n = (w * h) as usize;
    let mut out = Vec::with_capacity(3 * n);
    for c in 0..3 {
        let of: [f32; 256] = std::array::from_fn(|v| f(v as f32, c));
        for row in img.as_raw().chunks_exact(img.width() as usize * 3) {
            out.extend(row.chunks_exact(3).map(|p| of[p[2 - c] as usize]));
            out.resize(out.len() + (w - img.width()) as usize, of[0]);
        }
        out.resize((c + 1) * n, of[0]);
    }
    out
}

fn boxes(heat: &[f32], w: usize, h: usize) -> Vec<Rect> {
    let (mut seen, mut stack, mut out) = (vec![false; w * h], vec![], vec![]);
    for start in 0..w * h {
        if seen[start] || heat[start] <= 0.2 { continue }
        let (mut x0, mut y0, mut x1, mut y1, mut sum, mut n) = (w, h, 0, 0, 0.0, 0);
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1, sum, n) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y), sum + heat[i], n + 1);
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && !seen[j] && heat[j] > 0.2 { seen[j] = true; stack.push(j) }
            }
        }
        let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        if sum / (n as f32) < 0.45 || bw < 3.0 || bh < 3.0 { continue }
        let d = (bw * bh * 1.4 / (2.0 * (bw + bh))).round() as i32;
        let (x, y) = ((x0 as i32 - d).max(0), (y0 as i32 - d).max(0));
        out.push(Rect { x, y, w: (x1 as i32 + 1 + d).min(w as i32) - x, h: (y1 as i32 + 1 + d).min(h as i32) - y });
    }
    out
}

fn chars(yml: &str) -> Result<Vec<String>> {
    let list: Vec<String> = yml.lines().skip_while(|l| l.trim() != "character_dict:").skip(1).map_while(|l| l.trim_start().strip_prefix("- "))
        .map(|v| match v.as_bytes() {
            [b'\'', .., b'\''] if v.len() > 2 => v[1..v.len() - 1].replace("''", "'"),
            [b'"', .., b'"'] if v.len() > 2 => v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"),
            _ => v.into(),
        }).collect();
    anyhow::ensure!(!list.is_empty(), "rec.yml has no character_dict");
    Ok(list)
}

fn read(rows: &[f32], classes: usize, chars: &[String]) -> (String, f32) {
    let (mut text, mut last, mut sure, mut n) = (String::new(), 0, 0.0, 0);
    for row in rows.chunks_exact(classes) {
        let (i, top) = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        if i != 0 && i != last {
            text.push_str(chars.get(i - 1).map_or(" ", |c| c));
            let all: f32 = row.iter().sum();
            sure += if (all - 1.0).abs() < 0.01 { *top } else { 1.0 / row.iter().map(|v| (v - top).exp()).sum::<f32>() };
            n += 1;
        }
        last = i;
    }
    (text.trim().into(), if n == 0 { 0.0 } else { sure / n as f32 })
}

fn uncaret(img: &mut RgbImage) {
    let mut count = std::collections::HashMap::new();
    for p in img.pixels().step_by(7) { *count.entry(p.0).or_insert(0u32) += 1 }
    let Some(back) = count.into_iter().max_by_key(|(c, n)| (*n, *c)).map(|(c, _)| Rgb(c)) else { return };
    let far = |a: &Rgb<u8>, b: &Rgb<u8>| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 40);
    let ink: Vec<Option<(u32, u32, bool)>> = (0..img.width()).map(|x| {
        let ys: Vec<u32> = (0..img.height()).filter(|y| far(img.get_pixel(x, *y), &back)).collect();
        let (top, end) = (*ys.first()?, *ys.last()?);
        Some((top, end, ys.len() as u32 == end - top + 1 && ys.iter().all(|y| !far(img.get_pixel(x, *y), img.get_pixel(x, top)))))
    }).collect();
    let Some(tall) = ink.iter().flatten().filter(|c| c.2).map(|c| c.1 - c.0).max() else { return };
    let bar: Vec<usize> = (0..ink.len()).filter(|x| ink[*x].is_some_and(|c| c.2 && c.1 - c.0 == tall)).collect();
    if bar.is_empty() || bar.len() > 2 || bar[bar.len() - 1] - bar[0] + 1 != bar.len() { return }
    let (top, end, _) = ink[bar[0]].unwrap();
    let rest = || ink.iter().enumerate().filter(|(x, _)| !bar.contains(x)).filter_map(|(x, c)| c.map(|c| (x, c)));
    let near = rest().any(|(x, _)| bar.iter().any(|b| b.abs_diff(x) <= 3));
    if near && rest().all(|(_, c)| c.0 > top && c.1 < end) {
        for x in bar { for y in 0..img.height() { img.put_pixel(x as u32, y, back) } }
    }
}

impl Ocr for Paddle {
    fn read(&self, img: &RgbImage) -> Result<Vec<Text>> {
        let mut out = vec![];
        let mut known = self.known.lock().unwrap();
        let mut add = |at: Rect, text: String, sure: f32| if !text.is_empty() && sure > 0.5 { out.push(Text { at, text, sure }) };
        let mut groups: Vec<Vec<(Rect, Line, RgbImage)>> = vec![vec![]; WIDTHS.len()];
        for at in self.lines(img)?.into_iter().map(|at| crate::clamp(at, img.width() as i32, img.height() as i32)).filter(|at| at.w > 1 && at.h > 1).flat_map(|at| crate::spans(img, at)) {
            if at.w < 2 || at.h < 2 { continue }
            let line = (at.w as u32, at.h as u32, crate::print(img, &at));
            if let Some((text, sure)) = known.get(&line) { add(at, text, sure); continue }
            let mut part = imageops::crop_imm(img, at.x as u32, at.y as u32, at.w as u32, at.h as u32).to_image();
            uncaret(&mut part);
            let wide = (at.w as u32 * TALL).div_ceil(at.h as u32).clamp(8, WIDTHS[WIDTHS.len() - 1]);
            groups[WIDTHS.iter().position(|w| wide <= *w).unwrap()].push((at, line, imageops::resize(&part, wide, TALL, imageops::FilterType::Triangle)));
        }
        let mut rec = self.rec.lock().unwrap();
        for (group, wide) in groups.iter().zip(WIDTHS) {
            for some in group.chunks(BATCH) {
                let mut input: Vec<f32> = some.iter().flat_map(|(.., i)| planes(i, wide, TALL, |v, _| v / 127.5 - 1.0)).collect();
                input.resize(BATCH * (3 * TALL * wide) as usize, -1.0);
                let got = rec.run(ort::inputs![Tensor::from_array(([BATCH, 3, TALL as usize, wide as usize], input))?])?;
                let (shape, rows) = got[0].try_extract_tensor::<f32>()?;
                let (steps, classes) = (shape[1] as usize, shape[2] as usize);
                for ((at, line, _), row) in some.iter().zip(rows.chunks_exact(steps * classes)) {
                    let (text, sure) = read(row, classes, &self.chars);
                    known.put(*line, (text.clone(), sure));
                    add(*at, text, sure);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_load_on_the_first_read_and_only_once() {
        let late = Late::new("/nonexistent/ocr".into());
        assert!(late.ocr.get().is_none());
        assert!(late.read(&RgbImage::new(8, 8)).unwrap().is_empty());
        assert!(late.ocr.get().is_some_and(|o| o.is_none()));
        assert!(late.read(&RgbImage::new(8, 8)).unwrap().is_empty());
    }

    #[test]
    fn a_picture_becomes_blue_green_red_planes_with_a_border() {
        let img = RgbImage::from_fn(2, 1, |x, _| Rgb([x as u8 * 10 + 1, x as u8 * 10 + 2, x as u8 * 10 + 3]));
        assert_eq!(planes(&img, 3, 2, |v, c| v + c as f32 * 100.0), [3., 13., 0., 0., 0., 0., 102., 112., 100., 100., 100., 100., 201., 211., 200., 200., 200., 200.]);
    }

    #[test]
    fn a_text_cursor_is_painted_over_and_a_letter_is_not() {
        let (white, black) = (Rgb([255; 3]), Rgb([20; 3]));
        let bar = |img: &mut RgbImage, x: u32, y: std::ops::Range<u32>| y.for_each(|y| img.put_pixel(x, y, black));
        let mut text = RgbImage::from_pixel(60, 24, white);
        for x in 5..40 { if x % 7 < 3 { bar(&mut text, x, 5..18) } }
        for (x, y, gone) in [(40, 2..22, true), (40, 4..16, false), (55, 2..22, false)] {
            let mut seen = text.clone();
            bar(&mut seen, x, y);
            let before = seen.clone();
            uncaret(&mut seen);
            assert!(seen == if gone { text.clone() } else { before }, "{x}");
        }
        let plain = text.clone();
        uncaret(&mut text);
        assert!(text == plain);
    }

    #[test]
    fn a_known_line_is_kept_while_it_is_used() {
        let mut k = Known::default();
        k.put((1, 1, 0), ("kept".into(), 1.0));
        for i in 1..3 * KNOWN as u64 { k.put((2, 2, i), (String::new(), 0.0)); assert_eq!(k.get(&(1, 1, 0)).unwrap().0, "kept") }
        assert!(k.get(&(2, 2, 1)).is_none() && k.new.len() + k.old.len() <= 2 * KNOWN);
    }

    #[test]
    fn a_large_picture_is_cut_and_a_line_over_the_cut_is_one() {
        assert_eq!((cuts(1516, 0), cuts(2540, 0), cuts(1700, OVER)), (vec![(0, 1516)], vec![(0, 1270), (1270, 1270)], vec![(0, 914), (850, 850)]));
        let r = |x, y, w| Rect { x, y, w, h: 20 };
        let mut row = vec![r(1200, 10, 70), r(1200, 60, 40)];
        seam(&mut row, r(1270, 12, 50), 1270);
        seam(&mut row, r(1270, 60, 50), 1270);
        assert_eq!(row, [Rect { x: 1200, y: 10, w: 120, h: 22 }, r(1200, 60, 40), r(1270, 60, 50)]);
    }

    #[test]
    fn heat_becomes_grown_boxes_and_rows_become_text() {
        let mut heat = vec![0.0; 64 * 32];
        for y in 10..16 { for x in 10..40 { heat[y * 64 + x] = 0.9 } }
        heat[0] = 0.9;
        assert_eq!(boxes(&heat, 64, 32), [Rect { x: 6, y: 6, w: 38, h: 14 }]);
        let list = chars("PostProcess:\n  character_dict:\n  - a\n  - ''''\n  - \"\\\"\"\nx: 1").unwrap();
        assert_eq!(list, ["a", "'", "\""]);
        let row = |i: usize| (0..5).map(move |k| if k == i { 0.96 } else { 0.01 });
        let rows: Vec<f32> = [1, 1, 0, 1, 4, 2].into_iter().flat_map(row).collect();
        let (text, sure) = read(&rows, 5, &list);
        assert!(text == "aa '" && (sure - 0.96).abs() < 1e-3, "{text} {sure}");
    }
}
