use crate::{Ocr, Text, onnx};
use dome_core::{Rect, Result};
use image::{RgbImage, imageops};
use ort::{session::Session, value::Tensor};
use std::{path::Path, sync::Mutex};

const TALL: u32 = 48;
const WIDTHS: [u32; 5] = [128, 256, 512, 1024, 1920];
const BATCH: usize = 8;
const LONG: u32 = 1920;

pub struct Paddle { det: Mutex<Session>, rec: Mutex<Session>, chars: Vec<String> }

impl Paddle {
    pub fn load(dir: &Path) -> Result<Self> {
        let open = |n: &str| onnx::open(&dir.join(n).to_string_lossy());
        Ok(Paddle { det: Mutex::new(open("det.onnx")?), rec: Mutex::new(open("rec.onnx")?), chars: chars(&std::fs::read_to_string(dir.join("rec.yml"))?)? })
    }

    fn lines(&self, img: &RgbImage) -> Result<Vec<Rect>> {
        let s = (LONG as f32 / img.width().max(img.height()) as f32).min(1.0);
        let small = (s < 1.0).then(|| imageops::resize(img, (img.width() as f32 * s) as u32, (img.height() as f32 * s) as u32, imageops::FilterType::Triangle));
        let img = small.as_ref().unwrap_or(img);
        let (w, h) = (img.width().next_multiple_of(128), img.height().next_multiple_of(128));
        let input = planes(img, w, h, |v, c| (v / 255.0 - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c]);
        let mut det = self.det.lock().unwrap();
        let out = det.run(ort::inputs![Tensor::from_array(([1usize, 3, h as usize, w as usize], input))?])?;
        let (_, heat) = out[0].try_extract_tensor::<f32>()?;
        Ok(boxes(heat, w as usize, h as usize).into_iter().map(|r| {
            let f = |v: i32| (v as f32 / s) as i32;
            Rect { x: f(r.x), y: f(r.y), w: f(r.w), h: f(r.h) }
        }).collect())
    }
}

fn planes(img: &RgbImage, w: u32, h: u32, f: impl Fn(f32, usize) -> f32) -> Vec<f32> {
    let n = (w * h) as usize;
    let mut out: Vec<f32> = (0..3).flat_map(|c| std::iter::repeat_n(f(0.0, c), n)).collect();
    for (x, y, p) in img.enumerate_pixels() {
        for c in 0..3 { out[c * n + (y * w + x) as usize] = f(p[2 - c] as f32, c) }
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

impl Ocr for Paddle {
    fn read(&self, img: &RgbImage) -> Result<Vec<Text>> {
        let mut out = vec![];
        let mut groups: Vec<Vec<(Rect, RgbImage)>> = vec![vec![]; WIDTHS.len()];
        for at in self.lines(img)? {
            let at = crate::clamp(at, img.width() as i32, img.height() as i32);
            if at.w < 2 || at.h < 2 { continue }
            let part = imageops::crop_imm(img, at.x as u32, at.y as u32, at.w as u32, at.h as u32);
            let wide = (at.w as u32 * TALL).div_ceil(at.h as u32).clamp(8, WIDTHS[WIDTHS.len() - 1]);
            groups[WIDTHS.iter().position(|w| wide <= *w).unwrap()].push((at, imageops::resize(&*part, wide, TALL, imageops::FilterType::Triangle)));
        }
        let mut rec = self.rec.lock().unwrap();
        for (group, wide) in groups.iter().zip(WIDTHS) {
            for some in group.chunks(BATCH) {
                let mut input: Vec<f32> = some.iter().flat_map(|(_, i)| planes(i, wide, TALL, |v, _| v / 127.5 - 1.0)).collect();
                input.resize(BATCH * (3 * TALL * wide) as usize, -1.0);
                let got = rec.run(ort::inputs![Tensor::from_array(([BATCH, 3, TALL as usize, wide as usize], input))?])?;
                let (shape, rows) = got[0].try_extract_tensor::<f32>()?;
                let (steps, classes) = (shape[1] as usize, shape[2] as usize);
                for ((at, _), row) in some.iter().zip(rows.chunks_exact(steps * classes)) {
                    let (text, sure) = read(row, classes, &self.chars);
                    if !text.is_empty() && sure > 0.5 { out.push(Text { at: *at, text, sure }) }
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
