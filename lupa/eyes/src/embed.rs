use std::fmt;
use std::path::PathBuf;

use ort::value::TensorElementType;

use crate::bound::BoundSession;
use crate::model::{Ep, load_bound_session};
use crate::Rect;
use crate::error::{EyesError, Result};
use crate::rgba::{Norm, RGB_HALF, RGB_UNIT, ResizeScratch, Rgba, draw_resized, draw_shortest_center_crop};
use crate::tokenizer::{ClipTokenizer, Tokenizer};

const SIGLIP_LEN: usize = 64;
const CLIP_LEN: usize = 77;

pub const ICON_VOCABULARY: &[(&str, &str)] = &[
    ("edit-delete", "delete"),
    ("edit-cut", "cut"),
    ("edit-paste", "paste"),
    ("system-search", "search"),
    ("document-print", "print"),
    ("list-add", "add"),
    ("dialog-warning", "warning"),
    ("emblem-important", "important"),
    ("media-playback-start", "play"),
    ("media-playback-pause", "pause"),
    ("media-playback-stop", "stop"),
    ("emblem-downloads", "downloads"),
    ("emblem-photos", "photos"),
    ("insert-link", "link"),
    ("insert-text", "text"),
    ("mail-reply-sender", "reply"),
    ("mail-unread", "unread"),
    ("network-vpn", "vpn"),
    ("network-wired", "wired"),
    ("network-wireless", "wireless"),
    ("audio-volume-high", "volume"),
    ("battery-full", "battery"),
    ("camera-photo", "camera"),
    ("go-up", "up"),
    ("go-down", "down"),
    ("go-home", "home"),
    ("format-text-italic", "italic"),
    ("help-faq", "faq"),
    ("dialog-password", "password"),
    ("help-contents", "help"),
    ("emblem-favorite", "favorite"),
    ("edit-copy", "copy"),
];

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
        lupa_core::paths::models().join("embed").join(match self {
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
        let vision_fast = dir.join("vision_model_decomposed.onnx");
        let vision = if vision_fast.exists() {
            vision_fast
        } else {
            dir.join("vision_model.onnx")
        };
        let text_fast = dir.join("text_model_decomposed.onnx");
        let text = if text_fast.exists() {
            text_fast
        } else {
            match model {
                EmbedModel::Siglip2_224 | EmbedModel::Siglip2_384 => {
                    let fp = dir.join("text_model.onnx");
                    if fp.exists() {
                        fp
                    } else {
                        dir.join("text_model_quantized.onnx")
                    }
                }
                _ => dir.join("text_model.onnx"),
            }
        };
        Self {
            model,
            vision,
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
    vision: BoundSession,
    text: BoundSession,
    tok: Tok,
    model: EmbedModel,
    ep: Ep,
    resize: ResizeScratch,
}

impl Embedder {
    pub fn new(paths: &EmbedPaths, ep: Ep) -> Result<Self> {
        let model = paths.model;
        let size = model.image_size();
        let tlen = if model.is_clip() {
            CLIP_LEN
        } else {
            SIGLIP_LEN
        };
        let embed_ep = if ep == Ep::Cuda && std::env::var_os("LUPA_EYES_EMBED_CUDA").is_none() {
            Ep::Auto
        } else {
            ep
        };
        let vision_out = if model.is_clip() {
            "image_embeds"
        } else {
            "pooler_output"
        };
        let text_out = if model.is_clip() {
            "text_embeds"
        } else {
            "pooler_output"
        };
        let vision_dims: Vec<(&str, i64)> = if model.is_clip() {
            vec![("batch", 1)]
        } else {
            vec![
                ("batch_size", 1),
                ("num_channels", 3),
                ("height", size as i64),
                ("width", size as i64),
            ]
        };
        let text_dims: Vec<(&str, i64)> = if model.is_clip() {
            vec![("batch", 1)]
        } else {
            vec![("batch_size", 1), ("sequence_length", tlen as i64)]
        };
        let dim = model.dim();
        let (vision, vision_ep) = load_bound_session(
            &paths.vision,
            embed_ep,
            &format!("{model}-vision"),
            &vision_dims,
            &[(
                "pixel_values",
                TensorElementType::Float32,
                &[1, 3, size, size],
            )],
            &[(vision_out, TensorElementType::Float32, &[1, dim])],
        )?;
        let (text, _) = load_bound_session(
            &paths.text,
            embed_ep,
            &format!("{model}-text"),
            &text_dims,
            &[("input_ids", TensorElementType::Int64, &[1, tlen])],
            &[(text_out, TensorElementType::Float32, &[1, dim])],
        )?;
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
            resize: ResizeScratch::new(),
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

    fn preprocess(&mut self, crop: &Rgba) -> Result<()> {
        let size = self.model.image_size();
        let rect = Rect::new(0, 0, crop.width as i32, crop.height as i32);
        let (norm, center): (&Norm, bool) = if self.model.is_clip() {
            (&RGB_UNIT, true)
        } else {
            (&RGB_HALF, false)
        };
        let buf = self.vision.input_f32_mut(0)?;
        if center {
            draw_shortest_center_crop(crop, rect, size, norm, buf, 0);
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
                buf,
                &mut self.resize,
            );
        }
        Ok(())
    }

    pub fn image(&mut self, crops: &[Rgba]) -> Result<Vec<Vec<f32>>> {
        let dim = self.model.dim();
        let out_name = if self.model.is_clip() {
            "image_embeds"
        } else {
            "pooler_output"
        };
        let mut out = Vec::with_capacity(crops.len());
        for crop in crops {
            self.preprocess(crop)?;
            let outputs = self.vision.run()?;
            let out_val = outputs
                .get(out_name)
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

    pub fn image_frame_without_text(
        &mut self,
        frame: &Rgba,
        rects: &[Rect],
        texts: &[Option<&str>],
    ) -> Result<Vec<(usize, Vec<f32>)>> {
        let mut indices = Vec::with_capacity(rects.len());
        let mut crops = Vec::with_capacity(rects.len());
        for (index, rect) in rects.iter().enumerate() {
            if !needs_embedding(texts, index) {
                continue;
            }
            indices.push(index);
            crops.push(frame.crop(*rect));
        }
        let images = self.image(&crops)?;
        Ok(indices.into_iter().zip(images).collect())
    }

    pub fn text<S: AsRef<str>>(&mut self, words: &[S]) -> Result<Vec<Vec<f32>>> {
        let dim = self.model.dim();
        let out_name = if self.model.is_clip() {
            "text_embeds"
        } else {
            "pooler_output"
        };
        let mut out = Vec::with_capacity(words.len());
        for word in words {
            let ids = match &self.tok {
                Tok::Siglip(t) => t.encode(word.as_ref(), SIGLIP_LEN),
                Tok::Clip(t) => t.encode(word.as_ref(), CLIP_LEN),
            };
            {
                let input = self.text.input_i64_mut(0)?;
                let n = input.len().min(ids.len());
                input[..n].copy_from_slice(&ids[..n]);
            }
            let outputs = self.text.run()?;
            let out_val = outputs
                .get(out_name)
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

fn needs_embedding(texts: &[Option<&str>], index: usize) -> bool {
    !texts
        .get(index)
        .and_then(|text| *text)
        .is_some_and(|text| !text.is_empty())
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

#[cfg(test)]
mod tests {
    use super::needs_embedding;

    #[test]
    fn skips_elements_with_text() {
        let texts = [Some("Save"), Some(""), None];
        assert!(!needs_embedding(&texts, 0));
        assert!(needs_embedding(&texts, 1));
        assert!(needs_embedding(&texts, 2));
        assert!(needs_embedding(&texts, 3));
    }
}
