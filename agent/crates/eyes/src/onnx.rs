use crate::{Detector, decode, letterbox, nms};
use dome_core::{Rect, Result};
use image::RgbImage;
use ort::{ep, session::Session, value::Tensor};
use std::sync::Mutex;

pub struct Yolo { s: Mutex<Session>, pub conf: f32, pub size: u32 }

impl Yolo {
    pub fn load(path: &str) -> Result<Self> {
        let e = |e: ort::Error| anyhow::anyhow!("onnx: {e}");
        let env = ort::init().with_execution_providers([ep::CUDA::default().build()]).build().map_err(e)?;
        let s = Session::builder(&env).map_err(e)?.commit_from_file(path).map_err(e)?;
        Ok(Yolo { s: Mutex::new(s), conf: 0.05, size: 640 })
    }
}

impl Detector for Yolo {
    fn detect(&self, img: &RgbImage) -> Result<Vec<(Rect, f32)>> {
        let (t, scale, pad) = letterbox(img, self.size);
        let input = Tensor::from_array(([1usize, 3, self.size as usize, self.size as usize], t))?;
        let mut s = self.s.lock().unwrap();
        let out = s.run(ort::inputs![input])?;
        let (shape, data) = out[0].try_extract_tensor::<f32>()?;
        let n = shape[2] as usize;
        Ok(nms(decode(data, n, self.conf, scale, pad), 0.7))
    }
}
