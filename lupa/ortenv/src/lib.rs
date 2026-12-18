use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};

const CTX_VERSION: u32 = 1;
const KEY_BUILDER_OPTIMIZATION_LEVEL: u8 = 2;
const TRT_BUILDER_OPTIMIZATION_LEVEL: u8 = 2;
const MIN_CUDA_FREE_MB: u64 = 1536;
const MIN_TRT_FREE_MB: u64 = 512;
const MIN_TRT_BUILD_FREE_MB: u64 = 1536;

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
    pub fn from_env_var(name: &str) -> Self {
        match std::env::var(name)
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

    pub fn from_env() -> Self {
        if std::env::var("LUPA_EYES_EP").is_ok_and(|value| !value.is_empty()) {
            return Self::from_env_var("LUPA_EYES_EP");
        }
        Self::from_env_var("LUPA_EARS_EP")
    }

    pub fn candidates(self, tensorrt: bool) -> Vec<Self> {
        match self {
            Self::Cpu => vec![Self::Cpu],
            Self::TensorRt => {
                if tensorrt {
                    vec![Self::TensorRt]
                } else {
                    vec![Self::Cuda, Self::Cpu]
                }
            }
            Self::Cuda => vec![Self::Cuda, Self::Cpu],
            Self::Auto => {
                let mut candidates = Vec::new();
                if tensorrt && trt_present() {
                    candidates.push(Self::TensorRt);
                }
                candidates.push(Self::Cuda);
                candidates.push(Self::Cpu);
                candidates
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct InputProfile {
    pub name: String,
    pub min: String,
    pub opt: String,
    pub max: String,
}

pub struct LoadOptions<'a> {
    pub threads: Option<usize>,
    pub optimization: GraphOptimizationLevel,
    pub prefix: &'a str,
    pub profiles: &'a [InputProfile],
    pub tensorrt: bool,
    pub parallel_execution: Option<bool>,
    pub config_entries: &'a [(&'a str, &'a str)],
}

fn ensure_provider_libs() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    if dir.join("libonnxruntime_providers_shared.so").exists() {
        return;
    }
    let mut search = dir.to_path_buf();
    let mut found = None;
    for _ in 0..6 {
        if search.join("libonnxruntime_providers_shared.so").exists() {
            found = Some(search);
            break;
        }
        if !search.pop() {
            break;
        }
    }
    let Some(src) = found else {
        return;
    };
    let Ok(entries) = fs::read_dir(&src) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with("libonnxruntime_providers") && name_str.ends_with(".so") {
            let dst = dir.join(&name);
            if !dst.exists() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(entry.path(), &dst);
            }
        }
    }
}

fn cache_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("lupa-data")
        .join("cache")
        .join("trt")
}

fn fp16_enabled() -> bool {
    std::env::var_os("LUPA_TRT_FP32").is_none()
}

type FreeGpuCache = Mutex<Option<(Instant, Option<u64>)>>;

fn free_gpu_mb() -> Option<u64> {
    static CACHE: OnceLock<FreeGpuCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((at, value)) = *guard
        && at.elapsed() < Duration::from_secs(1)
    {
        return value;
    }
    let value = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.trim().parse::<u64>().ok())
                .min()
        });
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), value));
    }
    value
}

fn skip_reason(candidate: Ep, cached: bool) -> Option<String> {
    skip_reason_for(candidate, free_gpu_mb()?, cached)
}

fn skip_reason_for(candidate: Ep, free: u64, cached: bool) -> Option<String> {
    let threshold = match candidate {
        Ep::Cuda => MIN_CUDA_FREE_MB,
        Ep::TensorRt if cached => MIN_TRT_FREE_MB,
        Ep::TensorRt => MIN_TRT_BUILD_FREE_MB,
        Ep::Cpu | Ep::Auto => return None,
    };
    (free < threshold).then(|| {
        format!(
            "{candidate} skipped: {free} MiB free GPU memory, need at least {threshold} MiB"
        )
    })
}

fn profile_shapes(profiles: &[InputProfile], pick: impl Fn(&InputProfile) -> &str) -> Option<String> {
    if profiles.is_empty() {
        return None;
    }
    Some(
        profiles
            .iter()
            .map(|profile| format!("{}:{}", profile.name, pick(profile)))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn trt_present() -> bool {
    if [
        "/opt/tensorrt-10/lib/libnvinfer.so.10",
        "/usr/lib/libnvinfer.so.10",
        "/usr/lib/x86_64-linux-gnu/libnvinfer.so.10",
    ]
    .iter()
    .any(|path| Path::new(path).exists())
    {
        return true;
    }
    std::env::var_os("LD_LIBRARY_PATH")
        .is_some_and(|value| {
            std::env::split_paths(&value).any(|dir| dir.join("libnvinfer.so.10").exists())
        })
}

static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

pub fn env() -> Result<&'static Environment, String> {
    ENV.get_or_init(|| {
        ensure_provider_libs();
        let mut builder = ort::init().with_name("lupa").with_telemetry(false);
        if std::env::var_os("LUPA_ORT_LOG").is_some() {
            builder = builder.with_logger(std::sync::Arc::new(
                |level, category, id, location, message| {
                    eprintln!("ort[{level:?}] {category} {id} {location}: {message}");
                },
            ));
        }
        builder.build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}

enum TrtCache<'a> {
    Normal,
    Dump(&'a Path),
}

fn make_builder(
    env: &Environment,
    candidate: Ep,
    options: &LoadOptions<'_>,
    overrides: &[(&str, i64)],
    trt_cache: TrtCache<'_>,
) -> Result<SessionBuilder, String> {
    let mut builder = Session::builder(env).map_err(|error| error.to_string())?;
    builder = match candidate {
        Ep::TensorRt => {
            let dir = cache_dir();
            fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
            let mut trt = ep::TensorRT::default()
                .with_fp16(fp16_enabled())
                .with_max_workspace_size(256_000_000)
                .with_min_subgraph_size(1)
                .with_builder_optimization_level(TRT_BUILDER_OPTIMIZATION_LEVEL)
                .with_timing_cache(true)
                .with_timing_cache_path(dir.to_string_lossy())
                .with_detailed_build_log(std::env::var_os("LUPA_TRT_LOG").is_some());
            trt = match trt_cache {
                TrtCache::Normal => trt
                    .with_engine_cache(true)
                    .with_engine_cache_path(dir.to_string_lossy())
                    .with_engine_cache_prefix(options.prefix),
                TrtCache::Dump(ctx_path) => trt
                    .with_engine_cache(true)
                    .with_engine_cache_path(".")
                    .with_engine_cache_prefix(options.prefix)
                    .with_dump_ep_context_model(true)
                    .with_ep_context_file_path(ctx_path.to_string_lossy())
                    .with_ep_context_embed_mode(0),
            };
            if let Some(shapes) = profile_shapes(options.profiles, |profile| profile.min.as_str()) {
                trt = trt.with_profile_min_shapes(shapes);
            }
            if let Some(shapes) = profile_shapes(options.profiles, |profile| profile.opt.as_str()) {
                trt = trt.with_profile_opt_shapes(shapes);
            }
            if let Some(shapes) = profile_shapes(options.profiles, |profile| profile.max.as_str()) {
                trt = trt.with_profile_max_shapes(shapes);
            }
            builder
                .with_execution_providers([trt.build().error_on_failure()])
                .map_err(|error| error.to_string())?
        }
        Ep::Cuda => builder
            .with_execution_providers([ep::CUDA::default()
                .with_device_id(0)
                .build()
                .error_on_failure()])
            .map_err(|error| error.to_string())?,
        Ep::Cpu => match options.threads {
            Some(threads) => builder
                .with_intra_threads(threads)
                .map_err(|error| error.to_string())?,
            None => builder,
        },
        Ep::Auto => unreachable!("auto is not a concrete execution provider"),
    };
    for &(name, size) in overrides {
        builder = builder
            .with_dimension_override(name, size)
            .map_err(|error| error.to_string())?;
    }
    builder = builder
        .with_optimization_level(options.optimization)
        .map_err(|error| error.to_string())?;
    if let Some(parallel) = options.parallel_execution {
        builder = builder
            .with_parallel_execution(parallel)
            .map_err(|error| error.to_string())?;
    }
    for (key, value) in options.config_entries {
        builder = builder
            .with_config_entry(*key, *value)
            .map_err(|error| error.to_string())?;
    }
    Ok(builder)
}

fn safe_prefix(prefix: &str) -> String {
    let cleaned: String = prefix
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "model".into()
    } else {
        cleaned
    }
}

fn context_paths(
    model: &Path,
    options: &LoadOptions<'_>,
    overrides: &[(&str, i64)],
) -> Option<(PathBuf, PathBuf)> {
    if overrides.is_empty() {
        return None;
    }
    let meta = fs::metadata(model).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut hasher = DefaultHasher::new();
    CTX_VERSION.hash(&mut hasher);
    options.prefix.hash(&mut hasher);
    model.to_string_lossy().hash(&mut hasher);
    meta.len().hash(&mut hasher);
    modified.hash(&mut hasher);
    fp16_enabled().hash(&mut hasher);
    KEY_BUILDER_OPTIMIZATION_LEVEL.hash(&mut hasher);
    overrides.hash(&mut hasher);
    for profile in options.profiles {
        profile.name.hash(&mut hasher);
        profile.min.hash(&mut hasher);
        profile.opt.hash(&mut hasher);
        profile.max.hash(&mut hasher);
    }
    let dir = cache_dir()
        .join("ctx")
        .join(format!("{}-{:016x}", safe_prefix(options.prefix), hasher.finish()));
    let ctx = dir.join("ctx.onnx");
    Some((dir, ctx))
}

fn context_ready(ctx_path: &Path) -> bool {
    if !ctx_path.is_file() {
        return false;
    }
    let Some(dir) = ctx_path.parent() else {
        return false;
    };
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with(".engine")
        })
    })
}

fn engine_cached(prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    fs::read_dir(cache_dir()).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(prefix)
                && name.as_bytes().get(prefix.len()) == Some(&b'_')
                && name.ends_with(".engine")
        })
    })
}

pub fn load_session(
    requested: Ep,
    options: LoadOptions<'_>,
    mut commit: impl FnMut(SessionBuilder) -> Result<Session, String>,
) -> Result<(Session, Ep), String> {
    let env = env()?;
    let mut last = None;
    for candidate in requested.candidates(options.tensorrt) {
        let cached = if candidate == Ep::TensorRt {
            engine_cached(options.prefix)
        } else {
            true
        };
        if let Some(reason) = skip_reason(candidate, cached) {
            last = Some(reason);
            continue;
        }
        match make_builder(env, candidate, &options, &[], TrtCache::Normal) {
            Ok(builder) => match commit(builder) {
                Ok(session) => return Ok((session, candidate)),
                Err(error) => last = Some(error),
            },
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| "no execution provider".into()))
}

pub fn load_file_session_with_overrides(
    requested: Ep,
    options: LoadOptions<'_>,
    model: &Path,
    overrides: &[(&str, i64)],
) -> Result<(Session, Ep), String> {
    let env = env()?;
    let mut last = None;
    let mut candidates = requested.candidates(options.tensorrt);
    if requested == Ep::TensorRt && !candidates.contains(&Ep::Cpu) {
        candidates.push(Ep::Cpu);
    }
    for candidate in candidates {
        let context = if candidate == Ep::TensorRt {
            context_paths(model, &options, overrides)
        } else {
            None
        };
        let cached = match (candidate, &context) {
            (Ep::TensorRt, Some((_, ctx))) => context_ready(ctx),
            (Ep::TensorRt, None) => engine_cached(options.prefix),
            _ => true,
        };
        if let Some(reason) = skip_reason(candidate, cached) {
            last = Some(reason);
            continue;
        }
        if let Some((dir, ctx)) = context {
            if context_ready(&ctx) {
                match make_builder(env, Ep::TensorRt, &options, overrides, TrtCache::Normal)
                    .and_then(|mut builder| {
                        builder
                            .commit_from_file(&ctx)
                            .map_err(|error| error.to_string())
                    })
                {
                    Ok(session) => return Ok((session, Ep::TensorRt)),
                    Err(error) => {
                        if error.contains("can't find engine cache")
                            || error.contains("could not deserialize engine")
                            || error.contains("not a valid EP Context node")
                        {
                            let _ = fs::remove_dir_all(&dir);
                        }
                        last = Some(error);
                        continue;
                    }
                }
            }
            let _ = fs::remove_dir_all(&dir);
            if let Err(error) = fs::create_dir_all(&dir) {
                last = Some(error.to_string());
                continue;
            }
            match make_builder(
                env,
                Ep::TensorRt,
                &options,
                overrides,
                TrtCache::Dump(&ctx),
            )
            .and_then(|mut builder| {
                builder
                    .commit_from_file(model)
                    .map_err(|error| error.to_string())
            }) {
                Ok(session) => return Ok((session, Ep::TensorRt)),
                Err(error) => last = Some(error),
            }
            continue;
        }
        match make_builder(env, candidate, &options, overrides, TrtCache::Normal).and_then(
            |mut builder| {
                builder
                    .commit_from_file(model)
                    .map_err(|error| error.to_string())
            },
        ) {
            Ok(session) => return Ok((session, candidate)),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| "no execution provider".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_keep_trt_cuda_cpu_order() {
        assert_eq!(Ep::Cpu.candidates(true), vec![Ep::Cpu]);
        assert_eq!(Ep::Auto.candidates(false), vec![Ep::Cuda, Ep::Cpu]);
        assert_eq!(Ep::TensorRt.candidates(false), vec![Ep::Cuda, Ep::Cpu]);
        let auto = Ep::Auto.candidates(true);
        let expected = if trt_present() {
            vec![Ep::TensorRt, Ep::Cuda, Ep::Cpu]
        } else {
            vec![Ep::Cuda, Ep::Cpu]
        };
        assert_eq!(auto, expected);
    }

    #[test]
    fn missing_env_var_defaults_to_auto() {
        assert_eq!(Ep::from_env_var("LUPA_ORTENV_TEST_MISSING"), Ep::Auto);
    }

    #[test]
    fn profile_shapes_join_all_inputs() {
        let profiles = [
            InputProfile {
                name: "images".into(),
                min: "1x3x640x640".into(),
                opt: "1x3x640x640".into(),
                max: "1x3x640x640".into(),
            },
            InputProfile {
                name: "orig_target_sizes".into(),
                min: "1x2".into(),
                opt: "1x2".into(),
                max: "1x2".into(),
            },
        ];
        assert_eq!(
            profile_shapes(&profiles, |p| p.min.as_str()).as_deref(),
            Some("images:1x3x640x640,orig_target_sizes:1x2")
        );
        assert_eq!(profile_shapes(&[], |p| p.min.as_str()), None);
    }

    #[test]
    fn safe_prefix_replaces_separators() {
        assert_eq!(safe_prefix("embed/vision"), "embed_vision");
        assert_eq!(safe_prefix(""), "model");
    }

    #[test]
    fn context_paths_key_off_overrides() {
        let path = std::env::temp_dir().join(format!("lupa-ortenv-{}.onnx", std::process::id()));
        fs::write(&path, b"x").unwrap();
        let options = LoadOptions {
            threads: None,
            optimization: GraphOptimizationLevel::All,
            prefix: "test",
            profiles: &[],
            tensorrt: true,
            parallel_execution: None,
            config_entries: &[],
        };
        assert!(context_paths(&path, &options, &[]).is_none());
        let first = context_paths(&path, &options, &[("batch", 1)])
            .unwrap()
            .1;
        let second = context_paths(&path, &options, &[("batch", 2)])
            .unwrap()
            .1;
        assert_ne!(first, second);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn low_vram_skips_gpu_candidates() {
        assert!(skip_reason_for(Ep::Cuda, MIN_CUDA_FREE_MB - 1, true).is_some());
        assert!(skip_reason_for(Ep::Cuda, MIN_CUDA_FREE_MB, true).is_none());
        assert!(skip_reason_for(Ep::TensorRt, MIN_TRT_FREE_MB - 1, true).is_some());
        assert!(skip_reason_for(Ep::TensorRt, MIN_TRT_FREE_MB, true).is_none());
        assert!(
            skip_reason_for(Ep::TensorRt, MIN_TRT_BUILD_FREE_MB - 1, false).is_some()
        );
        assert!(skip_reason_for(Ep::TensorRt, MIN_TRT_BUILD_FREE_MB, false).is_none());
        assert!(skip_reason_for(Ep::Cpu, 0, true).is_none());
        assert!(skip_reason_for(Ep::Auto, 0, true).is_none());
    }
}
