use dome_core::{Element, Rect, Result};
use image::{RgbImage, imageops};
use std::collections::HashMap;

pub mod tesseract;

#[cfg(feature = "onnx")] pub mod onnx;
#[cfg(feature = "onnx")] pub mod paddle;

#[derive(Clone, Debug, PartialEq)]
pub struct Text { pub at: Rect, pub text: String, pub sure: f32 }

pub trait Detector: Send + Sync { fn detect(&self, img: &RgbImage) -> Result<Vec<(Rect, f32)>>; }
pub trait Ocr: Send + Sync {
    fn read(&self, img: &RgbImage) -> Result<Vec<Text>>;
}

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

pub fn nms(mut v: Vec<(Rect, f32)>, thr: f32) -> Vec<(Rect, f32)> {
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut keep: Vec<(Rect, f32)> = vec![];
    for r in v { if keep.iter().all(|k| iou(&k.0, &r.0) < thr) { keep.push(r) } }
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

const AREAS: usize = 8;

fn roomy(b: &Rect) -> bool { b.h > 100 && (b.w > 200 || b.h > 200) || b.h > 72 && b.w > 400 }

fn switch_state(img: &RgbImage, r: &Rect) -> Option<bool> {
    if r.w < 24 || r.w > 96 || r.h < 12 || r.h > 54 || r.x < 2 || r.y < 2 || r.x + r.w + 2 >= img.width() as i32 || r.y + r.h + 2 >= img.height() as i32 { return None }
    let ratio = r.w as f32 / r.h as f32;
    if !(1.4..=2.8).contains(&ratio) { return None }
    let out = img.get_pixel((r.x - 2) as u32, (r.y + r.h / 2) as u32).0;
    let inner = Rect { x: r.x + 2, y: r.y + 2, w: r.w - 4, h: r.h - 4 };
    let track = common(img, &inner);
    if track.0.iter().zip(out).map(|(a, b)| a.abs_diff(b) as i32).sum::<i32>() < 45 { return None }
    let cost = |p: &image::Rgb<u8>, c: &image::Rgb<u8>| p.0.iter().zip(c.0).map(|(a, b)| a.abs_diff(b) as i32).sum::<i32>();
    let (mut fill, mut knob, mut sx) = (0i32, 0i32, 0i64);
    for y in inner.y..inner.y + inner.h {
        for x in inner.x..inner.x + inner.w {
            let p = img.get_pixel(x as u32, y as u32);
            if cost(p, &track) < 60 { fill += 1 } else if cost(p, &track) > 120 { knob += 1; sx += x as i64 }
        }
    }
    let area = inner.w * inner.h;
    if fill * 100 < area * 40 || knob < area / 12 || knob * 3 > area * 2 { return None }
    let cx = sx as f32 / knob as f32;
    let at = (cx - r.x as f32) / r.w as f32;
    if at < 0.38 { Some(false) } else if at > 0.62 { Some(true) } else { None }
}

fn looks_disabled(img: &RgbImage, r: &Rect) -> bool {
    if r.h < 8 || r.h > 70 || r.w < 8 || r.x < 4 || r.y < 4 || r.x + r.w + 4 >= img.width() as i32 || r.y + r.h + 4 >= img.height() as i32 { return false }
    let (w, h) = (img.width() as i32, img.height() as i32);
    let diff = |p: &image::Rgb<u8>, c: &image::Rgb<u8>| p.0.iter().zip(c.0).map(|(a, b)| a.abs_diff(b) as i32).sum::<i32>();
    let ring = |cand: &Rect| -> image::Rgb<u8> {
        let mut n: HashMap<[u8; 3], u32> = HashMap::new();
        let mut add = |x: i32, y: i32| { if x >= 0 && y >= 0 && x < w && y < h { *n.entry(img.get_pixel(x as u32, y as u32).0).or_default() += 1 } };
        for x in cand.x..cand.x + cand.w { add(x, cand.y - 3); add(x, cand.y + cand.h + 2) }
        for y in cand.y..cand.y + cand.h { add(cand.x - 3, y); add(cand.x + cand.w + 2, y) }
        image::Rgb(n.into_iter().max_by_key(|(c, n)| (*n, *c)).map_or([0; 3], |(c, _)| c))
    };
    let check = |cand: &Rect| -> bool {
        let cand = clamp(*cand, w, h);
        if cand.w < 6 || cand.h < 6 { return false }
        let fill = common(img, &cand);
        let out = ring(&cand);
        if diff(&fill, &out) < 8 { return false }
        let (mut same, mut total) = (0i64, 0i64);
        for y in cand.y..cand.y + cand.h {
            for x in cand.x..cand.x + cand.w {
                let p = img.get_pixel(x as u32, y as u32);
                if diff(p, &fill) < 28 { same += 1 }
                total += 1;
            }
        }
        if same * 100 < total * 35 { return false }
        let (mut ink, mut any) = (0i32, false);
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                let d = diff(img.get_pixel(x as u32, y as u32), &fill);
                if d > 30 { any = true; ink = ink.max(d) }
            }
        }
        any && ink < 300
    };
    if check(r) { return true }
    let (px, py) = (((r.h as f32 * 0.9).round() as i32).max(4), ((r.h as f32 * 0.45).round() as i32).max(3));
    check(&Rect { x: r.x - px, y: r.y - py, w: r.w + 2 * px, h: r.h + 2 * py })
}

fn glyph_box(b: &Rect, t: &Text) -> bool {
    if !(inside(b, &t.at) && b.h <= t.at.h * 3 / 2 && b.w <= t.at.w) { return false }
    let square = b.w >= 10 && b.h >= 10 && b.w <= 64 && b.h <= 64 && (b.w - b.h).abs() * 4 <= b.w.max(b.h);
    if square && t.text.chars().count() <= 2 { return false }
    true
}

pub fn merge(icons: &[(Rect, f32)], texts: &[Text]) -> Vec<Element> {
    let mut used = vec![false; texts.len()];
    let glyph = |b: &Rect| texts.iter().any(|t| glyph_box(b, t));
    let holds = |b: &Rect| texts.iter().filter(|t| inside(&t.at, b)).count();
    let stacked = |b: &Rect| {
        let rows: Vec<&Rect> = texts.iter().map(|t| &t.at).filter(|t| inside(t, b)).collect();
        rows.iter().enumerate().any(|(i, a)| rows[i + 1..].iter().any(|o| (a.center().1 - o.center().1).abs() * 2 > a.h.min(o.h)))
    };
    let mut els: Vec<Element> = icons.iter().filter(|(b, _)| {
        if roomy(b) || glyph(b) || holds(b) >= 3 || stacked(b) { return false }
        let inner: Vec<&Rect> = texts.iter().map(|t| &t.at).filter(|t| inside(t, b)).collect();
        if !inner.is_empty() && b.w > 300 {
            let left = inner.iter().map(|t| t.x).min().unwrap_or(b.x);
            let right = inner.iter().map(|t| t.x + t.w).max().unwrap_or(b.x);
            if (right - left) * 6 < b.w { return false }
        }
        true
    }).map(|(b, sure)| {
        let mut sure = *sure;
        let label: Vec<&str> = texts.iter().enumerate().filter(|(_, t)| inside(&t.at, b))
            .map(|(i, t)| { used[i] = true; sure = sure.min(t.sure); t.text.as_str() }).collect();
        let iconish = b.w >= 10 && b.h >= 10 && b.w <= 60 && b.h <= 60 && (b.w - b.h).abs() * 4 <= b.w.max(b.h);
        let short = label.iter().map(|l| l.chars().count()).sum::<usize>() <= 2;
        let (kind, label) = if !label.is_empty() && !(iconish && short) { ("btn", label.join(" ")) } else if iconish { ("icon", String::new()) } else if b.w >= b.h * 3 { ("field", label.join(" ")) } else { ("icon", label.join(" ")) };
        Element { id: 0, kind: kind.into(), label, at: *b, sure, changed: false }
    }).collect();
    els.extend(icons.iter().filter(|(b, _)| roomy(b)).take(AREAS).map(|(b, sure)| Element { id: 0, kind: "area".into(), label: String::new(), at: *b, sure: *sure, changed: false }));
    els.extend(texts.iter().zip(&used).filter(|(_, u)| !**u)
        .map(|(t, _)| Element { id: 0, kind: "text".into(), label: t.text.clone(), at: t.at, sure: t.sure, changed: false }));
    order(&mut els);
    els
}

fn apart(img: &RgbImage, boxes: &[(Rect, f32)], texts: Vec<Text>, read: &dyn Fn(&RgbImage) -> Result<Vec<Text>>) -> Result<Vec<Text>> {
    let mut out = vec![];
    for t in texts {
        let mid = t.at.center().1;
        let cut = boxes.iter().map(|(b, _)| b).filter(|b| !roomy(b) && b.w >= b.h * 2 && b.h >= t.at.h && b.y < mid && b.y + b.h > mid && t.at.x + 12 < b.x && t.at.x + t.at.w > b.x + 12).min_by_key(|b| b.x);
        let Some(b) = cut else { out.push(t); continue };
        let end = (t.at.x + t.at.w + 4).min(b.x + b.w - 3).max(b.x + 16);
        let mut parts = vec![];
        for (from, to) in [(t.at.x - 4, b.x - 2), (b.x + 3, end)] {
            let r = clamp(Rect { x: from, y: t.at.y - 3, w: to - from, h: t.at.h + 6 }, img.width() as i32, img.height() as i32);
            if r.w < 8 || r.h < 8 { continue }
            let part = imageops::crop_imm(img, r.x as u32, r.y as u32, r.w as u32, r.h as u32).to_image();
            parts.extend(read(&part)?.into_iter().map(|p| Text { at: shifted(&p.at, (r.x, r.y)), ..p }));
        }
        if parts.is_empty() { out.push(t) } else { out.append(&mut parts) }
    }
    Ok(out)
}

fn order(els: &mut [Element]) { els.sort_by_key(|e| (e.at.y / 12, e.at.x)) }

const TILE: u32 = 32;

pub fn tiles(img: &RgbImage) -> Vec<u64> {
    let (tw, th) = (img.width().div_ceil(TILE), img.height().div_ceil(TILE));
    let mut h = vec![0xcbf29ce484222325u64; (tw * th) as usize];
    for (y, row) in img.as_raw().chunks_exact(img.width().max(1) as usize * 3).enumerate() {
        let at = y / TILE as usize * tw as usize;
        for (t, part) in h[at..].iter_mut().zip(row.chunks(TILE as usize * 3)) { *t = mix(*t, part) }
    }
    h
}

fn mix(h: u64, bytes: &[u8]) -> u64 {
    let step = |h: u64, b: u64| { let m = (h ^ b) as u128 * 0x9e3779b97f4a7c15; (m >> 64) as u64 ^ m as u64 };
    let words = bytes.chunks_exact(8);
    let rest = words.remainder().iter().fold(1, |a, b| a << 8 | *b as u64);
    step(words.fold(h, |h, w| step(h, u64::from_le_bytes(w.try_into().unwrap()))), rest)
}

fn meets(a: &Rect, b: &Rect) -> bool { a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h }

fn join(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
}

fn opens(img: &RgbImage, r: &Rect) -> bool {
    if r.w < 40 || !(14..=140).contains(&r.h) || r.x < 0 || r.y < 0 || r.x + r.w > img.width() as i32 || r.y + r.h > img.height() as i32 { return false }
    let unit = (r.h as f32 / 34.0).clamp(0.6, 3.0);
    let margin = (r.h as f32 * 1.15).round() as i32;
    let bw = (r.h as f32 * 1.05).round() as i32;
    let l = r.x + r.w - margin;
    let t = r.y + (r.h as f32 * 0.12).round() as i32;
    let band = Rect { x: l.max(r.x), y: t, w: bw.min(r.x + r.w - l.max(r.x)), h: (r.h as f32 * 0.76).round() as i32 };
    if band.w < 8 || band.h < 6 { return false }
    let bg = common(img, &band);
    let ink = |x: i32, y: i32| img.get_pixel(x as u32, y as u32).0.iter().zip(bg.0).map(|(a, b)| a.abs_diff(b) as i32).sum::<i32>() > 150;
    let column = |x: i32| (band.y..band.y + band.h).any(|y| ink(x, y));
    let Some(right) = (band.x..band.x + band.w).rev().find(|x| column(*x)) else { return false };
    let left = (band.x..=right).rev().take_while(|x| column(*x)).last().unwrap_or(right);
    let w = right - left + 1;
    let gap = (unit * 6.0).round() as i32;
    if !((unit * 6.0).round() as i32..=(unit * 16.0).round() as i32).contains(&w) || left - gap < band.x || (left - gap..left).any(column) { return false }
    let rows: Vec<(i32, i32, i32)> = (band.y..band.y + band.h).filter_map(|y| { let a = (left..=right).find(|x| ink(*x, y))?; Some((y, a, (left..=right).rev().find(|x| ink(*x, y))?)) }).collect();
    let (Some(top), Some(low)) = (rows.first(), rows.last()) else { return false };
    let (h, mid) = (low.0 - top.0 + 1, (left + right) / 2);
    let hmin = (unit * 3.0).floor() as i32;
    let hmax = (unit * 11.0).ceil() as i32;
    (hmin..=hmax).contains(&h) && rows.len() as i32 == h && h <= w && (top.2 - top.1 + 1) * 5 >= w * 3 && (low.2 - low.1 + 1) * 2 <= w && ((low.1 + low.2) / 2 - mid).abs() <= 1
        && ((top.0 + low.0) / 2 - (r.y + r.h / 2)).abs() <= ((r.h as f32 * 0.15).ceil() as i32) && rows.windows(2).all(|p| p[1].1 + 1 >= p[0].1 && p[1].2 <= p[0].2 + 1)
}

fn ticked(img: &RgbImage, r: &Rect) -> Option<bool> {
    let square = (10..=80).contains(&r.w) && (r.w - r.h).abs() * 6 <= r.w.max(r.h) && r.x > 2 && r.y > 2 && r.x + r.w + 2 < img.width() as i32 && r.y + r.h + 2 < img.height() as i32;
    if !square { return None }
    let pad = ((r.w.min(r.h) as f32 * 0.14).round() as i32).clamp(2, 10);
    let out = img.get_pixel((r.x - 2).max(0) as u32, (r.y - 2).max(0) as u32).0;
    let ink = |x: i32, y: i32| img.get_pixel(x as u32, y as u32).0.iter().zip(out).map(|(a, b)| a.abs_diff(b) as i32).sum::<i32>() > 60;
    let side = |f: &dyn Fn(i32) -> (i32, i32), n: i32| (pad..n - pad).all(|i| { let (x, y) = f(i); ink(x, y) });
    let framed = side(&|i| (r.x + i, r.y), r.w) && side(&|i| (r.x + i, r.y + r.h - 1), r.w) && side(&|i| (r.x, r.y + i), r.h) && side(&|i| (r.x + r.w - 1, r.y + i), r.h);
    let (ix, iy, iw, ih) = (r.x + pad, r.y + pad, r.w - 2 * pad, r.h - 2 * pad);
    if iw < 2 || ih < 2 { return None }
    let inner: Vec<bool> = (iy..iy + ih).flat_map(|y| (ix..ix + iw).map(move |x| (x, y))).map(|(x, y)| ink(x, y)).collect();
    framed.then(|| inner.iter().filter(|i| **i).count() * 3 > inner.len() * 2)
}

fn option(img: &RgbImage, t: &Rect) -> Option<(Rect, bool)> {
    if !(10..=80).contains(&t.h) { return None }
    let s = t.h.clamp(12, 48);
    [s * 2 / 3, s / 2, s * 5 / 6].into_iter().find_map(|half| beside(img, t, half))
}

fn beside(img: &RgbImage, t: &Rect, half: i32) -> Option<(Rect, bool)> {
    let reach = (half * 5 / 2).max(24);
    let band = clamp(Rect { x: t.x - reach, y: t.y + t.h / 2 - half, w: reach + t.w.min(half * 4), h: half * 2 }, img.width() as i32, img.height() as i32);
    if band.w < 12 || band.h < 10 { return None }
    let bg = common(img, &band);
    let far = |x: i32, y: i32| away(img.get_pixel(x as u32, y as u32), &bg);
    let rows = |x: i32| (band.y..band.y + band.h).filter(|y| far(x, *y) > 40).collect::<Vec<_>>();
    let mut runs: Vec<(i32, i32)> = vec![];
    for x in (band.x..band.x + band.w).filter(|x| !rows(*x).is_empty()) {
        match runs.last_mut() { Some((_, end)) if x - *end < 2 => *end = x, _ => runs.push((x, x)) }
    }
    runs.windows(2).enumerate().filter(|(i, w)| w[1].0 - w[0].1 > 3 && w[1].0 >= t.x && w[1].0 - w[0].1 <= t.h && (*i == 0 || w[0].0 - runs[i - 1].1 > 3)).find_map(|(_, w)| {
        let (x, end) = w[0];
        let ys: Vec<i32> = (x..=end).flat_map(rows).collect();
        let (y, w) = (*ys.iter().min()?, end - x + 1);
        let h = ys.iter().max()? - y + 1;
        let small = ((t.h as f32 * 0.75).round() as i32).clamp(10, 34);
        if !(small..=(small * 5 / 3).max(20)).contains(&w) || (w - h).abs() * 4 > w.max(h) || y == band.y || y + h == band.y + band.h { return None }
        let edge = |x: i32, y: i32| far(x, y) > 40;
        let sides = (-1..=1).all(|i| edge(x + w / 2 + i, y) && edge(x + w / 2 + i, y + h - 1) && edge(x, y + h / 2 + i) && edge(end, y + h / 2 + i));
        if !sides { return None }
        let core: Vec<&image::Rgb<u8>> = (y + h / 4..y + h - h / 4).flat_map(|y| (x + w / 4..end + 1 - w / 4).map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x as u32, y as u32)).collect();
        let fill = common(img, &Rect { x: x + 3, y: y + 3, w: w - 6, h: h - 6 });
        let shape = Rect { x, y, w, h };
        let rim: Vec<&image::Rgb<u8>> = (-2..=2).flat_map(|i| [(x + w / 2 + i, y + 2), (x + w / 2 + i, y + h - 3), (x + 2, y + h / 2 + i), (end - 2, y + h / 2 + i)]).map(|(x, y)| img.get_pixel(x as u32, y as u32)).collect();
        let paint = rim.iter().max_by_key(|a| rim.iter().filter(|b| away(a, b) < 100).count())?;
        let clean = rim.iter().filter(|c| away(c, paint) < 100).count() * 10 > rim.len() * 8;
        let marks = core.iter().filter(|c| away(c, paint) > 150).count() * 10;
        if core.iter().all(|c| away(c, &fill) < 100) { return (away(&fill, &bg) < 150).then_some((shape, false)) }
        (marks > core.len() && clean).then_some((shape, true))
    })
}

fn options(img: &RgbImage, els: &mut Vec<Element>) {
    let mut found = vec![];
    for e in els.iter_mut().filter(|e| ["text", "btn"].contains(&e.kind.as_str())) {
        let Some((at, on)) = option(img, &e.at) else { continue };
        let end = at.x + at.w + 3;
        if e.at.x < end {
            let rest = e.label.trim_start_matches(['O', '0', 'o', 'Q', '○', '◯', '●', '◎', '□', '☐', '☑', '口', '回']).trim_start();
            if rest.chars().next().is_some_and(char::is_uppercase) { e.label = rest.into() }
            (e.at.w, e.at.x) = (e.at.x + e.at.w - end, end);
        }
        e.kind = "text".into();
        found.push(Element { id: 0, kind: "checkbox".into(), label: if on { "on" } else { "off" }.into(), at, sure: 1.0, changed: false });
    }
    els.retain(|e| !["icon", "checkbox"].contains(&e.kind.as_str()) || !found.iter().any(|f| iou(&f.at, &e.at) > 0.4));
    els.extend(found);
    order(els);
}

fn edged(img: &RgbImage, r: &Rect) -> bool {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let across = (r.x..r.x + r.w).step_by(8).flat_map(|x| [((x, r.y - 2), (x, r.y + 2)), ((x, r.y + r.h + 1), (x, r.y + r.h - 3))]);
    let down = (r.y..r.y + r.h).step_by(8).flat_map(|y| [((r.x - 2, y), (r.x + 2, y)), ((r.x + r.w + 1, y), (r.x + r.w - 3, y))]);
    let (mut all, mut cut) = (0, 0);
    for ((ox, oy), (ix, iy)) in across.chain(down) {
        if [ox, ix].iter().any(|x| *x < 0 || *x >= w) || [oy, iy].iter().any(|y| *y < 0 || *y >= h) { continue }
        all += 1;
        cut += (img.get_pixel(ox as u32, oy as u32) != img.get_pixel(ix as u32, iy as u32)) as i32;
    }
    all > 0 && cut * 10 >= all * 7
}

fn around(e: &Element, r: &Rect) -> bool { e.kind == "area" && r.x > e.at.x && r.y > e.at.y && r.x + r.w < e.at.x + e.at.w && r.y + r.h < e.at.y + e.at.h }

fn clamp(r: Rect, w: i32, h: i32) -> Rect {
    let (x, y) = (r.x.clamp(0, w), r.y.clamp(0, h));
    Rect { x, y, w: (r.x + r.w).clamp(x, w) - x, h: (r.y + r.h).clamp(y, h) - y }
}

fn dirty(old: &[u64], new: &[u64], across: i32) -> Vec<Rect> {
    let t = TILE as i32;
    old.iter().zip(new).enumerate().filter(|(_, (a, b))| a != b)
        .map(|(i, _)| Rect { x: i as i32 % across * t, y: i as i32 / across * t, w: t, h: t }).collect()
}

fn shifted(r: &Rect, d: (i32, i32)) -> Rect { Rect { x: r.x + d.0, y: r.y + d.1, ..*r } }

fn reread(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let caret = |long: &str, short: &str| !short.is_empty() && ['l', 'i', '|'].iter().any(|c| long.strip_prefix(*c) == Some(short) || long.strip_suffix(*c) == Some(short));
    a == b || caret(&a, &b) || caret(&b, &a)
}

pub fn track(old: &[Element], new: &mut [Element], next: &mut u32) {
    let mut taken = vec![false; old.len()];
    let same = |a: &Element, b: &Element| a.kind == b.kind && a.label == b.label;
    let mut best = |new: &mut [Element], fits: &dyn Fn(&Element, &Element) -> Option<f32>| {
        for n in new.iter_mut().filter(|n| n.id == 0) {
            let hit = old.iter().enumerate().filter(|(i, _)| !taken[*i]).filter_map(|(i, o)| fits(o, n).map(|s| (i, s))).max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, _)) = hit { taken[i] = true; n.id = old[i].id; }
        }
    };
    let near = |o: &Element, n: &Element, d: (i32, i32), least: f32| Some(iou(&shifted(&o.at, d), &n.at)).filter(|s| same(o, n) && *s > least);
    best(new, &|o, n| near(o, n, (0, 0), 0.7));
    let once = |v: &[Element], e: &Element| v.iter().filter(|x| same(x, e)).count() == 1;
    let copy = new.to_vec();
    let lone = |o: &Element, n: &Element| !n.label.is_empty() && same(o, n) && once(old, o) && once(&copy, n);
    let mut moves: HashMap<(i32, i32), usize> = HashMap::new();
    for n in copy.iter().filter(|n| n.id == 0) { for o in old.iter().filter(|o| lone(o, n)) { *moves.entry((n.at.x - o.at.x, n.at.y - o.at.y)).or_default() += 1 } }
    best(new, &|o, n| lone(o, n).then_some(1.0));
    if let Some((d, _)) = moves.into_iter().filter(|(_, n)| *n > 1).max_by_key(|(_, n)| *n) { best(new, &|o, n| near(o, n, d, 0.6)) }
    best(new, &|o, n| Some(iou(&o.at, &n.at)).filter(|s| o.kind == n.kind && reread(&o.label, &n.label) && *s > 0.9));
    let box_of = |o: &Element, n: &Element| o.kind == "dropdown" && n.kind == "dropdown" || o.kind == "field" && ["field", "btn"].contains(&n.kind.as_str());
    best(new, &|o, n| Some(iou(&o.at, &n.at)).filter(|s| box_of(o, n) && *s > 0.9));
    for n in new.iter_mut().filter(|n| n.kind == "btn") { if old.iter().any(|o| o.id == n.id && o.kind == "field") { n.kind = "field".into() } }
    for n in new.iter_mut().filter(|n| n.id == 0) { n.id = *next; *next += 1; }
}

fn print(img: &RgbImage, r: &Rect) -> u64 {
    let r = clamp(*r, img.width() as i32, img.height() as i32);
    let mut h = 0xcbf29ce484222325u64;
    for y in r.y..r.y + r.h { let at = (y as usize * img.width() as usize + r.x as usize) * 3; h = mix(h, &img.as_raw()[at..at + r.w as usize * 3]) }
    h
}

pub struct Blobs;

fn common(img: &RgbImage, r: &Rect) -> image::Rgb<u8> {
    let mut n: HashMap<[u8; 3], u32> = HashMap::new();
    let step = ((r.w * r.h / 4000) as f32).sqrt().max(1.0) as usize;
    for y in (r.y..r.y + r.h).step_by(step) { for x in (r.x..r.x + r.w).step_by(step) { *n.entry(img.get_pixel(x as u32, y as u32).0).or_default() += 1 } }
    image::Rgb(n.into_iter().max_by_key(|(c, n)| (*n, *c)).map_or([0; 3], |(c, _)| c))
}

const SHADOW: i32 = 18;

fn away(a: &image::Rgb<u8>, b: &image::Rgb<u8>) -> i32 { a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b) as i32).sum() }

pub fn spans(img: &RgbImage, r: Rect) -> Vec<Rect> {
    let bg = common(img, &r);
    let ink = |x: i32, y: i32| away(img.get_pixel(x as u32, y as u32), &bg) > 90;
    let rows: Vec<i32> = (r.y..r.y + r.h).filter(|y| { let n = (r.x..r.x + r.w).filter(|x| ink(*x, *y)).count() as i32; n > 0 && n * 10 < r.w * 9 }).collect();
    let (Some(top), Some(low)) = (rows.first(), rows.last()) else { return vec![r] };
    let wide = (low - top).max(10);
    let inked = |x: i32| rows.iter().any(|y| ink(x, *y));
    let mut runs: Vec<(i32, i32)> = vec![];
    for x in (r.x..r.x + r.w).filter(|x| inked(*x)) {
        match runs.last_mut() { Some(l) if x - l.1 <= wide => l.1 = x, _ => runs.push((x, x)) }
    }
    if runs.len() < 2 { return vec![r] }
    runs.into_iter().map(|(a, b)| { let x = (a - 4).max(r.x); Rect { x, w: (b + 5).min(r.x + r.w) - x, ..r } }).collect()
}

fn shapes(img: &RgbImage, r: &Rect, bg: image::Rgb<u8>) -> Vec<Rect> {
    fn root(up: &mut [usize], mut i: usize) -> usize { while up[i] != i { up[i] = up[up[i]]; i = up[i] } i }
    let w = r.w as usize;
    let (mut runs, mut up, mut above): (Vec<(usize, usize, usize)>, Vec<usize>, std::ops::Range<usize>) = (vec![], vec![], 0..0);
    let mut ink = vec![0u8; w];
    for y in 0..r.h as usize {
        let at = ((r.y as usize + y) * img.width() as usize + r.x as usize) * 3;
        for (i, p) in ink.iter_mut().zip(img.as_raw()[at..at + w * 3].chunks_exact(3)) { *i = (p[0].abs_diff(bg[0]) as i32 + p[1].abs_diff(bg[1]) as i32 + p[2].abs_diff(bg[2]) as i32 > SHADOW) as u8 }
        let (first, mut x, mut near) = (runs.len(), 0, above.start);
        let same = |mut x: usize, v: u8| {
            while x + 32 <= w && ink[x..x + 32].iter().fold(0, |a, i| a | (i ^ v)) == 0 { x += 32 }
            while x < w && ink[x] == v { x += 1 }
            x
        };
        loop {
            x = same(x, 0);
            if x == w { break }
            let (from, me) = (x, runs.len());
            x = same(x, 1);
            runs.push((from, x - 1, y));
            up.push(me);
            while near < above.end && runs[near].1 + 1 < from { near += 1 }
            for n in (near..above.end).take_while(|n| runs[*n].0 <= x) {
                let (a, b) = (root(&mut up, n), root(&mut up, me));
                up[a.max(b)] = a.min(b);
            }
        }
        above = first..runs.len();
    }
    let mut boxes: Vec<(usize, usize, usize, usize)> = runs.iter().map(|(a, b, y)| (*a, *y, *b, *y)).collect();
    for i in 0..runs.len() {
        let (top, b) = (root(&mut up, i), boxes[i]);
        let t = &mut boxes[top];
        *t = (t.0.min(b.0), t.1.min(b.1), t.2.max(b.2), t.3.max(b.3));
    }
    boxes.into_iter().enumerate().filter(|(i, (x0, y0, x1, y1))| up[*i] == *i && x1 - x0 >= 8 && y1 - y0 >= 8)
        .map(|(_, (x0, y0, x1, y1))| Rect { x: r.x + x0 as i32, y: r.y + y0 as i32, w: (x1 - x0 + 1) as i32, h: (y1 - y0 + 1) as i32 }).collect()
}

fn rounded(img: &RgbImage, r: &Rect, s: &Rect, around: image::Rgb<u8>) -> bool {
    [(r.x, r.y), (r.x + r.w - 1, r.y), (r.x, r.y + r.h - 1), (r.x + r.w - 1, r.y + r.h - 1)].into_iter()
        .any(|(x, y)| x >= s.x && y >= s.y && x < s.x + s.w && y < s.y + s.h && s.w * 2 < r.w && s.h * 2 < r.h && *img.get_pixel(x as u32, y as u32) == around)
}

impl Detector for Blobs {
    fn detect(&self, img: &RgbImage) -> Result<Vec<(Rect, f32)>> {
        let whole = Rect { x: 0, y: 0, w: img.width() as i32, h: img.height() as i32 };
        let (mut todo, mut out) = (vec![(whole, 0, None)], vec![]);
        while let Some((r, deep, around)) = todo.pop() {
            let bg = common(img, &r);
            for s in shapes(img, &r, bg) {
                if around.is_some_and(|c| rounded(img, &r, &s, c)) { continue }
                let large = s.h > 72 || s.w > 400 || s.w * s.h * 10 > whole.w * whole.h;
                if !large || deep == 5 { out.push((s, 0.3)); continue }
                let inner = Rect { x: s.x + 2, y: s.y + 2, w: s.w - 4, h: s.h - 4 };
                if !roomy(&s) || s.w >= 100 && (s.w + 4 < whole.w || s.h + 4 < whole.h) { out.push((s, 0.3)) }
                todo.push((inner, deep + 1, Some(bg)));
            }
        }
        Ok(nms(out, 0.6))
    }
}

const FULL_EVERY: u32 = 12;
const CARET: usize = 2;
const KEEP: usize = 8;

struct Memory { size: (u32, u32), tiles: Vec<u64>, els: Vec<Element>, prints: HashMap<u32, u64>, next: u32, partial: u32, used: u64 }


pub struct Engine { pub det: Box<dyn Detector>, pub ocr: Option<Box<dyn Ocr>>, cache: HashMap<String, Memory>, clock: u64 }

pub struct Seen { pub els: Vec<Element>, pub changed: bool }

impl Engine {
    pub fn new(det: Box<dyn Detector>, ocr: Option<Box<dyn Ocr>>) -> Self { Engine { det, ocr, cache: HashMap::new(), clock: 0 } }

    fn read(&self, img: &RgbImage) -> Result<Vec<Element>> {
        let seen = || {
            let (boxes, lines) = std::thread::scope(|s| { let boxes = s.spawn(|| self.det.detect(img)); let lines = self.ocr.as_ref().map(|o| o.read(img)); (boxes.join().unwrap(), lines) });
            let mut boxes = boxes?;
            let mut found_switches = vec![];
            boxes.retain(|(b, _)| match switch_state(img, b) {
                Some(on) => { found_switches.push(Element { id: 0, kind: "checkbox".into(), label: if on { "on" } else { "off" }.into(), at: *b, sure: 1.0, changed: false }); false }
                None => true,
            });
            let texts = match (&self.ocr, lines) { (Some(o), Some(lines)) => apart(img, &boxes, lines?, &|i| o.read(i))?, _ => vec![] };
            let mut els = merge(&boxes, &texts);
            els.extend(found_switches);
            for e in els.iter_mut().filter(|e| e.kind != "area" && opens(img, &e.at)) {
                e.kind = "dropdown".into();
                e.label = e.label.split(' ').filter(|w| !["v", "V"].contains(w)).collect::<Vec<_>>().join(" ");
            }
            for e in els.iter_mut().filter(|e| e.kind == "icon") { if let Some(on) = ticked(img, &e.at) { (e.kind, e.label) = ("checkbox".into(), if on { "on" } else { "off" }.into()) } }
            options(img, &mut els);
            for e in els.iter_mut().filter(|e| ["text", "btn", "field"].contains(&e.kind.as_str()) && !e.label.is_empty()) {
                if looks_disabled(img, &e.at) { e.kind = "greyed".into() }
            }
            Ok(els)
        };
        seen().map_err(|e: anyhow::Error| if format!("{e:#}").contains("Failed to allocate memory") {
            anyhow::anyhow!("the screen cannot be read: the graphics card is out of memory. A smaller model or closing apps frees some; trying again does not")
        } else { e })
    }

    fn region(&self, m: &Memory, now: &[u64], img: &RgbImage) -> Option<Rect> {
        if m.size != img.dimensions() || m.partial >= FULL_EVERY { return None }
        let (w, h) = (img.width() as i32, img.height() as i32);
        let mut area = dirty(&m.tiles, now, img.width().div_ceil(TILE) as i32).into_iter().reduce(join)?;
        loop {
            let wider = m.els.iter().filter(|e| !around(e, &area) && meets(&e.at, &area)).fold(area, |a, e| join(a, Rect { x: e.at.x - 4, y: e.at.y - 4, w: e.at.w + 8, h: e.at.h + 8 }));
            let wider = clamp(wider, w, h);
            if wider == area { break }
            area = wider;
        }
        (area.w * area.h * 5 < w * h * 2).then_some(area)
    }

    pub fn moving(&self, win: &str, last: Option<&RgbImage>, img: &RgbImage) -> bool {
        let now = tiles(img);
        let was = match (last, self.cache.get(win)) {
            (Some(l), _) if l.dimensions() == img.dimensions() => tiles(l),
            (None, Some(m)) if m.size == img.dimensions() => m.tiles.clone(),
            (None, None) => return false,
            _ => return true,
        };
        let off = was.iter().zip(&now).filter(|(a, b)| a != b).count();
        off * 4 > now.len()
    }

    pub fn blinked(&self, win: &str, img: &RgbImage) -> Option<Seen> {
        let m = self.cache.get(win).filter(|m| m.size == img.dimensions())?;
        let off = m.tiles.iter().zip(tiles(img)).filter(|(a, b)| *a != b).count();
        (off <= CARET).then(|| Seen { els: m.els.iter().map(|e| Element { changed: false, ..e.clone() }).collect(), changed: false })
    }

    pub fn see(&mut self, win: &str, img: &RgbImage) -> Result<Seen> {
        let now = tiles(img);
        self.clock += 1;
        if let Some(m) = self.cache.get_mut(win) && m.size == img.dimensions() && m.tiles == now {
            m.used = self.clock;
            m.els.iter_mut().for_each(|e| e.changed = false);
            return Ok(Seen { els: m.els.clone(), changed: false });
        }
        let old = self.cache.get(win);
        let area = old.and_then(|m| self.region(m, &now, img));
        let mut els = match (area, old) {
            (Some(a), Some(m)) => {
                let part = imageops::crop_imm(img, a.x as u32, a.y as u32, a.w as u32, a.h as u32).to_image();
                let mut els: Vec<Element> = m.els.iter().filter(|e| !meets(&e.at, &a) || around(e, &a)).map(|e| Element { id: 0, changed: false, ..e.clone() }).collect();
                els.extend(self.read(&part)?.into_iter().map(|e| Element { at: shifted(&e.at, (a.x, a.y)), ..e }));
                for e in m.els.iter().filter(|e| e.kind == "area" && meets(&e.at, &a) && !around(e, &a)) {
                    if edged(img, &e.at) && !els.iter().any(|n| iou(&n.at, &e.at) > 0.7) { els.push(Element { id: 0, changed: false, ..e.clone() }) }
                }
                order(&mut els);
                els
            }
            _ => self.read(img)?,
        };
        let mut next = old.map_or(1, |m| m.next);
        track(old.map_or(&[], |m| &m.els), &mut els, &mut next);
        let mut prints = HashMap::new();
        for e in &mut els {
            let p = print(img, &e.at);
            e.changed = old.is_some_and(|m| {
                let (was, before) = (m.prints.get(&e.id), m.els.iter().find(|o| o.id == e.id));
                was != Some(&p) && before.is_none_or(|b| was != Some(&print(img, &b.at)))
            });
            prints.insert(e.id, p);
        }
        let partial = if area.is_some() { old.map_or(0, |m| m.partial) + 1 } else { 0 };
        self.cache.insert(win.into(), Memory { size: img.dimensions(), tiles: now, els: els.clone(), prints, next, partial, used: self.clock });
        if self.cache.len() > KEEP && let Some(k) = self.cache.iter().min_by_key(|(_, m)| m.used).map(|(k, _)| k.clone()) { self.cache.remove(&k); }
        Ok(Seen { els, changed: true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn rect(img: &mut RgbImage, r: Rect, c: Rgb<u8>, fill: bool) {
        let (w, h) = (img.width() as i32, img.height() as i32);
        for y in r.y.max(0)..(r.y + r.h).min(h) {
            for x in r.x.max(0)..(r.x + r.w).min(w) {
                if fill || x - r.x < 2 || y - r.y < 2 || r.x + r.w - x <= 2 || r.y + r.h - y <= 2 { img.put_pixel(x as u32, y as u32, c) }
            }
        }
    }

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect { Rect { x, y, w, h } }

    fn dialog() -> RgbImage {
        let mut img = RgbImage::from_pixel(400, 200, Rgb([240, 240, 240]));
        rect(&mut img, r(20, 140, 100, 30), Rgb([60, 120, 220]), true);
        rect(&mut img, r(280, 140, 100, 30), Rgb([200, 200, 200]), true);
        rect(&mut img, r(20, 20, 24, 24), Rgb([30, 30, 30]), true);
        img
    }

    #[test]
    fn shapes_are_the_joined_pixels_in_reading_order() {
        let (w, h) = (90, 70);
        for seed in 1..40u64 {
            let mut n = seed;
            let mut dice = |of: u64| { n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (n >> 33) % of };
            let mut img = RgbImage::from_pixel(w, h, Rgb([240; 3]));
            for _ in 0..w * h * (30 + seed as u32) / 100 { img.put_pixel(dice(w as u64) as u32, dice(h as u64) as u32, Rgb([20; 3])) }
            let area = r(3, 2, w as i32 - 7, h as i32 - 5);
            let dark = |x: i32, y: i32| x >= area.x && y >= area.y && x < area.x + area.w && y < area.y + area.h && img.get_pixel(x as u32, y as u32).0[0] == 20;
            let (mut seen, mut want) = (std::collections::HashSet::new(), vec![]);
            for y in area.y..area.y + area.h { for x in area.x..area.x + area.w {
                if !dark(x, y) || !seen.insert((x, y)) { continue }
                let (mut all, mut todo) = (vec![(x, y)], vec![(x, y)]);
                while let Some((x, y)) = todo.pop() { for dx in -1..=1 { for dy in -1..=1 { let p = (x + dx, y + dy); if dark(p.0, p.1) && seen.insert(p) { all.push(p); todo.push(p) } } } }
                let (xs, ys) = (all.iter().map(|p| p.0), all.iter().map(|p| p.1));
                let (l, t) = (xs.clone().min().unwrap(), ys.clone().min().unwrap());
                let b = r(l, t, xs.max().unwrap() - l + 1, ys.max().unwrap() - t + 1);
                if b.w > 8 && b.h > 8 { want.push(b) }
            } }
            assert_eq!(shapes(&img, &area, Rgb([240; 3])), want, "seed {seed}");
        }
    }

    #[test]
    fn a_field_stays_itself_when_it_is_filled_and_emptied() {
        let e = |kind: &str, label: &str| Element { id: 0, kind: kind.into(), label: label.into(), at: r(100, 100, 240, 36), sure: 1.0, changed: false };
        let (mut a, mut next) = (vec![e("field", "")], 1);
        track(&[], &mut a, &mut next);
        for label in ["Harbor", "Harbor Cafe", ""] {
            let mut b = vec![e(if label.is_empty() { "field" } else { "btn" }, label)];
            track(&a, &mut b, &mut next);
            assert_eq!((b[0].id, b[0].kind.as_str()), (a[0].id, "field"), "{label}");
            a = b;
        }
    }

    #[test]
    fn a_soft_shadow_does_not_join_two_fields() {
        let mut img = RgbImage::from_pixel(400, 120, Rgb([246, 245, 244]));
        for y in [10, 48] {
            rect(&mut img, r(130, y, 240, 33), Rgb([255; 3]), true);
            rect(&mut img, r(130, y, 240, 33), Rgb([205, 199, 194]), false);
            rect(&mut img, r(132, y + 33, 236, 5), Rgb([242, 241, 240]), true);
        }
        assert_eq!(Blobs.detect(&img).unwrap().into_iter().map(|b| b.0).collect::<Vec<_>>(), [r(130, 10, 240, 33), r(130, 48, 240, 33)]);
    }

    #[test]
    fn a_wide_gap_parts_a_line_and_a_space_does_not() {
        let mut img = RgbImage::from_pixel(300, 30, Rgb([240; 3]));
        for x in [10, 26, 62, 110] { rect(&mut img, r(x, 8, 10, 12), Rgb([40; 3]), true) }
        rect(&mut img, r(0, 22, 300, 2), Rgb([120; 3]), true);
        let got = spans(&img, r(4, 4, 130, 20));
        assert_eq!(got.iter().map(|s| (s.x, s.w)).collect::<Vec<_>>(), [(6, 34), (58, 18), (106, 18)]);
        assert_eq!(spans(&img, r(4, 4, 40, 20)), [r(4, 4, 40, 20)]);
    }

    #[test]
    fn rows_in_one_box_stay_apart_and_a_row_does_not() {
        let t = |x, y, text: &str| Text { at: r(x, y, 60, 20), text: text.into(), sure: 1.0 };
        let kinds = |texts: &[Text]| merge(&[(r(40, 60, 160, 49), 0.3)], texts).into_iter().map(|e| (e.kind, e.label)).collect::<Vec<_>>();
        assert_eq!(kinds(&[t(50, 62, "Backup"), t(50, 86, "New site")]), [("text".into(), "Backup".into()), ("text".into(), "New site".into())]);
        assert_eq!(kinds(&[t(50, 72, "Save"), t(115, 75, "as")]), [("btn".into(), "Save as".to_string())]);
    }

    #[test]
    fn a_choice_beside_its_text_says_if_it_is_on() {
        let mut img = RgbImage::from_pixel(300, 120, Rgb([246, 245, 244]));
        for (y, on) in [(20, true), (50, false)] {
            for a in -8i32..=8 { for b in -8i32..=8 {
                let d = a * a + b * b;
                let c = if d > 68 { continue } else if on && d > 12 { [53, 132, 228] } else if !on && d > 50 { [190, 185, 180] } else { [255, 255, 255] };
                img.put_pixel((30 + a) as u32, (y + b) as u32, Rgb(c));
            } }
            for i in 0..5 { rect(&mut img, r(46 + i * 12, y - 6, 8, 12), Rgb([30, 30, 30]), false) }
        }
        rect(&mut img, r(22, 84, 16, 14), Rgb([90, 150, 220]), true);
        for i in 0..5 { rect(&mut img, r(46 + i * 12, 84, 8, 12), Rgb([30, 30, 30]), false) }
        assert_eq!([20, 50, 90].map(|y| option(&img, &r(46, y - 10, 60, 20)).map(|o| o.1)), [Some(true), Some(false), None]);
        let mut els = vec![Element { id: 0, kind: "btn".into(), label: "O Do not save".into(), at: r(20, 40, 86, 20), sure: 1.0, changed: false }];
        options(&img, &mut els);
        assert_eq!(els.iter().map(|e| (e.kind.as_str(), e.label.as_str())).collect::<Vec<_>>(), [("checkbox", "off"), ("text", "Do not save")]);
    }

    #[test]
    fn a_small_frame_is_a_checkbox_and_says_its_state() {
        let mut img = RgbImage::from_pixel(120, 40, Rgb([255; 3]));
        rect(&mut img, r(10, 10, 14, 14), Rgb([110; 3]), false);
        rect(&mut img, r(40, 10, 14, 14), Rgb([0, 100, 220]), true);
        for i in 0..14 { img.put_pixel(70 + i, 10 + i, Rgb([0; 3])); img.put_pixel(83 - i, 10 + i, Rgb([0; 3])) }
        assert_eq!([10, 40, 70].map(|x| ticked(&img, &r(x, 10, 14, 14))), [Some(false), Some(true), None]);
    }

    #[test]
    fn a_label_and_its_field_are_read_apart() {
        let img = RgbImage::from_pixel(400, 100, Rgb([255; 3]));
        let field = r(100, 30, 200, 36);
        let one = |at, text: &str| Text { at, text: text.into(), sure: 1.0 };
        let read = |i: &RgbImage| Ok(vec![one(r(4, 4, 40, 16), if i.width() < 95 { "Merchant" } else { "Harbor Cafe" })]);
        let got = apart(&img, &[(field, 0.3)], vec![one(r(12, 38, 190, 20), "MerchantHarbor Cafel"), one(r(120, 40, 60, 16), "inside")], &read).unwrap();
        assert_eq!(got.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["Merchant", "Harbor Cafe", "inside"]);
        assert!(inside(&got[1].at, &field) && !inside(&got[0].at, &field));
    }

    #[test]
    fn a_box_with_an_arrow_is_a_dropdown() {
        let at = r(20, 20, 120, 40);
        let draw = |arrow: &[(i32, i32)]| {
            let mut img = RgbImage::from_pixel(200, 80, Rgb([255; 3]));
            rect(&mut img, at, Rgb([90; 3]), false);
            rect(&mut img, r(30, 34, 40, 12), Rgb([0; 3]), true);
            for (x, y) in arrow { for d in 0..2 { img.put_pixel((122 + x) as u32, (37 + y + d) as u32, Rgb([0; 3])) } }
            opens(&img, &at)
        };
        let down: Vec<(i32, i32)> = (0..5).flat_map(|i| [(i, i), (9 - i, i)]).collect();
        let up: Vec<(i32, i32)> = down.iter().map(|(x, y)| (*x, 4 - y)).collect();
        let cross: Vec<(i32, i32)> = (0..10).flat_map(|i| [(i, i - 2), (9 - i, i - 2)]).collect();
        assert!(draw(&down));
        let seen = [[255, 128, 223, 255, 255, 255, 223, 159, 255], [128, 0, 32, 223, 255, 223, 64, 0, 159], [223, 32, 0, 32, 223, 64, 0, 32, 255], [255, 223, 32, 0, 32, 0, 32, 255, 255], [255, 255, 223, 32, 0, 32, 255, 255, 255], [255, 255, 255, 223, 32, 255, 255, 255, 255]];
        let mut img = RgbImage::from_pixel(200, 80, Rgb([255; 3]));
        rect(&mut img, at, Rgb([118; 3]), false);
        for (y, row) in seen.iter().enumerate() { for (x, v) in row.iter().enumerate() { img.put_pixel(123 + x as u32, 37 + y as u32, Rgb([*v; 3])) } }
        assert!(opens(&img, &at), "with soft edges, as a browser draws it");
        assert!(!draw(&up) && !draw(&cross) && !draw(&[]));
    }

    #[test]
    fn a_full_graphics_card_is_said_plainly() {
        struct Full(&'static str);
        impl Ocr for Full { fn read(&self, _: &RgbImage) -> Result<Vec<Text>> { anyhow::bail!("{}", self.0) } }
        let say = |t| Engine::new(Box::new(Blobs), Some(Box::new(Full(t)))).see("w", &dialog()).err().unwrap().to_string();
        assert!(say("Non-zero status code: bfc_arena.cc:360 Failed to allocate memory for requested buffer of size 38318080").starts_with("the screen cannot be read"));
        assert_eq!(say("no model"), "no model");
    }

    #[test]
    fn a_pill_switch_is_on_when_the_knob_is_right_and_off_when_left() {
        let mut img = RgbImage::from_pixel(160, 80, Rgb([27, 28, 31]));
        for (x0, on) in [(20i32, false), (80i32, true)] {
            let track = if on { Rgb([59, 130, 246]) } else { Rgb([76, 81, 90]) };
            for y in 20..40 { for x in x0..x0 + 38 {
                let d = if (y < 23 || y > 36) && (x < x0 + 3 || x > x0 + 34) { 1 } else { 0 };
                if d == 0 { img.put_pixel(x as u32, y as u32, track) }
            }}
            let kx = if on { x0 + 20 } else { x0 + 2 };
            for y in 22..38 { for x in kx..kx + 16 { img.put_pixel(x as u32, y as u32, Rgb([255; 3])) } }
            assert_eq!(switch_state(&img, &r(x0, 20, 38, 20)), Some(on));
        }
        assert_eq!(switch_state(&img, &r(20, 55, 20, 18)), None);
    }

    #[test]
    fn a_greyed_button_is_found_but_plain_text_and_a_blue_button_are_not() {
        let mut img = RgbImage::from_pixel(300, 120, Rgb([250; 3]));
        rect(&mut img, r(20, 20, 81, 32), Rgb([240, 241, 243]), true);
        rect(&mut img, r(32, 32, 58, 1), Rgb([179, 184, 191]), true);
        rect(&mut img, r(32, 39, 58, 1), Rgb([179, 184, 191]), true);
        assert!(looks_disabled(&img, &r(31, 28, 60, 16)));
        rect(&mut img, r(160, 20, 120, 32), Rgb([37, 99, 235]), true);
        rect(&mut img, r(178, 32, 80, 1), Rgb([255; 3]), true);
        rect(&mut img, r(178, 39, 80, 1), Rgb([255; 3]), true);
        assert!(!looks_disabled(&img, &r(177, 28, 82, 16)));
        rect(&mut img, r(20, 70, 80, 3), Rgb([30; 3]), true);
        assert!(!looks_disabled(&img, &r(20, 69, 80, 12)));
    }

    #[test]
    fn nms_and_iou() {
        assert!((iou(&r(0, 0, 10, 10), &r(5, 0, 10, 10)) - 1.0 / 3.0).abs() < 1e-3);
        assert_eq!(nms(vec![(r(0, 0, 10, 10), 0.5), (r(1, 0, 10, 10), 0.9), (r(50, 50, 5, 5), 0.3)], 0.5), [(r(1, 0, 10, 10), 0.9), (r(50, 50, 5, 5), 0.3)]);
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
        let t = |at, text: &str, sure| Text { at, text: text.into(), sure };
        let els = merge(&[(r(280, 140, 100, 30), 0.9), (r(20, 140, 100, 30), 0.9), (r(20, 20, 24, 24), 0.9)],
            &[t(r(40, 148, 40, 14), "Save", 0.4), t(r(300, 148, 50, 14), "Cancel", 1.0), t(r(60, 24, 80, 14), "Settings", 1.0)]);
        let got: Vec<_> = els.iter().map(|e| format!("{} {} {}", e.kind, e.label, e.sure)).collect();
        assert_eq!(got, ["icon  0.9", "text Settings 1", "btn Save 0.4", "btn Cancel 0.9"]);
    }

    #[test]
    fn a_rounded_field_is_found_whole_and_in_a_crop() {
        let mut img = RgbImage::from_pixel(752, 815, image::Rgb([255; 3]));
        for x in 41..439 { for y in [140, 179] { img.put_pixel(x, y, image::Rgb([118; 3])) } }
        for y in 141..179 { for x in [40, 439] { img.put_pixel(x, y, image::Rgb([118; 3])) } }
        let field = Rect { x: 40, y: 140, w: 400, h: 40 };
        assert!(Blobs.detect(&img).unwrap().iter().any(|b| b.0 == field));
        let crop = imageops::crop_imm(&img, 32, 132, 416, 60).to_image();
        assert!(Blobs.detect(&crop).unwrap().iter().any(|b| b.0 == Rect { x: 8, y: 8, ..field }));
        assert_eq!(merge(&[(field, 0.3)], &[])[0].kind, "field");
    }

    #[test]
    fn a_panel_is_not_a_button_and_a_letter_is_not_an_icon() {
        let mut img = RgbImage::from_pixel(800, 600, Rgb([250, 250, 250]));
        rect(&mut img, r(0, 100, 800, 500), Rgb([230, 230, 230]), true);
        rect(&mut img, r(40, 200, 90, 30), Rgb([60, 120, 220]), true);
        rect(&mut img, r(300, 200, 90, 30), Rgb([60, 120, 220]), true);
        assert_eq!(Blobs.detect(&img).unwrap().into_iter().map(|b| b.0).collect::<Vec<_>>(), [r(0, 0, 800, 100), r(40, 200, 90, 30), r(300, 200, 90, 30)]);
        assert_eq!(merge(&[(r(0, 100, 800, 500), 0.3)], &[])[0].kind, "area");
        let t = |x, s: &str| Text { at: r(x, 10, 60, 16), text: s.into(), sure: 1.0 };
        let els = merge(&[(r(12, 12, 10, 12), 0.3), (r(0, 0, 400, 60), 0.3)], &[t(10, "One"), t(100, "Two"), t(200, "Three")]);
        assert_eq!(els.iter().map(|e| (e.kind.as_str(), e.label.as_str())).collect::<Vec<_>>(), [("text", "One"), ("text", "Two"), ("text", "Three")]);
    }

    #[test]
    fn a_field_comes_back_when_the_menu_over_it_closes() {
        let mut img = RgbImage::from_pixel(700, 600, Rgb([250, 250, 250]));
        rect(&mut img, r(40, 140, 400, 40), Rgb([118, 118, 118]), true);
        let (plain, mut e) = (img.clone(), Engine::new(Box::new(Blobs), None));
        let first = e.see("w", &img).unwrap().els;
        rect(&mut img, r(300, 80, 70, 110), Rgb([118, 118, 118]), true);
        assert_eq!(e.see("w", &img).unwrap().els[0].kind, "area");
        let last = e.see("w", &plain).unwrap().els;
        assert_eq!(last.iter().map(|e| (e.kind.clone(), e.at)).collect::<Vec<_>>(), first.iter().map(|e| (e.kind.clone(), e.at)).collect::<Vec<_>>());
    }

    #[test]
    fn a_panel_stays_when_what_is_in_it_scrolls() {
        let mut img = RgbImage::from_pixel(700, 700, Rgb([250, 250, 250]));
        rect(&mut img, r(40, 220, 300, 150), Rgb([221, 221, 221]), true);
        rect(&mut img, r(60, 226, 12, 17), Rgb([0, 0, 0]), true);
        let mut e = Engine::new(Box::new(Blobs), None);
        let panel = |s: Seen| s.els.into_iter().find(|e| e.kind == "area").map(|e| (e.id, e.at));
        let first = panel(e.see("w", &img).unwrap());
        assert_eq!(first.unwrap().1, r(40, 220, 300, 150));
        rect(&mut img, r(60, 226, 12, 17), Rgb([221, 221, 221]), true);
        rect(&mut img, r(332, 230, 7, 60), Rgb([90, 90, 90]), true);
        assert_eq!(panel(e.see("w", &img).unwrap()), first);
        rect(&mut img, r(40, 220, 300, 150), Rgb([250, 250, 250]), true);
        assert_eq!(panel(e.see("w", &img).unwrap()), None);
    }

    #[test]
    fn the_corners_of_a_round_shape_are_not_shapes() {
        let mut img = RgbImage::from_pixel(400, 300, Rgb([190, 220, 250]));
        for (x, y, p) in img.enumerate_pixels_mut() { if ((x as f32 - 135.0) / 35.0).powi(2) + ((y as f32 - 143.0) / 43.0).powi(2) <= 1.0 { *p = Rgb([220, 60, 90]) } }
        assert_eq!(Blobs.detect(&img).unwrap().len(), 1);
    }

    fn el(id: u32, label: &str, at: Rect) -> Element { Element { id, kind: "btn".into(), label: label.into(), at, sure: 1.0, changed: false } }

    fn ids(old: &[Element], new: &[(&str, Rect)]) -> Vec<u32> {
        let mut new: Vec<_> = new.iter().map(|(l, a)| el(0, l, *a)).collect();
        track(old, &mut new, &mut 100);
        new.iter().map(|e| e.id).collect()
    }

    #[test]
    fn ids_follow_things_and_never_pass_to_another() {
        let old = [el(1, "Save", r(0, 0, 50, 20)), el(2, "Open", r(0, 50, 50, 20)), el(3, "Open", r(0, 100, 50, 20)), el(4, "Quit", r(0, 150, 50, 20))];
        assert_eq!(ids(&old, &[("Delete", r(0, 0, 50, 20)), ("Open", r(0, 50, 50, 20))]), [100, 2], "a new label in the same place is a new thing");
        assert_eq!(ids(&old, &[("Save", r(300, 9, 50, 20))]), [1], "the only one with its label may move anywhere");
        assert_eq!(ids(&old, &[("Open", r(0, 75, 50, 20))]), [100], "with twins an unclear match gets no old id");
        let up = [("Save", r(0, -30, 50, 20)), ("Open", r(0, 20, 50, 20)), ("Open", r(0, 70, 50, 20)), ("Quit", r(0, 120, 50, 20)), ("Open", r(0, 170, 50, 20))];
        assert_eq!(ids(&old, &up), [1, 2, 3, 4, 100], "twins scroll along with their neighbours");
    }

    #[test]
    fn a_blinking_cursor_does_not_make_a_new_field() {
        let (field, item) = (r(40, 105, 420, 50), r(40, 205, 420, 50));
        let old = [el(1, "To", field), el(2, "Item 1", item)];
        for now in ["TO", "lTo", "To|"] { assert_eq!(ids(&old, &[(now, r(41, 105, 419, 50))]), [1], "{now}") }
        assert_eq!(ids(&old, &[("Tom", field), ("Item 2", item)]), [100, 101], "other words are other things");
    }

    #[test]
    fn only_the_changed_part_is_read_again() {
        struct Count(std::sync::Arc<std::sync::Mutex<Vec<(u32, u32)>>>);
        impl Detector for Count { fn detect(&self, img: &RgbImage) -> Result<Vec<(Rect, f32)>> { self.0.lock().unwrap().push(img.dimensions()); Blobs.detect(img) } }
        let log = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let mut e = Engine::new(Box::new(Count(log.clone())), None);
        let mut img = dialog();
        let first = e.see("w", &img).unwrap().els;
        rect(&mut img, r(24, 24, 8, 8), Rgb([250, 0, 0]), true);
        let second = e.see("w", &img).unwrap().els;
        assert_eq!(first.iter().map(|e| e.id).collect::<Vec<_>>(), second.iter().map(|e| e.id).collect::<Vec<_>>());
        assert_eq!(second.iter().map(|e| e.changed).collect::<Vec<_>>(), [true, false, false], "a toggled box is reported with the same label");
        let sizes = log.lock().unwrap().clone();
        assert!(sizes.len() == 2 && sizes[1].0 * sizes[1].1 < sizes[0].0 * sizes[0].1 * 2 / 5, "{sizes:?}");
        for i in 0..FULL_EVERY as i32 { rect(&mut img, r(24, 24, 8, 8), Rgb([i as u8, 0, 0]), true); e.see("w", &img).unwrap(); }
        assert_eq!(*log.lock().unwrap().last().unwrap(), (400, 200), "a full look comes back regularly");
    }

    #[test]
    fn engine_on_synthetic_screenshot_with_cache() {
        let img = dialog();
        let mut e = Engine::new(Box::new(Blobs), None);
        let s = e.see("w1", &img).unwrap();
        assert_eq!(s.els.iter().map(|e| e.at).collect::<Vec<_>>(), [r(20, 20, 24, 24), r(20, 140, 100, 30), r(280, 140, 100, 30)]);
        assert!(s.changed);
        assert!(!e.see("w1", &img).unwrap().changed, "unchanged pixels reuse elements");
        let other = RgbImage::from_pixel(400, 200, Rgb([0, 0, 0]));
        assert!(e.moving("w1", None, &other) && !e.moving("w1", Some(&other), &other) && !e.moving("w1", None, &img) && !e.moving("new", None, &img));
        let mut caret = img.clone();
        rect(&mut caret, r(200, 66, 2, 20), Rgb([0, 0, 0]), true);
        assert!(e.blinked("w1", &caret).is_some_and(|s| !s.changed) && e.blinked("w1", &other).is_none() && e.blinked("new", &caret).is_none());
        assert!(e.see("w1", &caret).unwrap().changed, "a later look still reads it");
        e.see("w1", &img).unwrap();
        let mut img2 = img.clone();
        rect(&mut img2, r(200, 60, 40, 40), Rgb([0, 0, 0]), true);
        let s2 = e.see("w1", &img2).unwrap();
        assert!(s2.changed && s2.els.len() == 4);
    }
}
