use std::path::{Path, PathBuf};

use ort::session::Session;
use ort::value::TensorRef;

use crate::error::{EyesError, Result};
use crate::model::{load_session, Ep, InputProfile};
use crate::rgba::{draw_resized, Rgba, BGR_HALF, BGR_IMAGENET};
use crate::Rect;

const REC_H: usize = 48;
const REC_MAX_W: usize = 1920;
const DET_FULL_W: usize = 960;
const DET_FULL_H: usize = 544;
const DET_TILE: usize = 256;
const BUCKETS: &[(usize, usize)] = &[(128, 8), (256, 8), (512, 8), (1024, 4), (1920, 2)];

#[derive(Clone, Debug, PartialEq)]
pub struct TextBox {
    pub rect: Rect,
    pub text: String,
    pub score: f32,
}

pub struct OcrPaths {
    pub det: PathBuf,
    pub rec: PathBuf,
    pub rec_dict: PathBuf,
}

#[derive(Clone, Copy, Debug)]
pub struct OcrParams {
    pub det_thresh: f32,
    pub box_thresh: f32,
    pub unclip_ratio: f32,
}

impl OcrParams {
    pub fn for_model(name: &str) -> Self {
        match name {
            "v5" => Self {
                det_thresh: 0.3,
                box_thresh: 0.6,
                unclip_ratio: 1.5,
            },
            "v6-tiny" => Self {
                det_thresh: 0.2,
                box_thresh: 0.4,
                unclip_ratio: 1.4,
            },
            _ => Self {
                det_thresh: 0.2,
                box_thresh: 0.45,
                unclip_ratio: 1.4,
            },
        }
    }
}

impl Default for OcrParams {
    fn default() -> Self {
        Self::for_model(DEFAULT_OCR_MODEL)
    }
}

pub const DEFAULT_OCR_MODEL: &str = "v6-tiny";

impl OcrPaths {
    pub fn for_model(name: &str) -> Self {
        let dir = match name {
            "v5" => "v5",
            "v6-tiny" => "v6_tiny",
            "v6-small" => "v6_small",
            "v6-medium" => "v6_medium",
            _ => "v6_tiny",
        };
        let root = model_root().join("ocr").join(dir);
        Self {
            det: root.join("det.onnx"),
            rec: root.join("rec.onnx"),
            rec_dict: root.join("rec.yml"),
        }
    }
}

impl Default for OcrPaths {
    fn default() -> Self {
        Self::for_model(DEFAULT_OCR_MODEL)
    }
}

pub fn model_root() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/share/lupa/models")
}

struct RecBucket {
    width: usize,
    batch: usize,
    session: Session,
    buf: Vec<f32>,
}

impl RecBucket {
    fn warm(&mut self) -> Result<()> {
        let total = self.batch * 3 * REC_H * self.width;
        self.buf[..total].fill(0.0);
        let input = TensorRef::from_array_view((
            [self.batch, 3, REC_H, self.width],
            &self.buf[..total],
        ))?;
        let _ = self.session.run(ort::inputs![input])?;
        Ok(())
    }

    fn run(
        &mut self,
        frame: &Rgba,
        items: &[(Rect, usize)],
        dict: &[String],
        out: &mut Vec<TextBox>,
    ) -> Result<()> {
        for chunk in items.chunks(self.batch) {
            let total = self.batch * 3 * REC_H * self.width;
            self.buf[..total].fill(0.0);
            for (i, (rect, tw)) in chunk.iter().enumerate() {
                let tw = (*tw).min(self.width);
                draw_resized(
                    frame,
                    *rect,
                    tw,
                    REC_H,
                    self.width,
                    self.width * REC_H,
                    i * 3 * REC_H * self.width,
                    &BGR_HALF,
                    &mut self.buf,
                );
            }
            let input = TensorRef::from_array_view((
                [self.batch, 3, REC_H, self.width],
                &self.buf[..total],
            ))?;
            let outputs = self.session.run(ort::inputs![input])?;
            let out_val = outputs
                .values()
                .next()
                .ok_or_else(|| EyesError::Model("rec output missing".into()))?;
            let (shape, logits) = out_val.try_extract_tensor::<f32>()?;
            if shape.len() != 3 {
                return Err(EyesError::Model(format!("rec shape {shape:?}")));
            }
            let t_len = shape[1] as usize;
            let classes = shape[2] as usize;
            let is_probs = output_is_probs(logits, classes);
            for (bi, (rect, tw)) in chunk.iter().enumerate() {
                let base = bi * t_len * classes;
                let valid_t = ((t_len * *tw).div_ceil(self.width) + 3).min(t_len);
                let slice = &logits[base..base + valid_t * classes];
                let (text, score) = if is_probs {
                    decode_ctc_probs(slice, valid_t, classes, dict)
                } else {
                    decode_ctc_logits(slice, valid_t, classes, dict)
                };
                if !text.is_empty() {
                    out.push(TextBox {
                        rect: *rect,
                        text,
                        score,
                    });
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct DetMap {
    x_scale: f32,
    x_off: f32,
    y_scale: f32,
    y_off: f32,
}

pub struct Ocr {
    det_full: Session,
    det_tile: Session,
    recs: Vec<RecBucket>,
    dict: Vec<String>,
    ep: Ep,
    params: OcrParams,
    det_full_buf: Vec<f32>,
    det_tile_buf: Vec<f32>,
    mask: Vec<u8>,
    stack: Vec<u32>,
    groups: Vec<Vec<(Rect, usize)>>,
}

impl Ocr {
    pub fn new(paths: &OcrPaths, ep: Ep) -> Result<Self> {
        Self::with_params(paths, ep, OcrParams::default())
    }

    pub fn with_params(paths: &OcrPaths, ep: Ep, params: OcrParams) -> Result<Self> {
        let full_shape = format!("1x3x{DET_FULL_H}x{DET_FULL_W}");
        let tile_shape = format!("1x3x{DET_TILE}x{DET_TILE}");
        let det_full_profiles = [InputProfile {
            name: "x".into(),
            min: full_shape.clone(),
            opt: full_shape.clone(),
            max: full_shape,
        }];
        let det_tile_profiles = [InputProfile {
            name: "x".into(),
            min: tile_shape.clone(),
            opt: tile_shape.clone(),
            max: tile_shape,
        }];
        let (det_full, det_ep) =
            load_session(&paths.det, ep, "det-full", &det_full_profiles)?;
        let (det_tile, _) = load_session(&paths.det, ep, "det-tile", &det_tile_profiles)?;
        let mut recs = Vec::with_capacity(BUCKETS.len());
        for &(width, batch) in BUCKETS {
            let shape = format!("{batch}x3x{REC_H}x{width}");
            let profiles = [InputProfile {
                name: "x".into(),
                min: shape.clone(),
                opt: shape.clone(),
                max: shape,
            }];
            let (session, _) =
                load_session(&paths.rec, ep, &format!("rec-{width}"), &profiles)?;
            recs.push(RecBucket {
                width,
                batch,
                session,
                buf: vec![0.0; batch * 3 * REC_H * width],
            });
        }
        let dict = load_dict(&paths.rec_dict)?;
        let groups = (0..recs.len()).map(|_| Vec::new()).collect();
        Ok(Self {
            det_full,
            det_tile,
            recs,
            dict,
            ep: det_ep,
            params,
            det_full_buf: vec![0.0; 3 * DET_FULL_H * DET_FULL_W],
            det_tile_buf: vec![0.0; 3 * DET_TILE * DET_TILE],
            mask: Vec::new(),
            stack: Vec::new(),
            groups,
        })
    }

    pub fn default_paths(ep: Ep) -> Result<Self> {
        Self::new(&OcrPaths::default(), ep)
    }

    pub fn for_model(name: &str, ep: Ep) -> Result<Self> {
        Self::with_params(&OcrPaths::for_model(name), ep, OcrParams::for_model(name))
    }

    pub fn model_from_env() -> String {
        std::env::var("LUPA_EYES_OCR").unwrap_or_else(|_| DEFAULT_OCR_MODEL.to_string())
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    pub fn warmup(&mut self) -> Result<()> {
        let blank = Rgba::filled(DET_TILE as u32, DET_TILE as u32, [255, 255, 255, 255]);
        self.recognize(&blank, Rect::new(0, 0, DET_TILE as i32, DET_TILE as i32))?;
        let small = Rgba::filled(64, 64, [255, 255, 255, 255]);
        self.recognize(&small, Rect::new(0, 0, 64, 64))?;
        for bucket in &mut self.recs {
            bucket.warm()?;
        }
        Ok(())
    }

    pub fn recognize(&mut self, frame: &Rgba, region: Rect) -> Result<Vec<TextBox>> {
        let x0 = region.x.clamp(0, frame.width as i32);
        let y0 = region.y.clamp(0, frame.height as i32);
        let x1 = region.right().clamp(0, frame.width as i32);
        let y1 = region.bottom().clamp(0, frame.height as i32);
        let clip = Rect::new(x0, y0, x1 - x0, y1 - y0);
        if clip.w <= 0 || clip.h <= 0 {
            return Ok(Vec::new());
        }
        let rw = clip.w as usize;
        let rh = clip.h as usize;
        let det_boxes = if rw == DET_TILE && rh == DET_TILE {
            draw_resized(
                frame,
                clip,
                DET_TILE,
                DET_TILE,
                DET_TILE,
                DET_TILE * DET_TILE,
                0,
                &BGR_IMAGENET,
                &mut self.det_tile_buf,
            );
            let input = TensorRef::from_array_view((
                [1usize, 3, DET_TILE, DET_TILE],
                &self.det_tile_buf[..],
            ))?;
            let outputs = self.det_tile.run(ort::inputs![input])?;
            let out = outputs
                .values()
                .next()
                .ok_or_else(|| EyesError::Model("det output missing".into()))?;
            let (shape, probs) = out.try_extract_tensor::<f32>()?;
            if shape.len() != 4 {
                return Err(EyesError::Model(format!("det shape {shape:?}")));
            }
            let pw = shape[3] as usize;
            let ph = shape[2] as usize;
            let probs = &probs[..ph * pw];
            let map = DetMap {
                x_scale: clip.w as f32 / pw as f32,
                x_off: 0.0,
                y_scale: clip.h as f32 / ph as f32,
                y_off: 0.0,
            };
            postprocess_det(
                probs,
                pw,
                ph,
                clip,
                self.params,
                map,
                &mut self.mask,
                &mut self.stack,
            )
        } else {
            let scale = (DET_FULL_W as f32 / rw as f32).min(DET_FULL_H as f32 / rh as f32);
            let fit_w = ((rw as f32 * scale).round() as usize).clamp(1, DET_FULL_W);
            let fit_h = ((rh as f32 * scale).round() as usize).clamp(1, DET_FULL_H);
            let pad_x = (DET_FULL_W - fit_w) / 2;
            let pad_y = (DET_FULL_H - fit_h) / 2;
            self.det_full_buf.fill(0.0);
            draw_resized(
                frame,
                clip,
                fit_w,
                fit_h,
                DET_FULL_W,
                DET_FULL_H * DET_FULL_W,
                pad_y * DET_FULL_W + pad_x,
                &BGR_IMAGENET,
                &mut self.det_full_buf,
            );
            let input = TensorRef::from_array_view((
                [1usize, 3, DET_FULL_H, DET_FULL_W],
                &self.det_full_buf[..],
            ))?;
            let outputs = self.det_full.run(ort::inputs![input])?;
            let out = outputs
                .values()
                .next()
                .ok_or_else(|| EyesError::Model("det output missing".into()))?;
            let (shape, probs) = out.try_extract_tensor::<f32>()?;
            if shape.len() != 4 {
                return Err(EyesError::Model(format!("det shape {shape:?}")));
            }
            let pw = shape[3] as usize;
            let ph = shape[2] as usize;
            let probs = &probs[..ph * pw];
            let map = DetMap {
                x_scale: (DET_FULL_W as f32 / pw as f32) / scale,
                x_off: -(pad_x as f32) / scale,
                y_scale: (DET_FULL_H as f32 / ph as f32) / scale,
                y_off: -(pad_y as f32) / scale,
            };
            postprocess_det(
                probs,
                pw,
                ph,
                clip,
                self.params,
                map,
                &mut self.mask,
                &mut self.stack,
            )
        };
        if det_boxes.is_empty() {
            return Ok(Vec::new());
        }
        self.recognize_boxes(frame, &det_boxes)
    }

    fn recognize_boxes(&mut self, frame: &Rgba, rects: &[Rect]) -> Result<Vec<TextBox>> {
        for g in &mut self.groups {
            g.clear();
        }
        for r in rects {
            let aspect = r.w as f32 / r.h.max(1) as f32;
            let tw = ((REC_H as f32 * aspect).round() as usize).clamp(16, REC_MAX_W);
            let mut bi = self.recs.len() - 1;
            for (i, b) in self.recs.iter().enumerate() {
                if tw <= b.width {
                    bi = i;
                    break;
                }
            }
            self.groups[bi].push((*r, tw));
        }
        let mut out = Vec::with_capacity(rects.len());
        for (bucket, items) in self.recs.iter_mut().zip(self.groups.iter()) {
            if !items.is_empty() {
                bucket.run(frame, items, &self.dict, &mut out)?;
            }
        }
        Ok(out)
    }
}

fn argmax_row(row: &[f32]) -> (usize, f32) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return unsafe { argmax_row_avx2(row) };
        }
    }
    let n = row.len();
    let mut val = f32::NEG_INFINITY;
    let mut i = 0;
    while i + 16 <= n {
        let m = row[i..i + 16].iter().copied().fold(f32::NEG_INFINITY, f32::max);
        if m > val {
            val = m;
        }
        i += 16;
    }
    while i < n {
        if row[i] > val {
            val = row[i];
        }
        i += 1;
    }
    for (i, &v) in row.iter().enumerate() {
        if v == val {
            return (i, val);
        }
    }
    (0, val)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn argmax_row_avx2(row: &[f32]) -> (usize, f32) {
    unsafe {
        use std::arch::x86_64::*;
        let n = row.len();
        let p = row.as_ptr();
        let mut best = _mm256_set1_ps(f32::NEG_INFINITY);
        let mut best_idx = _mm256_setzero_si256();
        let mut idx = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let step = _mm256_set1_epi32(8);
        let mut i = 0;
        while i + 8 <= n {
            let v = _mm256_loadu_ps(p.add(i));
            let gt = _mm256_cmp_ps::<_CMP_GT_OQ>(v, best);
            best = _mm256_blendv_ps(best, v, gt);
            best_idx = _mm256_blendv_epi8(best_idx, idx, _mm256_castps_si256(gt));
            idx = _mm256_add_epi32(idx, step);
            i += 8;
        }
        let mut lanes = [0.0f32; 8];
        let mut lane_idx = [0i32; 8];
        _mm256_storeu_ps(lanes.as_mut_ptr(), best);
        _mm256_storeu_si256(lane_idx.as_mut_ptr().cast::<__m256i>(), best_idx);
        let mut val = f32::NEG_INFINITY;
        let mut best_pos = 0usize;
        for lane in 0..8 {
            let v = lanes[lane];
            let ix = lane_idx[lane] as usize;
            if v > val || (v == val && ix < best_pos) {
                val = v;
                best_pos = ix;
            }
        }
        while i < n {
            let v = *p.add(i);
            if v > val {
                val = v;
                best_pos = i;
            }
            i += 1;
        }
        (best_pos, val)
    }
}

fn output_is_probs(data: &[f32], classes: usize) -> bool {
    let row = &data[..classes];
    let m = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0f32;
    for &v in row {
        sum += (v - m).exp();
    }
    m <= 1.0001 && (sum - 1.0).abs() < 0.05
}

fn decode_ctc_probs(
    data: &[f32],
    t_len: usize,
    classes: usize,
    dict: &[String],
) -> (String, f32) {
    let mut text = String::new();
    let mut score = 0.0f32;
    let mut count = 0u32;
    let mut last = usize::MAX;
    for t in 0..t_len {
        let row = &data[t * classes..(t + 1) * classes];
        let (idx, prob) = argmax_row(row);
        if idx != last {
            if idx != 0 {
                push_ctc_char(&mut text, idx, dict);
                score += prob.clamp(0.0, 1.0);
                count += 1;
            }
            last = idx;
        }
    }
    let score = if count > 0 {
        score / count as f32
    } else {
        0.0
    };
    (text, score)
}

fn decode_ctc_logits(
    data: &[f32],
    t_len: usize,
    classes: usize,
    dict: &[String],
) -> (String, f32) {
    let mut text = String::new();
    let mut score = 0.0f32;
    let mut count = 0u32;
    let mut last = usize::MAX;
    for t in 0..t_len {
        let row = &data[t * classes..(t + 1) * classes];
        let (idx, max) = argmax_row(row);
        if idx != last {
            if idx != 0 {
                push_ctc_char(&mut text, idx, dict);
                let mut sum = 0.0f32;
                for &v in row {
                    sum += (v - max).exp();
                }
                score += 1.0 / sum;
                count += 1;
            }
            last = idx;
        }
    }
    let score = if count > 0 {
        score / count as f32
    } else {
        0.0
    };
    (text, score)
}

fn push_ctc_char(text: &mut String, idx: usize, dict: &[String]) {
    if idx >= 1 && idx <= dict.len() {
        text.push_str(&dict[idx - 1]);
    } else if idx == dict.len() + 1 {
        text.push(' ');
    }
}

#[allow(clippy::too_many_arguments)]
fn postprocess_det(
    probs: &[f32],
    pw: usize,
    ph: usize,
    clip: Rect,
    params: OcrParams,
    map: DetMap,
    mask: &mut Vec<u8>,
    stack: &mut Vec<u32>,
) -> Vec<Rect> {
    let n = pw * ph;
    mask.clear();
    mask.resize(n, 0);
    for (i, &p) in probs.iter().enumerate() {
        if p > params.det_thresh {
            mask[i] = 1;
        }
    }
    let mut rects = Vec::new();
    stack.clear();
    for sy in 0..ph {
        for sx in 0..pw {
            let start = sy * pw + sx;
            if mask[start] == 0 {
                continue;
            }
            mask[start] = 0;
            stack.push(start as u32);
            let (mut minx, mut maxx, mut miny, mut maxy) = (sx, sx, sy, sy);
            while let Some(cur) = stack.pop() {
                let cx = cur as usize % pw;
                let cy = cur as usize / pw;
                minx = minx.min(cx);
                maxx = maxx.max(cx);
                miny = miny.min(cy);
                maxy = maxy.max(cy);
                let y_start = cy.saturating_sub(1);
                let y_end = (cy + 1).min(ph - 1);
                let x_start = cx.saturating_sub(1);
                let x_end = (cx + 1).min(pw - 1);
                for ny in y_start..=y_end {
                    for nx in x_start..=x_end {
                        let idx = ny * pw + nx;
                        if mask[idx] != 0 {
                            mask[idx] = 0;
                            stack.push(idx as u32);
                        }
                    }
                }
            }
            let bw = maxx - minx + 1;
            let bh = maxy - miny + 1;
            if bw < 3 || bh < 3 {
                continue;
            }
            let mut sum = 0.0f32;
            let mut cnt = 0u32;
            for y in miny..=maxy {
                let row = &probs[y * pw + minx..=y * pw + maxx];
                sum += row.iter().sum::<f32>();
                cnt += bw as u32;
            }
            let score = sum / cnt as f32;
            if score < params.box_thresh {
                continue;
            }
            let area = (bw * bh) as f32;
            let perim = 2.0 * (bw + bh) as f32;
            let d = area * params.unclip_ratio / perim;
            let bx0 = clip.x + (((minx as f32 - d) * map.x_scale) + map.x_off).floor() as i32;
            let by0 = clip.y + (((miny as f32 - d) * map.y_scale) + map.y_off).floor() as i32;
            let bx1 = clip.x + ((((maxx + 1) as f32 + d) * map.x_scale) + map.x_off).ceil() as i32;
            let by1 = clip.y + ((((maxy + 1) as f32 + d) * map.y_scale) + map.y_off).ceil() as i32;
            let cx0 = bx0.max(clip.x);
            let cy0 = by0.max(clip.y);
            let cx1 = bx1.min(clip.right());
            let cy1 = by1.min(clip.bottom());
            if cx1 - cx0 < 2 || cy1 - cy0 < 2 {
                continue;
            }
            rects.push(Rect::new(cx0, cy0, cx1 - cx0, cy1 - cy0));
        }
    }
    rects.sort_unstable_by_key(|r| (r.y, r.x));
    rects
}


fn load_dict(path: &Path) -> Result<Vec<String>> {
    let data = std::fs::read_to_string(path)?;
    let mut dict = Vec::new();
    let mut in_dict = false;
    for line in data.lines() {
        if !in_dict {
            if line.trim() == "character_dict:" {
                in_dict = true;
            }
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("- ") {
            let entry = rest.trim_end_matches('\r');
            let entry = if entry.len() >= 2
                && ((entry.starts_with('"') && entry.ends_with('"'))
                    || (entry.starts_with('\'') && entry.ends_with('\'')))
            {
                &entry[1..entry.len() - 1]
            } else {
                entry
            };
            dict.push(entry.to_string());
        } else if trimmed.strip_prefix('-').is_some() {
            dict.push(String::new());
        } else if !trimmed.is_empty() {
            break;
        }
    }
    if dict.is_empty() {
        return Err(EyesError::Model(format!(
            "empty character_dict in {}",
            path.display()
        )));
    }
    Ok(dict)
}
