use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::benches::app::{harness_script, kill_other_apps, spawn_app_env_with};
use crate::benches::input::{SANDBOX_ENV, sandbox_guard};
use crate::gpu::GpuLock;
use crate::hands::tool_available;
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const SAMPLES: usize = 60;
const WARMUP: usize = 8;
const HARNESS_SECONDS: f64 = 45.0;
const TRACE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureMode {
    Runtime,
    Cpu,
}

impl CaptureMode {
    fn tag(self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::Cpu => "cpu",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Runtime => {
                "Capture tile batch to ElementIndex update (dark GTK window, pixels, runtime EP)"
            }
            Self::Cpu => {
                "Capture tile batch to ElementIndex update (dark GTK window, pixels, CPU fallback)"
            }
        }
    }

    fn results(self) -> &'static OnceLock<CaptureResults> {
        match self {
            Self::Runtime => &RUNTIME_RESULTS,
            Self::Cpu => &CPU_RESULTS,
        }
    }
}

#[derive(Default)]
struct CaptureResults {
    samples: Vec<f64>,
    note: String,
    error: Option<String>,
}

static RUNTIME_RESULTS: OnceLock<CaptureResults> = OnceLock::new();
static CPU_RESULTS: OnceLock<CaptureResults> = OnceLock::new();

fn skip_reason() -> Option<String> {
    if let Err(reason) = sandbox_guard(std::env::var(SANDBOX_ENV).ok().as_deref()) {
        return Some(reason.into());
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .filter(|value| !value.is_empty())
        .is_none()
    {
        return Some("HYPRLAND_INSTANCE_SIGNATURE not set".into());
    }
    if let Err(error) = lupa_hands::resolve_socket_path() {
        return Some(format!("plugin socket missing: {error}"));
    }
    if let Err(error) = crate::benches::app::app_binary() {
        return Some(error);
    }
    if let Err(error) = crate::benches::idle::engine_binary() {
        return Some(error);
    }
    for tool in ["python3", "hyprctl"] {
        if !tool_available(tool) {
            return Some(format!("{tool} not found"));
        }
    }
    let script = harness_script();
    if !script.is_file() {
        return Some(format!("game harness missing: {}", script.display()));
    }
    crate::benches::eyes::missing_engine_models()
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn parse_trace(path: &Path) -> Vec<(bool, f64)> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let _window = fields.next()?;
            let full = fields.next()?.parse::<u8>().ok()? != 0;
            let ms = fields.next()?.parse::<f64>().ok()?;
            ms.is_finite().then_some((full, ms))
        })
        .collect()
}

fn measure(mode: CaptureMode) -> CaptureResults {
    let mut results = CaptureResults::default();
    if let Err(error) = GpuLock::hold() {
        results.error = Some(format!("gpu lock: {error}"));
        return results;
    }
    let tag = format!("lupa-bench-capture-{}-{}", mode.tag(), std::process::id());
    let trace_path = std::env::temp_dir().join(format!("{tag}.trace"));
    let log_path = std::env::temp_dir().join(format!("{tag}.jsonl"));
    let _ = fs::remove_file(&trace_path);
    let _ = fs::remove_file(&log_path);
    let harness = Command::new("python3")
        .arg(harness_script())
        .arg("2048")
        .arg("--log")
        .arg(&log_path)
        .arg("--seed")
        .arg("1")
        .arg("--duration")
        .arg(HARNESS_SECONDS.to_string())
        .arg("--perception")
        .arg("pixels")
        .env("GTK_THEME", "Adwaita:dark")
        .env("NO_AT_BRIDGE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(child) = harness else {
        results.error = Some("harness spawn failed".into());
        return results;
    };
    let _harness = ChildGuard(child);
    let harness_deadline = Instant::now() + Duration::from_secs(5);
    while fs::read_to_string(&log_path)
        .map(|text| !text.contains("\"started\""))
        .unwrap_or(true)
    {
        if Instant::now() >= harness_deadline {
            results.error = Some("harness did not start".into());
            return results;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let trace_arg = trace_path.to_string_lossy().into_owned();
    let keep_trace = std::env::var_os("LUPA_BENCH_KEEP_TRACE").is_some();
    let engine_trace_path = trace_path.with_extension("engine");
    let engine_trace_arg = engine_trace_path.to_string_lossy().into_owned();
    let mut extra = vec![("LUPA_BENCH_CAPTURE_TRACE", trace_arg.as_str())];
    if keep_trace {
        extra.push(("LUPA_BENCH_ENGINE_TRACE", engine_trace_arg.as_str()));
    }
    if mode == CaptureMode::Cpu {
        extra.extend([
            ("LUPA_EYES_EP", "cpu"),
            ("LUPA_EARS_EP", "cpu"),
            ("LUPA_VRAM_BUDGET_MB", "0"),
            ("CUDA_VISIBLE_DEVICES", ""),
        ]);
    }
    let unset: &[&str] = if mode == CaptureMode::Runtime {
        &[
            "LUPA_EYES_EP",
            "LUPA_EARS_EP",
            "LUPA_VRAM_BUDGET_MB",
            "CUDA_VISIBLE_DEVICES",
        ]
    } else {
        &[]
    };
    let mut app = match spawn_app_env_with(None, &extra, unset) {
        Ok(app) => app,
        Err(error) => {
            results.error = Some(error);
            return results;
        }
    };
    let deadline = Instant::now() + TRACE_TIMEOUT;
    let needed = WARMUP + SAMPLES;
    let mut last_kill = Instant::now();
    loop {
        let entries = parse_trace(&trace_path);
        if entries.len() >= needed {
            let steady: Vec<f64> = entries
                .iter()
                .filter(|(full, _)| !*full)
                .skip(WARMUP)
                .map(|(_, ms)| *ms)
                .collect();
            if steady.len() >= SAMPLES {
                results.samples = steady[steady.len() - SAMPLES..].to_vec();
                results.note = format!(
                    "{} steady batches from capture tile batch to ElementIndex update; warmup {WARMUP}; dropped {} full invalidations",
                    results.samples.len(),
                    entries.iter().filter(|(full, _)| *full).count()
                );
                break;
            }
        }
        if entries.len() < WARMUP && last_kill.elapsed() >= Duration::from_millis(100) {
            kill_other_apps(app.pid());
            last_kill = Instant::now();
        }
        if Instant::now() >= deadline {
            let log = fs::read_to_string(app.log_path()).unwrap_or_default();
            let tail: String = log.chars().rev().take(4000).collect::<String>().chars().rev().collect();
            results.error = Some(format!(
                "capture trace timeout: {} entries; app log: {}",
                parse_trace(&trace_path).len(),
                tail.replace('\n', " | ")
            ));
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    app.kill();
    if keep_trace {
        eprintln!("capture trace: {}", trace_path.display());
        eprintln!("engine trace: {}", engine_trace_path.display());
    } else {
        let _ = fs::remove_file(&trace_path);
        let _ = fs::remove_file(&log_path);
        let _ = fs::remove_file(&engine_trace_path);
    }
    results
}

fn results(mode: CaptureMode) -> &'static CaptureResults {
    mode.results().get_or_init(|| measure(mode))
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn run_mode(mode: CaptureMode, recorder: &mut Recorder) -> Result<(), String> {
    let result = results(mode);
    if let Some(error) = &result.error {
        return Err(error.clone());
    }
    for sample in &result.samples {
        recorder.record(*sample);
    }
    Ok(())
}

fn details(mode: CaptureMode) -> DetailTable {
    let result = results(mode);
    let stats = stats_of(&result.samples);
    DetailTable {
        title: mode.title().to_owned(),
        headers: vec![
            "samples".into(),
            "p50 ms".into(),
            "p99 ms".into(),
            "max ms".into(),
        ],
        rows: vec![vec![
            result.samples.len().to_string(),
            format!("{:.3}", stats.p50),
            format!("{:.3}", stats.p99),
            format!("{:.3}", stats.max),
        ]],
        note: result
            .error
            .clone()
            .unwrap_or_else(|| result.note.clone()),
    }
}

pub struct EyesCaptureToIndex;

impl Bench for EyesCaptureToIndex {
    fn id(&self) -> &'static str {
        "eyes.capture_to_index"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        let _ = run_mode(CaptureMode::Runtime, recorder);
    }

    fn run_checked(&self, recorder: &mut Recorder) -> Result<(), String> {
        run_mode(CaptureMode::Runtime, recorder)
    }

    fn details(&self) -> Option<DetailTable> {
        Some(details(CaptureMode::Runtime))
    }
}

pub struct EyesCaptureToIndexCpu;

impl Bench for EyesCaptureToIndexCpu {
    fn id(&self) -> &'static str {
        "eyes.capture_to_index.cpu"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        let _ = run_mode(CaptureMode::Cpu, recorder);
    }

    fn run_checked(&self, recorder: &mut Recorder) -> Result<(), String> {
        run_mode(CaptureMode::Cpu, recorder)
    }

    fn details(&self) -> Option<DetailTable> {
        Some(details(CaptureMode::Cpu))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_trace_lines_and_skips_garbage() {
        let path = std::env::temp_dir().join(format!(
            "lupa-capture-trace-test-{}.txt",
            std::process::id()
        ));
        fs::write(
            &path,
            "4242 1 12.500000\nbad\n4242 0 3.25\n4242 0 nan\n",
        )
        .unwrap();
        let parsed = parse_trace(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(parsed, vec![(true, 12.5), (false, 3.25)]);
    }
}
