use std::path::{Path, PathBuf};

use ort::value::TensorElementType;

use crate::Rect;
use crate::bound::BoundSession;
use crate::error::{EyesError, Result};
use crate::model::{Ep, load_bound_session};
use crate::rgba::{BGR_HALF, BGR_IMAGENET, ResizeScratch, Rgba, draw_resized};

const REC_H: usize = 48;
const REC_MAX_W: usize = 1920;
const DET_FULL_W: usize = 960;
const DET_FULL_H: usize = 544;
const DET_TILE: usize = 256;
const BUCKETS: &[(usize, usize)] = &[(128, 8), (256, 8), (512, 8), (1024, 4), (1920, 2)];

thread_local! {
    static REC_POOL: std::cell::RefCell<Option<crate::pool::JobPool>> =
        const { std::cell::RefCell::new(None) };
}

static CROP_POOL: std::sync::Mutex<Option<crate::pool::JobPool>> = std::sync::Mutex::new(None);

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
        let root = lupa_core::paths::models().join("ocr").join(dir);
        let rec_fused = root.join("rec_gpu.onnx");
        let rec = if rec_fused.is_file() {
            rec_fused
        } else {
            root.join("rec.onnx")
        };
        Self {
            det: root.join("det.onnx"),
            rec,
            rec_dict: root.join("rec.yml"),
        }
    }
}

impl Default for OcrPaths {
    fn default() -> Self {
        Self::for_model(DEFAULT_OCR_MODEL)
    }
}

struct RecBucket {
    width: usize,
    batch: usize,
    fused: bool,
    session: BoundSession,
    resizes: Vec<ResizeScratch>,
    dirty: Vec<usize>,
}

struct CropJob {
    frame: usize,
    rect: Rect,
    tw: usize,
    width: usize,
    buf: usize,
    buf_len: usize,
    scratch: usize,
    done: std::sync::mpsc::Sender<()>,
}

impl CropJob {
    fn run(self) {
        let frame = unsafe { &*(self.frame as *const Rgba) };
        let buf = unsafe { std::slice::from_raw_parts_mut(self.buf as *mut f32, self.buf_len) };
        let scratch = unsafe { &mut *(self.scratch as *mut ResizeScratch) };
        draw_resized(
            frame,
            self.rect,
            self.tw,
            REC_H,
            self.width,
            self.width * REC_H,
            0,
            &BGR_HALF,
            buf,
            scratch,
        );
        let _ = self.done.send(());
    }
}

impl RecBucket {
    fn run_chunk(
        &mut self,
        chunk: &[(Rect, usize)],
        dict: &[String],
        out: &mut Vec<TextBox>,
    ) -> Result<()> {
        let width = self.width;
        let fused = self.fused;
        let outputs = self.session.run()?;
            if fused {
                let tokens_val = outputs
                    .get("rec_tokens")
                    .ok_or_else(|| EyesError::Model("rec tokens output missing".into()))?;
                let probs_val = outputs
                    .get("rec_sums")
                    .ok_or_else(|| EyesError::Model("rec sums output missing".into()))?;
                let (tokens_shape, tokens) = tokens_val.try_extract_tensor::<i64>()?;
                let (probs_shape, sums) = probs_val.try_extract_tensor::<f32>()?;
                if tokens_shape.len() != 2 || probs_shape.len() != 2 {
                    return Err(EyesError::Model(format!(
                        "rec fused shapes tokens={tokens_shape:?} sums={probs_shape:?}"
                    )));
                }
                let t_len = tokens_shape[1] as usize;
                for (bi, (rect, tw)) in chunk.iter().enumerate() {
                    let valid_t = ((t_len * *tw).div_ceil(width) + 3).min(t_len);
                    let base = bi * t_len;
                    let (text, score) = decode_ctc_fused(
                        &tokens[base..base + valid_t],
                        &sums[base..base + valid_t],
                        dict,
                    );
                    if !text.is_empty() {
                        out.push(TextBox {
                            rect: *rect,
                            text,
                            score,
                        });
                    }
                }
                return Ok(());
            }
            let out_val = outputs
                .get("fetch_name_0")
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
                let valid_t = ((t_len * *tw).div_ceil(width) + 3).min(t_len);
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
        Ok(())
    }

    fn copy_input(&mut self, src: &[f32]) -> Result<()> {
        let buf = self.session.input_f32_mut(0)?;
        if buf.len() != src.len() {
            return Err(EyesError::Model(format!(
                "rec input {} != {}",
                buf.len(),
                src.len()
            )));
        }
        buf.copy_from_slice(src);
        Ok(())
    }

    fn run_direct(
        &mut self,
        frame: &Rgba,
        chunk: &[(Rect, usize)],
        dict: &[String],
        out: &mut Vec<TextBox>,
    ) -> Result<()> {
        let width = self.width;
        let batch = self.batch;
        let slot_len = 3 * REC_H * width;
        {
            let buf = self.session.input_f32_mut(0)?;
            if buf.len() < batch * slot_len {
                return Err(EyesError::Model(format!(
                    "rec input {} < {}",
                    buf.len(),
                    batch * slot_len
                )));
            }
            let buf = &mut buf[..batch * slot_len];
            for (i, prev) in self.dirty.iter_mut().enumerate() {
                let new_tw = chunk
                    .get(i)
                    .map(|(_, tw)| (*tw).min(width))
                    .unwrap_or(0);
                let prev_tw = *prev;
                if prev_tw > new_tw {
                    clear_box_columns(buf, width, i, new_tw, prev_tw);
                }
                *prev = new_tw;
            }
            let prep = spawn_crops(
                frame,
                chunk,
                width,
                slot_len,
                buf.as_mut_ptr() as usize,
                &mut self.resizes,
            );
            prep.finish()?;
        }
        self.run_chunk(chunk, dict, out)
    }
}

struct PendingPrep {
    rx: Option<std::sync::mpsc::Receiver<()>>,
    expected: usize,
    inline: Vec<crate::pool::Job>,
}

impl PendingPrep {
    fn finish(mut self) -> Result<()> {
        for job in self.inline.drain(..) {
            job();
        }
        if let Some(rx) = self.rx.take() {
            let mut finished = 0;
            while finished < self.expected {
                if rx.recv().is_err() {
                    return Err(EyesError::Model("crop worker panicked".into()));
                }
                finished += 1;
            }
        }
        Ok(())
    }
}

fn spawn_crops(
    frame: &Rgba,
    chunk: &[(Rect, usize)],
    width: usize,
    slot_len: usize,
    base: usize,
    resizes: &mut [ResizeScratch],
) -> PendingPrep {
    if chunk.len() < 2 {
        let buf = unsafe {
            std::slice::from_raw_parts_mut(base as *mut f32, chunk.len() * slot_len)
        };
        for (i, (rect, tw)) in chunk.iter().enumerate() {
            let tw = (*tw).min(width);
            draw_resized(
                frame,
                *rect,
                tw,
                REC_H,
                width,
                width * REC_H,
                0,
                &BGR_HALF,
                &mut buf[i * slot_len..(i + 1) * slot_len],
                &mut resizes[i],
            );
        }
        return PendingPrep {
            rx: None,
            expected: 0,
            inline: Vec::new(),
        };
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut inline = Vec::new();
    let mut expected = 0;
    crate::pool::with_shared(&CROP_POOL, 4, "eyes-crop", |pool| {
        for (i, (rect, tw)) in chunk.iter().enumerate() {
            let tw = (*tw).min(width);
            let job = CropJob {
                frame: frame as *const Rgba as usize,
                rect: *rect,
                tw,
                width,
                buf: base + i * slot_len * std::mem::size_of::<f32>(),
                buf_len: slot_len,
                scratch: &mut resizes[i] as *mut ResizeScratch as usize,
                done: tx.clone(),
            };
            let job: crate::pool::Job = Box::new(move || job.run());
            if let Err(job) = pool.submit(job) {
                inline.push(job);
            }
            expected += 1;
        }
    });
    drop(tx);
    PendingPrep {
        rx: Some(rx),
        expected,
        inline,
    }
}

fn spawn_prep(
    frame: &Rgba,
    chunk: &[(Rect, usize)],
    width: usize,
    slot_len: usize,
    stage: &mut [f32],
    dirty: &mut [usize],
    resizes: &mut [ResizeScratch],
) -> PendingPrep {
    for (i, prev) in dirty.iter_mut().enumerate() {
        let new_tw = chunk
            .get(i)
            .map(|(_, tw)| (*tw).min(width))
            .unwrap_or(0);
        let prev_tw = *prev;
        if prev_tw > new_tw {
            clear_box_columns(stage, width, i, new_tw, prev_tw);
        }
        *prev = new_tw;
    }
    spawn_crops(
        frame,
        chunk,
        width,
        slot_len,
        stage.as_mut_ptr() as usize,
        resizes,
    )
}

type RecSlots = Vec<Option<RecBucket>>;
type RecOutcome = (RecSlots, Result<Vec<TextBox>>);

fn clear_box_columns(buf: &mut [f32], width: usize, slot: usize, from: usize, to: usize) {
    if from >= to {
        return;
    }
    let plane = width * REC_H;
    for c in 0..3 {
        let base = (slot * 3 + c) * plane;
        for dy in 0..REC_H {
            let row = base + dy * width;
            buf[row + from..row + to].fill(0.0);
        }
    }
}

fn run_rec_group(
    frame: &Rgba,
    boxes: &[(Rect, usize)],
    slots: &mut [Option<RecBucket>],
    dict: &[String],
) -> Result<Vec<TextBox>> {
    let max_batch = slots
        .len()
        .checked_sub(1)
        .filter(|&v| v > 0)
        .ok_or_else(|| EyesError::Model("rec bucket missing".into()))?;
    if boxes.is_empty() {
        return Ok(Vec::new());
    }
    if boxes.len() <= max_batch {
        let bucket = slots
            .get_mut(boxes.len())
            .and_then(Option::as_mut)
            .ok_or_else(|| EyesError::Model("rec bucket missing".into()))?;
        let mut out = Vec::with_capacity(boxes.len());
        bucket.run_direct(frame, boxes, dict, &mut out)?;
        return Ok(out);
    }
    let width = slots
        .iter()
        .flatten()
        .next()
        .map(|bucket| bucket.width)
        .ok_or_else(|| EyesError::Model("rec bucket missing".into()))?;
    let slot_len = 3 * REC_H * width;
    let mut stage = vec![0.0f32; max_batch * slot_len];
    let mut dirty = vec![0usize; max_batch];
    let mut resizes: Vec<ResizeScratch> =
        (0..max_batch).map(|_| ResizeScratch::new()).collect();
    let mut out = Vec::with_capacity(boxes.len());
    let mut offset = 0;
    let mut current_take = boxes.len().min(max_batch);
    spawn_prep(
        frame,
        &boxes[..current_take],
        width,
        slot_len,
        &mut stage,
        &mut dirty,
        &mut resizes,
    )
    .finish()?;
    {
        let bucket = slots
            .get_mut(current_take)
            .and_then(Option::as_mut)
            .ok_or_else(|| EyesError::Model("rec bucket missing".into()))?;
        bucket.copy_input(&stage[..current_take * slot_len])?;
    }
    loop {
        let next_offset = offset + current_take;
        let next = if next_offset < boxes.len() {
            let take = (boxes.len() - next_offset).min(max_batch);
            let prep = spawn_prep(
                frame,
                &boxes[next_offset..next_offset + take],
                width,
                slot_len,
                &mut stage,
                &mut dirty,
                &mut resizes,
            );
            Some((take, prep))
        } else {
            None
        };
        let run_result = match slots.get_mut(current_take).and_then(Option::as_mut) {
            Some(bucket) => bucket.run_chunk(&boxes[offset..offset + current_take], dict, &mut out),
            None => Err(EyesError::Model("rec bucket missing".into())),
        };
        let next_finished = next.map(|(take, prep)| (take, prep.finish()));
        run_result?;
        let Some((next_take, finish_result)) = next_finished else {
            break;
        };
        finish_result?;
        {
            let bucket = slots
                .get_mut(next_take)
                .and_then(Option::as_mut)
                .ok_or_else(|| EyesError::Model("rec bucket missing".into()))?;
            bucket.copy_input(&stage[..next_take * slot_len])?;
        }
        offset = next_offset;
        current_take = next_take;
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct DetMap {
    x_scale: f32,
    x_off: f32,
    y_scale: f32,
    y_off: f32,
}

pub struct Ocr {
    det_full: BoundSession,
    det_tile: BoundSession,
    det_full_shape: (usize, usize),
    recs: Vec<Vec<Option<RecBucket>>>,
    rec_path: PathBuf,
    rec_fused: bool,
    dict: Vec<String>,
    ep: Ep,
    params: OcrParams,
    mask: Vec<u8>,
    stack: Vec<u32>,
    groups: Vec<Vec<(Rect, usize)>>,
    resize: ResizeScratch,
}

impl Ocr {
    pub fn new(paths: &OcrPaths, ep: Ep) -> Result<Self> {
        Self::with_params(paths, ep, OcrParams::default())
    }

    pub fn with_params(paths: &OcrPaths, ep: Ep, params: OcrParams) -> Result<Self> {
        let det_full_dims = [
            ("DynamicDimension.0", 1),
            ("DynamicDimension.1", DET_FULL_H as i64),
            ("DynamicDimension.2", DET_FULL_W as i64),
        ];
        let det_tile_dims = [
            ("DynamicDimension.0", 1),
            ("DynamicDimension.1", DET_TILE as i64),
            ("DynamicDimension.2", DET_TILE as i64),
        ];
        let dict = load_dict(&paths.rec_dict)?;
        let (det_full, det_ep) = load_bound_session(
            &paths.det,
            ep,
            "det-full",
            &det_full_dims,
            &[(
                "x",
                TensorElementType::Float32,
                &[1, 3, DET_FULL_H, DET_FULL_W],
            )],
            &[(
                "fetch_name_0",
                TensorElementType::Float32,
                &[1, 1, DET_FULL_H, DET_FULL_W],
            )],
        )?;
        let (det_tile, _) = load_bound_session(
            &paths.det,
            ep,
            "det-tile",
            &det_tile_dims,
            &[(
                "x",
                TensorElementType::Float32,
                &[1, 3, DET_TILE, DET_TILE],
            )],
            &[(
                "fetch_name_0",
                TensorElementType::Float32,
                &[1, 1, DET_TILE, DET_TILE],
            )],
        )?;
        let recs = BUCKETS
            .iter()
            .map(|&(_, max_batch)| (0..=max_batch).map(|_| None).collect())
            .collect();
        let groups = (0..BUCKETS.len()).map(|_| Vec::new()).collect();
        let rec_fused = paths
            .rec
            .file_name()
            .is_some_and(|name| name == "rec_gpu.onnx");
        Ok(Self {
            det_full,
            det_tile,
            det_full_shape: (0, 0),
            recs,
            rec_path: paths.rec.clone(),
            rec_fused,
            dict,
            ep: det_ep,
            params,
            mask: Vec::new(),
            stack: Vec::new(),
            groups,
            resize: ResizeScratch::new(),
        })
    }

    fn load_bucket(&mut self, index: usize, batch: usize) -> Result<()> {
        let (width, max_batch) = BUCKETS[index];
        if batch == 0 || batch > max_batch {
            return Err(EyesError::Model(format!(
                "invalid rec batch {batch} for width {width}"
            )));
        }
        if self.recs[index][batch].is_some() {
            return Ok(());
        }
        let dims = [
            ("DynamicDimension.0", batch as i64),
            ("DynamicDimension.1", width as i64),
        ];
        let t_len = width / 8;
        let input: &[(&str, TensorElementType, &[usize])] = &[(
            "x",
            TensorElementType::Float32,
            &[batch, 3, REC_H, width],
        )];
        let (mut session, _) = if self.rec_fused {
            let outputs: &[(&str, TensorElementType, &[usize])] = &[
                ("rec_tokens", TensorElementType::Int64, &[batch, t_len]),
                ("rec_sums", TensorElementType::Float32, &[batch, t_len]),
            ];
            load_bound_session(
                &self.rec_path,
                self.ep,
                &format!("rec-{width}"),
                &dims,
                input,
                outputs,
            )?
        } else {
            let classes = self.dict.len() + 2;
            let output_shape = [batch, t_len, classes];
            load_bound_session(
                &self.rec_path,
                self.ep,
                &format!("rec-{width}"),
                &dims,
                input,
                &[(
                    "fetch_name_0",
                    TensorElementType::Float32,
                    &output_shape,
                )],
            )?
        };
        session.input_f32_mut(0)?.fill(0.0);
        self.recs[index][batch] = Some(RecBucket {
            width,
            batch,
            fused: self.rec_fused,
            session,
            resizes: (0..batch).map(|_| ResizeScratch::new()).collect(),
            dirty: vec![0; batch],
        });
        Ok(())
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
        Ok(())
    }

    pub fn warmup_rec_shapes(&mut self, shapes: &[(usize, usize)]) -> Result<()> {
        for &(width, batch) in shapes {
            let index = BUCKETS
                .iter()
                .position(|&(candidate, _)| candidate == width)
                .ok_or_else(|| EyesError::Model(format!("rec width {width} missing")))?;
            self.load_bucket(index, batch)?;
            let bucket = self.recs[index][batch]
                .as_mut()
                .ok_or_else(|| EyesError::Model(format!("rec shape {width}x{batch} missing")))?;
            bucket.session.input_f32_mut(0)?.fill(0.0);
            let _ = bucket.session.run()?;
        }
        Ok(())
    }

    pub fn recognize(&mut self, frame: &Rgba, region: Rect) -> Result<Vec<TextBox>> {
        let det_boxes = self.detect(frame, region)?;
        if det_boxes.is_empty() {
            return Ok(Vec::new());
        }
        self.recognize_boxes(frame, &det_boxes)
    }

    pub fn detect(&mut self, frame: &Rgba, region: Rect) -> Result<Vec<Rect>> {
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
            {
                let input = self.det_tile.input_f32_mut(0)?;
                draw_resized(
                    frame,
                    clip,
                    DET_TILE,
                    DET_TILE,
                    DET_TILE,
                    DET_TILE * DET_TILE,
                    0,
                    &BGR_IMAGENET,
                    input,
                    &mut self.resize,
                );
            }
            let outputs = self.det_tile.run()?;
            let out = outputs
                .get("fetch_name_0")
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
            {
                let input = self.det_full.input_f32_mut(0)?;
                if self.det_full_shape != (rw, rh) {
                    input.fill(0.0);
                    self.det_full_shape = (rw, rh);
                }
                draw_resized(
                    frame,
                    clip,
                    fit_w,
                    fit_h,
                    DET_FULL_W,
                    DET_FULL_H * DET_FULL_W,
                    pad_y * DET_FULL_W + pad_x,
                    &BGR_IMAGENET,
                    input,
                    &mut self.resize,
                );
            }
            let outputs = self.det_full.run()?;
            let out = outputs
                .get("fetch_name_0")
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
        Ok(det_boxes)
    }

    pub fn recognize_boxes(&mut self, frame: &Rgba, rects: &[Rect]) -> Result<Vec<TextBox>> {
        for g in &mut self.groups {
            g.clear();
        }
        for r in rects {
            let aspect = r.w as f32 / r.h.max(1) as f32;
            let tw = ((REC_H as f32 * aspect).round() as usize).clamp(16, REC_MAX_W);
            let mut bi = BUCKETS.len() - 1;
            for (i, &(width, _)) in BUCKETS.iter().enumerate() {
                if tw <= width {
                    bi = i;
                    break;
                }
            }
            self.groups[bi].push((*r, tw));
        }
        for i in 0..self.recs.len() {
            let n = self.groups[i].len();
            if n == 0 {
                continue;
            }
            let max_batch = BUCKETS[i].1;
            let mut offset = 0;
            while offset < n {
                let take = (n - offset).min(max_batch);
                self.load_bucket(i, take)?;
                offset += take;
            }
        }
        let active = self.groups.iter().filter(|g| !g.is_empty()).count();
        if rects.len() >= 8 && active > 1 {
            let groups = &self.groups;
            let dict = &self.dict;
            let recs = &mut self.recs;
            let frame_addr = frame as *const Rgba as usize;
            let dict_addr = dict.as_ptr() as usize;
            let dict_len = dict.len();
            let mut slots: Vec<RecSlots> = recs.iter_mut().map(std::mem::take).collect();
            let (tx, rx) = std::sync::mpsc::channel();
            let mut inline = Vec::new();
            let mut expected = 0;
            crate::pool::with_thread_local(&REC_POOL, 4, "eyes-rec", |pool| {
                for i in 0..slots.len() {
                    let boxes = &groups[i];
                    if boxes.is_empty() {
                        continue;
                    }
                    let mut slot = std::mem::take(&mut slots[i]);
                    let boxes_addr = boxes.as_ptr() as usize;
                    let boxes_len = boxes.len();
                    let tx = tx.clone();
                    let job: crate::pool::Job = Box::new(move || {
                        let frame = unsafe { &*(frame_addr as *const Rgba) };
                        let boxes = unsafe {
                            std::slice::from_raw_parts(
                                boxes_addr as *const (Rect, usize),
                                boxes_len,
                            )
                        };
                        let dict = unsafe {
                            std::slice::from_raw_parts(dict_addr as *const String, dict_len)
                        };
                        let result = run_rec_group(frame, boxes, &mut slot, dict);
                        let _ = tx.send((i, slot, result));
                    });
                    if let Err(job) = pool.submit(job) {
                        inline.push(job);
                    }
                    expected += 1;
                }
            });
            drop(tx);
            for job in inline {
                job();
            }
            let mut collected: Vec<Option<RecOutcome>> =
                (0..slots.len()).map(|_| None).collect();
            let mut error = None;
            for _ in 0..expected {
                match rx.recv() {
                    Ok((i, slot, result)) => collected[i] = Some((slot, result)),
                    Err(_) => {
                        if error.is_none() {
                            error = Some(EyesError::Model("rec worker panicked".into()));
                        }
                        break;
                    }
                }
            }
            let mut out = Vec::with_capacity(rects.len());
            for (i, entry) in collected.into_iter().enumerate() {
                if let Some((slot, result)) = entry {
                    recs[i] = slot;
                    match result {
                        Ok(items) => out.extend(items),
                        Err(err) => {
                            if error.is_none() {
                                error = Some(err);
                            }
                        }
                    }
                }
            }
            for (i, slot) in slots.into_iter().enumerate() {
                if !slot.is_empty() {
                    recs[i] = slot;
                }
            }
            if let Some(error) = error {
                return Err(error);
            }
            return Ok(out);
        }
        let mut out = Vec::with_capacity(rects.len());
        for i in 0..self.recs.len() {
            if self.groups[i].is_empty() {
                continue;
            }
            out.extend(run_rec_group(
                frame,
                &self.groups[i],
                &mut self.recs[i],
                &self.dict,
            )?);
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
        let m = row[i..i + 16]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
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

fn decode_ctc_fused(tokens: &[i64], sums: &[f32], dict: &[String]) -> (String, f32) {
    let mut text = String::new();
    let mut score = 0.0f32;
    let mut count = 0u32;
    let mut last = usize::MAX;
    for (t, &token) in tokens.iter().enumerate() {
        let idx = token.max(0) as usize;
        if idx != last {
            if idx != 0 {
                push_ctc_char(&mut text, idx, dict);
                score += 1.0 / sums[t];
                count += 1;
            }
            last = idx;
        }
    }
    let score = if count > 0 { score / count as f32 } else { 0.0 };
    (text, score)
}

fn decode_ctc_probs(data: &[f32], t_len: usize, classes: usize, dict: &[String]) -> (String, f32) {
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
    let score = if count > 0 { score / count as f32 } else { 0.0 };
    (text, score)
}

fn decode_ctc_logits(data: &[f32], t_len: usize, classes: usize, dict: &[String]) -> (String, f32) {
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
                    let d = v - max;
                    if d > -20.0 {
                        sum += d.exp();
                    }
                }
                score += 1.0 / sum;
                count += 1;
            }
            last = idx;
        }
    }
    let score = if count > 0 { score / count as f32 } else { 0.0 };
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
    if mask.len() != n {
        mask.clear();
        mask.resize(n, 0);
    }
    fill_det_mask(&probs[..n], params.det_thresh, &mut mask[..n]);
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

const fn det_mask_table() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut bits = 0usize;
    while bits < 256 {
        let mut value = 0u64;
        let mut lane = 0usize;
        while lane < 8 {
            if (bits >> lane) & 1 != 0 {
                value |= 1u64 << (lane * 8);
            }
            lane += 1;
        }
        table[bits] = value;
        bits += 1;
    }
    table
}

static DET_MASK_TABLE: [u64; 256] = det_mask_table();

fn fill_det_mask(probs: &[f32], thresh: f32, mask: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            unsafe { fill_det_mask_avx2(probs, thresh, mask) };
            return;
        }
    }
    for (slot, &prob) in mask.iter_mut().zip(probs) {
        *slot = u8::from(prob > thresh);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn fill_det_mask_avx2(probs: &[f32], thresh: f32, mask: &mut [u8]) {
    use std::arch::x86_64::*;
    unsafe {
        let n = probs.len();
        let threshold = _mm256_set1_ps(thresh);
        let mut i = 0;
        while i + 8 <= n {
            let values = _mm256_loadu_ps(probs.as_ptr().add(i));
            let cmp = _mm256_cmp_ps::<_CMP_GT_OQ>(values, threshold);
            let bits = _mm256_movemask_ps(cmp) as usize;
            std::ptr::write_unaligned(
                mask.as_mut_ptr().add(i) as *mut u64,
                DET_MASK_TABLE[bits],
            );
            i += 8;
        }
        while i < n {
            mask[i] = u8::from(*probs.get_unchecked(i) > thresh);
            i += 1;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::{REC_H, clear_box_columns, decode_ctc_fused, fill_det_mask};

    #[test]
    fn fused_ctc_collapses_blank_and_repeats() {
        let dict = vec!["a".to_string(), "b".to_string()];
        let tokens = [1i64, 1, 0, 2, 3];
        let sums = [4.0f32, 4.0, 1.0, 2.0, 2.0];
        let (text, score) = decode_ctc_fused(&tokens, &sums, &dict);
        assert_eq!(text, "ab ");
        assert!((score - 1.25 / 3.0).abs() < 1e-7);
    }

    #[test]
    fn fill_det_mask_matches_scalar() {
        let thresh = 0.2f32;
        let mut state = 0x9e37_79b9u32;
        let mut probs = Vec::with_capacity(1027);
        for i in 0..1027 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let v = match i % 31 {
                0 => f32::NAN,
                1 => thresh,
                2 => -0.0,
                _ => (state >> 8) as f32 / (1u32 << 24) as f32 - 0.1,
            };
            probs.push(v);
        }
        let mut mask = vec![7u8; probs.len()];
        fill_det_mask(&probs, thresh, &mut mask);
        for (i, &prob) in probs.iter().enumerate() {
            assert_eq!(mask[i], u8::from(prob > thresh), "index {i}");
        }
    }

    #[test]
    fn clear_box_columns_only_touches_rectangle() {
        let width = 16;
        let batch = 2;
        let mut buf = vec![1.0f32; batch * 3 * REC_H * width];
        clear_box_columns(&mut buf, width, 1, 3, 7);
        let plane = width * REC_H;
        for slot in 0..batch {
            for c in 0..3 {
                for dy in 0..REC_H {
                    for dx in 0..width {
                        let i = (slot * 3 + c) * plane + dy * width + dx;
                        let expected = if slot == 1 && (3..7).contains(&dx) {
                            0.0
                        } else {
                            1.0
                        };
                        assert_eq!(buf[i], expected, "slot={slot} c={c} y={dy} x={dx}");
                    }
                }
            }
        }
    }
}
