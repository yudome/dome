use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::benches::app::{app_binary, kill_tree, tree_pids};
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const IDLE_WINDOW: Duration = Duration::from_secs(3);
const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

struct IdleApp {
    child: Child,
    base: PathBuf,
}

impl IdleApp {
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for IdleApp {
    fn drop(&mut self) {
        kill_tree(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.base);
    }
}

struct IdleSample {
    rss_mb: Vec<f64>,
    cpu_percent: f64,
    tree: String,
}

pub(crate) fn engine_binary() -> Result<PathBuf, String> {
    if let Some(value) = std::env::var_os("LUPA_BENCH_ENGINE") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("engine binary missing: {}", path.display()));
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("release")
        .join("lupa-engine");
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "engine binary missing: {} (build with cargo build --release -p lupa-engine)",
            path.display()
        ))
    }
}

pub(crate) fn engine_command(binary: &Path, socket: &Path) -> Command {
    let mut command = Command::new(binary);
    command.env("LUPA_ENGINE_SOCKET", socket);
    if let Some(parent) = binary.parent() {
        let mut library_paths = vec![parent.to_path_buf()];
        if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH") {
            for path in std::env::split_paths(&existing) {
                if path != parent {
                    library_paths.push(path);
                }
            }
        }
        if let Ok(joined) = std::env::join_paths(library_paths) {
            command.env("LD_LIBRARY_PATH", joined);
        }
    }
    command
}

fn clock_ticks_per_second() -> u64 {
    let value = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if value > 0 { value as u64 } else { 100 }
}

fn parse_ticks(stat: &str) -> Option<u64> {
    let (_, rest) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(utime + stime)
}

fn parse_rss_kb(status: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        line.strip_prefix("VmRSS:")
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse().ok())
    })
}

fn read_ticks(pid: u32) -> Option<u64> {
    parse_ticks(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn read_rss_kb(pid: u32) -> Option<u64> {
    parse_rss_kb(&fs::read_to_string(format!("/proc/{pid}/status")).ok()?)
}

fn program_name(pid: u32) -> String {
    let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return String::new();
    };
    let first = bytes.split(|byte| *byte == 0).next().unwrap_or_default();
    let text = String::from_utf8_lossy(first);
    Path::new(text.as_ref())
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn tree_label(root: u32) -> String {
    let pids = tree_pids(root);
    let mut parts = Vec::new();
    for pid in pids {
        let name = program_name(pid);
        if name.is_empty() {
            continue;
        }
        if name == "lupa-engine" || name == "lupa-engine-worker" || name == "lupa" {
            parts.push(format!("{name}:{pid}"));
        }
    }
    parts.join(",")
}

fn spawn_idle_app() -> Result<IdleApp, String> {
    let binary = app_binary()?;
    let engine = engine_binary()?;
    let base = std::env::temp_dir().join(format!("lupa-bench-idle-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("run")).map_err(|error| error.to_string())?;
    fs::create_dir_all(base.join("cache")).map_err(|error| error.to_string())?;
    let log_path = base.join("cache").join("lupa").join("lupa.log");
    let mut command = Command::new(&binary);
    command
        .env("XDG_RUNTIME_DIR", base.join("run"))
        .env("XDG_CACHE_HOME", base.join("cache"))
        .env("LUPA_BRAIN", "gemma")
        .env("LUPA_OMNI_MODEL", "/nonexistent")
        .env("LUPA_ENGINE_BIN", &engine)
        .env_remove("LUPA_ENGINE_SOCKET")
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command
        .spawn()
        .map_err(|error| format!("spawn app {}: {error}", binary.display()))?;
    let mut app = IdleApp { child, base };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(text) = fs::read_to_string(&log_path)
            && text.contains("lupa started")
        {
            break;
        }
        if let Ok(Some(status)) = app.child.try_wait() {
            return Err(format!("app exited early: {status}"));
        }
        if Instant::now() >= deadline {
            return Err("app did not log lupa started".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    let tree = tree_pids(app.pid());
    if !tree
        .iter()
        .any(|&pid| pid != app.pid() && program_name(pid) == "lupa-engine")
    {
        return Err("engine not running in idle app tree".into());
    }
    Ok(app)
}

fn measure_idle_app() -> Result<IdleSample, String> {
    let app = spawn_idle_app()?;
    thread::sleep(Duration::from_millis(150));
    let root = app.pid();
    let tree = tree_pids(root);
    if tree.len() < 2 {
        return Err("idle app tree has no engine or workers".into());
    }
    let mut ticks_start = BTreeMap::new();
    for &pid in &tree {
        if let Some(ticks) = read_ticks(pid) {
            ticks_start.insert(pid, ticks);
        }
    }
    if ticks_start.is_empty() {
        return Err("missing /proc stat ticks for idle tree".into());
    }
    let started = Instant::now();
    let mut rss_mb = Vec::new();
    while started.elapsed() < IDLE_WINDOW {
        thread::sleep(SAMPLE_INTERVAL);
        let mut kb = 0u64;
        for pid in tree_pids(root) {
            let Some(value) = read_rss_kb(pid) else {
                return Err(format!("missing /proc status RSS for pid {pid}"));
            };
            kb = kb.saturating_add(value);
        }
        if kb == 0 {
            return Err("idle tree RSS is zero".into());
        }
        rss_mb.push(kb as f64 / 1024.0);
    }
    let elapsed = started.elapsed().as_secs_f64();
    let end_tree = tree_pids(root);
    if !end_tree
        .iter()
        .any(|&pid| pid != root && program_name(pid) == "lupa-engine")
    {
        return Err("engine left idle app tree".into());
    }
    let mut ticks_end = BTreeMap::new();
    for &pid in &end_tree {
        if let Some(ticks) = read_ticks(pid) {
            ticks_end.insert(pid, ticks);
        }
    }
    if ticks_end.is_empty() {
        return Err("missing /proc stat ticks at end of idle window".into());
    }
    let mut delta = 0u64;
    for (pid, end) in &ticks_end {
        let start = ticks_start.get(pid).copied().unwrap_or(0);
        delta = delta.saturating_add(end.saturating_sub(start));
    }
    let hz = clock_ticks_per_second();
    let cpu_percent = delta as f64 / hz as f64 / elapsed * 100.0;
    if rss_mb.is_empty() {
        return Err("no idle RSS samples".into());
    }
    Ok(IdleSample {
        rss_mb,
        cpu_percent,
        tree: tree_label(root),
    })
}

static IDLE_RESULTS: OnceLock<Result<IdleSample, String>> = OnceLock::new();

fn idle_results() -> &'static Result<IdleSample, String> {
    IDLE_RESULTS.get_or_init(measure_idle_app)
}

pub enum EngineIdle {
    Rss,
    Cpu,
}

impl Bench for EngineIdle {
    fn id(&self) -> &'static str {
        match self {
            Self::Rss => "idle.rss",
            Self::Cpu => "idle.cpu",
        }
    }

    fn skip_reason(&self) -> Option<String> {
        app_binary().err().or_else(|| engine_binary().err())
    }

    fn run(&self, recorder: &mut Recorder) {
        let Ok(sample) = idle_results() else {
            return;
        };
        match self {
            Self::Rss => {
                for mb in &sample.rss_mb {
                    recorder.record(*mb);
                }
            }
            Self::Cpu => recorder.record(sample.cpu_percent),
        }
    }

    fn incomplete_reason(&self) -> Option<String> {
        idle_results().as_ref().err().cloned()
    }

    fn details(&self) -> Option<DetailTable> {
        let Ok(sample) = idle_results() else {
            return None;
        };
        let (title, stats, count) = match self {
            Self::Rss => (
                "Idle RSS of the lupa app process tree".to_owned(),
                stats_of(&sample.rss_mb),
                sample.rss_mb.len(),
            ),
            Self::Cpu => (
                "Idle CPU of the lupa app process tree".to_owned(),
                stats_of(std::slice::from_ref(&sample.cpu_percent)),
                1,
            ),
        };
        Some(DetailTable {
            title,
            headers: vec!["samples".into(), "p50".into(), "max".into(), "tree".into()],
            rows: vec![vec![
                count.to_string(),
                format!("{:.3}", stats.p50),
                format!("{:.3}", stats.max),
                sample.tree.clone(),
            ]],
            note: format!(
                "{} idle window across lupa app, engine and workers",
                IDLE_WINDOW.as_secs_f64()
            ),
        })
    }
}

fn stats_of(values: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(values.len().max(1));
    for value in values {
        recorder.record(*value);
    }
    recorder.stats()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_ticks() {
        let stat = "1234 (lupa-engine) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15";
        assert_eq!(parse_ticks(stat), Some(23));
        let comm = "1234 (weird) name) R 1 2 3 4 5 6 7 8 9 10 0 7";
        assert_eq!(parse_ticks(comm), Some(7));
        assert_eq!(parse_ticks("garbage"), None);
    }

    #[test]
    fn parses_proc_status_rss() {
        let status = "Name:\tlupa-engine\nVmPeak:\t 123456 kB\nVmRSS:\t   8192 kB\nThreads:\t1\n";
        assert_eq!(parse_rss_kb(status), Some(8192));
        assert_eq!(parse_rss_kb("Name:\tx\n"), None);
    }
}
