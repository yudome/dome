use std::fmt;
use std::path::PathBuf;

use ort::session::Session;
use ort::value::TensorRef;

use crate::Rect;
use crate::error::{EyesError, Result};
use crate::model::{Ep, InputProfile, load_session};
use crate::ocr::model_root;
use crate::rgba::{Norm, RGB_HALF, RGB_UNIT, Rgba, draw_resized, draw_shortest_center_crop};
use crate::tokenizer::{ClipTokenizer, Tokenizer};

const SIGLIP_LEN: usize = 64;
const CLIP_LEN: usize = 77;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmbedModel {
    #[default]
    MobileClip2S0,
    MobileClip2S2,
    Siglip2_224,
    Siglip2_384,
}

impl fmt::Display for EmbedModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MobileClip2S0 => "mobileclip2-s0",
            Self::MobileClip2S2 => "mobileclip2-s2",
            Self::Siglip2_224 => "siglip2-224",
            Self::Siglip2_384 => "siglip2-384",
        })
    }
}

impl EmbedModel {
    pub fn from_env() -> Self {
        match std::env::var("LUPA_EYES_EMBED")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "mobileclip2-s2" | "s2" => Self::MobileClip2S2,
            "siglip2-224" | "siglip224" => Self::Siglip2_224,
            "siglip2-384" | "siglip384" => Self::Siglip2_384,
            _ => Self::default(),
        }
    }

    pub fn is_clip(&self) -> bool {
        matches!(self, Self::MobileClip2S0 | Self::MobileClip2S2)
    }

    pub fn image_size(&self) -> usize {
        match self {
            Self::MobileClip2S0 | Self::MobileClip2S2 => 256,
            Self::Siglip2_224 => 224,
            Self::Siglip2_384 => 384,
        }
    }

    pub fn dim(&self) -> usize {
        match self {
            Self::MobileClip2S0 | Self::MobileClip2S2 => 512,
            Self::Siglip2_224 | Self::Siglip2_384 => 768,
        }
    }

    fn dir(&self) -> PathBuf {
        model_root().join("embed").join(match self {
            Self::MobileClip2S0 => "mobileclip2_s0",
            Self::MobileClip2S2 => "mobileclip2_s2",
            Self::Siglip2_224 => "siglip2_224",
            Self::Siglip2_384 => "siglip2_384",
        })
    }
}

pub struct EmbedPaths {
    pub model: EmbedModel,
    pub vision: PathBuf,
    pub text: PathBuf,
    pub tokenizer: PathBuf,
}

impl EmbedPaths {
    pub fn for_model(model: EmbedModel) -> Self {
        let dir = model.dir();
        let text = match model {
            EmbedModel::Siglip2_224 | EmbedModel::Siglip2_384 => {
                let fp = dir.join("text_model.onnx");
                if fp.exists() {
                    fp
                } else {
                    dir.join("text_model_quantized.onnx")
                }
            }
            _ => dir.join("text_model.onnx"),
        };
        Self {
            model,
            vision: dir.join("vision_model.onnx"),
            text,
            tokenizer: dir.join("tokenizer.json"),
        }
    }
}

impl Default for EmbedPaths {
    fn default() -> Self {
        Self::for_model(EmbedModel::default())
    }
}

enum Tok {
    Siglip(Box<Tokenizer>),
    Clip(Box<ClipTokenizer>),
}

pub struct Embedder {
    vision: Session,
    text: Session,
    tok: Tok,
    model: EmbedModel,
    ep: Ep,
    img_buf: Vec<f32>,
    ids: Vec<i64>,
}

impl Embedder {
    pub fn new(paths: &EmbedPaths, ep: Ep) -> Result<Self> {
        let model = paths.model;
        let size = model.image_size();
        let vsize = format!("1x3x{size}x{size}");
        let tlen = if model.is_clip() {
            CLIP_LEN
        } else {
            SIGLIP_LEN
        };
        let tsize = format!("1x{tlen}");
        let vision_profiles = [InputProfile {
            name: "pixel_values".into(),
            min: vsize.clone(),
            opt: vsize.clone(),
            max: vsize,
        }];
        let text_profiles = [InputProfile {
            name: "input_ids".into(),
            min: tsize.clone(),
            opt: tsize.clone(),
            max: tsize,
        }];
        let (vision, vision_ep) = load_session(
            &paths.vision,
            ep,
            &format!("{model}-vision"),
            &vision_profiles,
        )?;
        let (text, _) = load_session(&paths.text, ep, &format!("{model}-text"), &text_profiles)?;
        let tok = if model.is_clip() {
            Tok::Clip(Box::new(ClipTokenizer::load(&paths.tokenizer)?))
        } else {
            Tok::Siglip(Box::new(Tokenizer::load(&paths.tokenizer)?))
        };
        Ok(Self {
            vision,
            text,
            tok,
            model,
            ep: vision_ep,
            img_buf: vec![0.0; 3 * size * size],
            ids: Vec::with_capacity(tlen),
        })
    }

    pub fn default_paths(ep: Ep) -> Result<Self> {
        Self::new(&EmbedPaths::default(), ep)
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    pub fn model(&self) -> EmbedModel {
        self.model
    }

    pub fn warmup(&mut self) -> Result<()> {
        let img = Rgba::filled(32, 32, [255, 255, 255, 255]);
        self.image(&[img])?;
        self.text(&["test"])?;
        Ok(())
    }

    fn preprocess(&mut self, crop: &Rgba) {
        let size = self.model.image_size();
        let rect = Rect::new(0, 0, crop.width as i32, crop.height as i32);
        let (norm, center): (&Norm, bool) = if self.model.is_clip() {
            (&RGB_UNIT, true)
        } else {
            (&RGB_HALF, false)
        };
        if center {
            draw_shortest_center_crop(crop, rect, size, norm, &mut self.img_buf, 0);
        } else {
            draw_resized(
                crop,
                rect,
                size,
                size,
                size,
                size * size,
                0,
                norm,
                &mut self.img_buf,
            );
        }
    }

    pub fn image(&mut self, crops: &[Rgba]) -> Result<Vec<Vec<f32>>> {
        let size = self.model.image_size();
        let dim = self.model.dim();
        let mut out = Vec::with_capacity(crops.len());
        for crop in crops {
            self.preprocess(crop);
            let input = TensorRef::from_array_view((
                [1usize, 3, size, size],
                &self.img_buf[..3 * size * size],
            ))?;
            let outputs = self.vision.run(ort::inputs![input])?;
            let out_val = outputs
                .get("pooler_output")
                .or_else(|| outputs.get("image_embeds"))
                .ok_or_else(|| EyesError::Model("vision output missing".into()))?;
            let (shape, data) = out_val.try_extract_tensor::<f32>()?;
            if data.len() < dim || shape.len() != 2 {
                return Err(EyesError::Model(format!("vision shape {shape:?}")));
            }
            let mut v = data[..dim].to_vec();
            normalize(&mut v);
            out.push(v);
        }
        Ok(out)
    }

    pub fn image_frame(&mut self, frame: &Rgba, rects: &[Rect]) -> Result<Vec<Vec<f32>>> {
        let crops: Vec<Rgba> = rects.iter().map(|r| frame.crop(*r)).collect();
        self.image(&crops)
    }

    pub fn text<S: AsRef<str>>(&mut self, words: &[S]) -> Result<Vec<Vec<f32>>> {
        let dim = self.model.dim();
        let mut out = Vec::with_capacity(words.len());
        for word in words {
            self.ids = match &self.tok {
                Tok::Siglip(t) => t.encode(word.as_ref(), SIGLIP_LEN),
                Tok::Clip(t) => t.encode(word.as_ref(), CLIP_LEN),
            };
            let input = TensorRef::from_array_view(([1usize, self.ids.len()], &self.ids[..]))?;
            let outputs = self.text.run(ort::inputs![input])?;
            let out_val = outputs
                .get("pooler_output")
                .or_else(|| outputs.get("text_embeds"))
                .ok_or_else(|| EyesError::Model("text output missing".into()))?;
            let (shape, data) = out_val.try_extract_tensor::<f32>()?;
            if data.len() < dim || shape.len() != 2 {
                return Err(EyesError::Model(format!("text shape {shape:?}")));
            }
            let mut v = data[..dim].to_vec();
            normalize(&mut v);
            out.push(v);
        }
        Ok(out)
    }

    pub fn icon_for_word<S: AsRef<str>>(
        &mut self,
        word: S,
        crops: &[Rgba],
    ) -> Result<Vec<(usize, f32)>> {
        let t = self.text(&[word])?;
        let images = self.image(crops)?;
        let mut ranked = rank_icons(&t[0], &images);
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        Ok(ranked)
    }
}

pub fn rank_icons(text_embed: &[f32], images: &[Vec<f32>]) -> Vec<(usize, f32)> {
    images
        .iter()
        .enumerate()
        .map(|(i, e)| (i, cosine(text_embed, e)))
        .collect()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0f32;
    let n = a.len().min(b.len());
    for i in 0..n {
        dot += a[i] * b[i];
    }
    dot
}

fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}
