use crate::{Detector, decode, letterbox, nms};
use dome_core::{Rect, Result};
use image::RgbImage;
use ort::{ep, session::Session, value::Tensor};
use std::{path::PathBuf, sync::{Mutex, OnceLock}};

pub struct Yolo { s: Mutex<Session>, pub conf: f32, pub size: u32 }

fn library() -> PathBuf {
    let system = PathBuf::from("/etc/dome/speech/lib/libonnxruntime.so");
    if cfg!(target_os = "linux") && system.is_file() { return system }
    let own = std::fs::read_dir(dome_core::data_dir().join("speech/lib")).ok().into_iter().flatten().flatten().map(|d| d.path().join("site-packages/onnxruntime/capi"))
        .find_map(|d| std::fs::read_dir(d).ok()?.flatten().map(|f| f.path()).find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("libonnxruntime.so"))));
    own.unwrap_or_else(|| "libonnxruntime.so".into())
}

pub fn open(path: &str) -> Result<Session> {
    let e = |e: ort::Error| anyhow::anyhow!("{path} on the GPU: {e}");
    let gpu = ep::CUDA::default().with_conv_algorithm_search(ep::cuda::ConvAlgorithmSearch::Heuristic).with_conv_max_workspace(false).with_arena_extend_strategy(ep::ArenaExtendStrategy::SameAsRequested).build().error_on_failure();
    static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();
    let env = match ENV.get() {
        Some(env) => env,
        None => {
            let env = ort::init_from(library()).map_err(|e| anyhow::anyhow!("ONNX Runtime: {e}"))?.build().map_err(e)?;
            ENV.get_or_init(|| env)
        }
    };
    Session::builder(env).map_err(e)?.with_execution_providers([gpu]).map_err(|e| anyhow::anyhow!("{path} on the GPU: {e}"))?.commit_from_file(path).map_err(e)
}

impl Yolo {
    pub fn load(path: &str) -> Result<Self> { Ok(Yolo { s: Mutex::new(open(path)?), conf: 0.05, size: 640 }) }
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
