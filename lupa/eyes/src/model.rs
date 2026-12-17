use std::fmt;
use std::path::{Path, PathBuf};

use ort::environment::Environment;
use ort::ep;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;

use crate::error::{EyesError, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ep {
    #[default]
    Auto,
    TensorRt,
    Cuda,
    Cpu,
}

impl fmt::Display for Ep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::TensorRt => "tensorrt",
            Self::Cuda => "cuda",
            Self::Cpu => "cpu",
        })
    }
}

impl Ep {
    pub fn from_env() -> Self {
        match std::env::var("LUPA_EYES_EP")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "trt" | "tensorrt" => Self::TensorRt,
            "cuda" => Self::Cuda,
            "cpu" => Self::Cpu,
            _ => Self::Auto,
        }
    }
}

pub struct InputProfile {
    pub name: String,
    pub min: String,
    pub opt: String,
    pub max: String,
}

pub(crate) fn ort_env() -> Result<Environment> {
    lupa_ortenv::env()
        .cloned()
        .map_err(EyesError::Model)
}

fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")
        });
    base.join("lupa").join("trt")
}

fn trt_present() -> bool {
    if [
        "/opt/tensorrt-10/lib/libnvinfer.so.10",
        "/usr/lib/libnvinfer.so.10",
        "/usr/lib/x86_64-linux-gnu/libnvinfer.so.10",
    ]
    .iter()
    .any(|p| Path::new(p).exists())
    {
        return true;
    }
    std::env::var_os("LD_LIBRARY_PATH").is_some_and(|v| {
        std::env::split_paths(&v).any(|d| d.join("libnvinfer.so.10").exists())
    })
}

fn candidates(requested: Ep) -> Vec<Ep> {
    match requested {
        Ep::Auto => {
            let mut v = Vec::new();
            if trt_present() {
                v.push(Ep::TensorRt);
            }
            v.push(Ep::Cuda);
            v.push(Ep::Cpu);
            v
        }
        ep => vec![ep],
    }
}

fn try_session(
    model: &Path,
    ep: Ep,
    prefix: &str,
    profiles: &[InputProfile],
    threads: usize,
) -> Result<Session> {
    let env = ort_env()?;
    let mut builder = Session::builder(&env)?;
    builder = match ep {
        Ep::TensorRt => {
            let dir = cache_dir();
            std::fs::create_dir_all(&dir)?;
            let mut trt = ep::TensorRT::default()
                .with_fp16(true)
                .with_max_workspace_size(2_000_000_000)
                .with_min_subgraph_size(1)
                .with_engine_cache(true)
                .with_engine_cache_path(dir.to_string_lossy())
                .with_engine_cache_prefix(prefix)
                .with_timing_cache(true)
                .with_timing_cache_path(dir.to_string_lossy());
            for p in profiles {
                trt = trt
                    .with_profile_min_shapes(format!("{}:{}", p.name, p.min))
                    .with_profile_opt_shapes(format!("{}:{}", p.name, p.opt))
                    .with_profile_max_shapes(format!("{}:{}", p.name, p.max));
            }
            builder.with_execution_providers([trt.build().error_on_failure()])?
        }
        Ep::Cuda => builder.with_execution_providers([ep::CUDA::default()
            .with_device_id(0)
            .build()
            .error_on_failure()])?,
        Ep::Cpu => builder.with_intra_threads(threads)?,
        Ep::Auto => unreachable!(),
    };
    builder = builder.with_optimization_level(GraphOptimizationLevel::All)?;
    let session = builder.commit_from_file(model).map_err(|e| {
        EyesError::Model(format!("{} ({ep}): {e}", model.display()))
    })?;
    Ok(session)
}

pub(crate) fn load_session(
    model: &Path,
    requested: Ep,
    prefix: &str,
    profiles: &[InputProfile],
) -> Result<(Session, Ep)> {
    if !model.exists() {
        return Err(EyesError::Model(format!(
            "missing model {}",
            model.display()
        )));
    }
    let mut last = None;
    for ep in candidates(requested) {
        match try_session(model, ep, prefix, profiles, 2) {
            Ok(s) => return Ok((s, ep)),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| EyesError::Model(format!("no execution provider for {}", model.display()))))
}
