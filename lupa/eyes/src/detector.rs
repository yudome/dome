use std::path::{Path, PathBuf};

use ort::value::TensorElementType;

use crate::bound::BoundSession;
use crate::error::{EyesError, Result};
use crate::model::{Ep, load_bound_session};
use crate::ocr::model_root;
use crate::pipeline::{Detected, Detector};
use crate::rgba::{RGB_UNIT, ResizeScratch, Rgba, draw_resized};
use crate::{ElementKind, Rect};

const INPUT: usize = 640;
const NUM_QUERIES: usize = 300;

pub fn default_model_path() -> PathBuf {
    model_root().join("detector/dfine_n_ui.onnx")
}

pub struct DfineDetector {
    session: BoundSession,
    ep: Ep,
    score_threshold: f32,
    resize: ResizeScratch,
}

impl DfineDetector {
    pub fn new(ep: Ep) -> Result<Self> {
        Self::from_path(&default_model_path(), ep, 0.15)
    }

    pub fn from_default(ep: Ep) -> Result<Option<Self>> {
        let path = default_model_path();
        if !path.exists() {
            return Ok(None);
        }
        Self::from_path(&path, ep, 0.15).map(Some)
    }

    pub fn from_path(path: &Path, ep: Ep, score_threshold: f32) -> Result<Self> {
        let (mut session, actual_ep) = load_bound_session(
            path,
            ep,
            "dfine",
            &[("N", 1)],
            &[
                (
                    "images",
                    TensorElementType::Float32,
                    &[1, 3, INPUT, INPUT],
                ),
                (
                    "orig_target_sizes",
                    TensorElementType::Int64,
                    &[1, 2],
                ),
            ],
            &[
                ("labels", TensorElementType::Int64, &[1, NUM_QUERIES]),
                (
                    "boxes",
                    TensorElementType::Float32,
                    &[1, NUM_QUERIES, 4],
                ),
                ("scores", TensorElementType::Float32, &[1, NUM_QUERIES]),
            ],
        )?;
        {
            let sizes = session.input_i64_mut(1)?;
            sizes[0] = INPUT as i64;
            sizes[1] = INPUT as i64;
        }
        Ok(Self {
            session,
            ep: actual_ep,
            score_threshold,
            resize: ResizeScratch::new(),
        })
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    pub fn score_threshold(&self) -> f32 {
        self.score_threshold
    }

    pub fn set_score_threshold(&mut self, threshold: f32) {
        self.score_threshold = threshold;
    }

    pub fn detect_frame(&mut self, frame: &Rgba) -> Result<Vec<Detected>> {
        let w = frame.width as usize;
        let h = frame.height as usize;
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let scale = (INPUT as f32 / w as f32).min(INPUT as f32 / h as f32);
        let rw = ((w as f32 * scale).round() as usize).clamp(1, INPUT);
        let rh = ((h as f32 * scale).round() as usize).clamp(1, INPUT);
        let pad_x = (INPUT - rw) / 2;
        let pad_y = (INPUT - rh) / 2;
        {
            let input = self.session.input_f32_mut(0)?;
            draw_resized(
                frame,
                Rect::new(0, 0, w as i32, h as i32),
                rw,
                rh,
                INPUT,
                INPUT * INPUT,
                pad_y * INPUT + pad_x,
                &RGB_UNIT,
                input,
                &mut self.resize,
            );
        }
        let (labels, boxes, scores) = {
            let outputs = self.session.run()?;
            let labels_val = outputs
                .get("labels")
                .ok_or_else(|| EyesError::Model("detector labels output missing".into()))?;
            let boxes_val = outputs
                .get("boxes")
                .ok_or_else(|| EyesError::Model("detector boxes output missing".into()))?;
            let scores_val = outputs
                .get("scores")
                .ok_or_else(|| EyesError::Model("detector scores output missing".into()))?;
            let (lshape, labels) = labels_val.try_extract_tensor::<i64>()?;
            let (_, boxes) = boxes_val.try_extract_tensor::<f32>()?;
            let (sscore_shape, scores) = scores_val.try_extract_tensor::<f32>()?;
            if labels.len() < NUM_QUERIES
                || boxes.len() < NUM_QUERIES * 4
                || scores.len() < NUM_QUERIES
            {
                return Err(EyesError::Model(format!(
                    "detector output shapes labels={lshape:?} scores={sscore_shape:?}"
                )));
            }
            (
                labels[..NUM_QUERIES].to_vec(),
                boxes[..NUM_QUERIES * 4].to_vec(),
                scores[..NUM_QUERIES].to_vec(),
            )
        };
        let mut out = Vec::new();
        for i in 0..NUM_QUERIES {
            let score = scores[i];
            if score < self.score_threshold {
                continue;
            }
            let b = &boxes[i * 4..i * 4 + 4];
            let gx0 = ((b[0] - pad_x as f32) / scale).floor() as i32;
            let gy0 = ((b[1] - pad_y as f32) / scale).floor() as i32;
            let gx1 = ((b[2] - pad_x as f32) / scale).ceil() as i32;
            let gy1 = ((b[3] - pad_y as f32) / scale).ceil() as i32;
            let x0 = gx0.max(0);
            let y0 = gy0.max(0);
            let x1 = gx1.min(w as i32);
            let y1 = gy1.min(h as i32);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            out.push(Detected {
                rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
                kind: ElementKind::from_index(labels[i] as u8),
                score,
                text: None,
                icon_label: None,
            });
        }
        Ok(out)
    }
}

impl Detector for DfineDetector {
    fn detect(&mut self, frame: &Rgba) -> Result<Vec<Detected>> {
        self.detect_frame(frame)
    }
}
