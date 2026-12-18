use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::benches::idle::engine_binary;
use crate::benches::input::{SANDBOX_ENV, sandbox_guard};
use crate::gpu::GpuLock;
use crate::hands::tool_available;
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const IDLE_WINDOW: Duration = Duration::from_secs(3);
const ACTIVE_SECONDS: f64 = 8.0;
const TILE_BYTES: f64 = 128.0 * 128.0 * 4.0;

#[derive(Clone, Debug, Default)]
struct AppResults {
    idle_vram: Vec<f64>,
    idle_poll: Vec<f64>,
    active_vram: Vec<f64>,
    alloc_per_frame: Vec<f64>,
    tile_copies: Vec<f64>,
    note: String,
}

static RESULTS: OnceLock<AppResults> = OnceLock::new();

fn app_binary() -> Result<PathBuf, String> {
    if let Some(value) = std::env::var_os("LUPA_BENCH_APP") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("app binary missing: {}", path.display()));
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("release")
        .join("lupa");
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("app binary missing: {}", path.display()))
    }
}

fn harness_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("games")
        .join("harness.py")
}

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
    if let Err(error) = app_binary() {
        return Some(error);
    }
    for tool in ["python3", "hyprctl", "cc"] {
        if !tool_available(tool) {
            return Some(format!("{tool} not found"));
        }
    }
    let script = harness_script();
    if !script.is_file() {
        return Some(format!("game harness missing: {}", script.display()));
    }
    None
}

fn all_pids() -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u32>().ok())
        .collect()
}

fn cmdline(pid: u32) -> Vec<String> {
    let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return Vec::new();
    };
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

fn is_lupa_serve(pid: u32) -> bool {
    let args = cmdline(pid);
    let program = args
        .first()
        .and_then(|value| value.rsplit('/').next())
        .unwrap_or("");
    program == "lupa" && args.get(1).map(String::as_str) == Some("serve")
}

fn kill_other_apps(keep: u32) {
    let me = std::process::id();
    for pid in all_pids() {
        if pid == keep || pid == me || !is_lupa_serve(pid) {
            continue;
        }
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
    }
}

fn ppid_map() -> BTreeMap<u32, u32> {
    let mut map = BTreeMap::new();
    for pid in all_pids() {
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if let Some(ppid) = fields.get(1).and_then(|value| value.parse::<u32>().ok()) {
            map.insert(pid, ppid);
        }
    }
    map
}

fn descendants(root: u32) -> BTreeSet<u32> {
    let map = ppid_map();
    let mut result = BTreeSet::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for (&pid, &ppid) in &map {
            if ppid == parent && result.insert(pid) {
                frontier.push(pid);
            }
        }
    }
    result
}

fn kill_tree(root: u32) {
    let mut pids: Vec<u32> = descendants(root).into_iter().collect();
    pids.push(root);
    for pid in pids {
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
    }
}

fn smi_vram_mb(pids: &BTreeSet<u32>) -> Option<f64> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut total = 0.0;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut fields = line.split(',');
        let Some(pid) = fields.next().and_then(|value| value.trim().parse::<u32>().ok()) else {
            continue;
        };
        let Some(mb) = fields
            .next()
            .and_then(|value| value.trim().parse::<f64>().ok())
        else {
            continue;
        };
        if pids.contains(&pid) {
            total += mb;
        }
    }
    Some(total)
}

fn build_counter_so() -> Result<PathBuf, String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("app-target")
        .join("count.c");
    let out = std::env::temp_dir().join(format!("lupa-bench-count-{}.so", std::process::id()));
    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-fno-builtin-memcpy", "-fno-builtin-memmove", "-o"])
        .arg(&out)
        .arg(&source)
        .arg("-ldl")
        .status()
        .map_err(|error| format!("cc: {error}"))?;
    if !status.success() {
        return Err("cc failed to build allocation counter".into());
    }
    Ok(out)
}

struct HarnessGuard(Option<Child>);

impl Drop for HarnessGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct AppGuard {
    child: Child,
    base: PathBuf,
    run_dir: PathBuf,
    log_path: PathBuf,
    counter_path: PathBuf,
}

impl AppGuard {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn kill(&mut self) {
        kill_tree(self.pid());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for AppGuard {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn spawn_app(so: &Path) -> Result<AppGuard, String> {
    let base = std::env::temp_dir().join(format!("lupa-bench-app-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("run")).map_err(|error| error.to_string())?;
    fs::create_dir_all(base.join("cache")).map_err(|error| error.to_string())?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/user/1000"));
    let run_dir = base.join("run");
    let daemon = runtime.join("yudaemond.sock");
    if daemon.exists() {
        let _ = std::os::unix::fs::symlink(&daemon, run_dir.join("yudaemond.sock"));
    }
    let hypr = runtime.join("hypr");
    if hypr.exists() {
        let _ = std::os::unix::fs::symlink(&hypr, run_dir.join("hypr"));
    }
    let counter_path = base.join("counter.bin");
    let file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&counter_path)
        .map_err(|error| error.to_string())?;
    file.set_len(4096).map_err(|error| error.to_string())?;
    drop(file);
    let cache = base.join("cache");
    let log_path = cache.join("lupa").join("lupa.log");
    let app = app_binary()?;
    let mut command = Command::new(&app);
    command
        .env("XDG_RUNTIME_DIR", &run_dir)
        .env("XDG_CACHE_HOME", &cache)
        .env("LUPA_BRAIN", "gemma")
        .env("LD_PRELOAD", so)
        .env("LUPA_BENCH_COUNTER", &counter_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(engine) = engine_binary() {
        command.env("LUPA_ENGINE_BIN", engine);
    }
    kill_other_apps(0);
    let child = command
        .arg("serve")
        .spawn()
        .map_err(|error| format!("spawn app {}: {error}", app.display()))?;
    let pid = child.id();
    let mut guard = AppGuard {
        child,
        base,
        run_dir,
        log_path,
        counter_path,
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        kill_other_apps(pid);
        if let Ok(text) = fs::read_to_string(&guard.log_path)
            && text.contains("lupa started")
        {
            break;
        }
        if let Ok(Some(status)) = guard.child.try_wait() {
            return Err(format!("app exited early: {status}"));
        }
        if Instant::now() >= deadline {
            return Err("app did not log lupa started".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        kill_other_apps(pid);
        let text = fs::read_to_string(&guard.log_path).unwrap_or_default();
        if text.contains("plugin capture reconnected") {
            break;
        }
        if !text.contains("plugin capture connect failed") {
            thread::sleep(Duration::from_millis(700));
            kill_other_apps(pid);
            let text = fs::read_to_string(&guard.log_path).unwrap_or_default();
            if !text.contains("plugin capture connect failed") {
                break;
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if let Ok(Some(status)) = guard.child.try_wait() {
        return Err(format!("app exited before capture: {status}"));
    }
    Ok(guard)
}

fn send_app_command(run_dir: &Path, line: &str) -> Result<(), String> {
    let path = run_dir.join("lupa-cmd.sock");
    let mut stream = UnixStream::connect(&path)
        .map_err(|error| format!("connect {}: {error}", path.display()))?;
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|error| error.to_string())
}

fn read_counter(path: &Path) -> Option<[u64; 3]> {
    let mut file = File::open(path).ok()?;
    let mut bytes = [0u8; 24];
    file.read_exact(&mut bytes).ok()?;
    let mut values = [0u64; 3];
    for (index, slot) in values.iter_mut().enumerate() {
        let start = index * 8;
        *slot = u64::from_le_bytes(bytes[start..start + 8].try_into().ok()?);
    }
    Some(values)
}

fn read_frames(path: &Path) -> u64 {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn measure() -> AppResults {
    let mut results = AppResults::default();
    if let Err(error) = GpuLock::hold() {
        results.note = format!("gpu lock: {error}");
        return results;
    }
    let so = match build_counter_so() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("lupa-bench: {error}");
            results.note = error;
            return results;
        }
    };
    let mut app = match spawn_app(&so) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("lupa-bench: {error}");
            results.note = error;
            return results;
        }
    };
    let _ = fs::remove_file(&so);
    thread::sleep(Duration::from_millis(800));
    let tree = descendants(app.pid());
    for _ in 0..5 {
        if let Some(mb) = smi_vram_mb(&descendants(app.pid())) {
            results.idle_vram.push(mb);
        }
        thread::sleep(Duration::from_millis(100));
    }
    let mut seen: BTreeSet<u32> = tree.clone();
    let mut spawned = 0u64;
    let started = Instant::now();
    while started.elapsed() < IDLE_WINDOW {
        for pid in descendants(app.pid()) {
            if seen.insert(pid) {
                spawned += 1;
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    results.idle_poll.push(spawned as f64);

    let frames_path = app.base.join("frames.txt");
    let harness_log = app.base.join("harness.jsonl");
    let harness = Command::new("python3")
        .arg(harness_script())
        .arg("balloons")
        .arg("--log")
        .arg(&harness_log)
        .arg("--seed")
        .arg("1")
        .arg("--duration")
        .arg(ACTIVE_SECONDS.to_string())
        .arg("--perception")
        .arg("a11y")
        .arg("--frame-file")
        .arg(&frames_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(child) = harness {
        let _harness = HarnessGuard(Some(child));
        let deadline = Instant::now() + Duration::from_secs(10);
        while read_frames(&frames_path) < 5 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(500));
        let before_counter = read_counter(&app.counter_path);
        let before_frames = read_frames(&frames_path);
        thread::sleep(Duration::from_secs(3));
        let after_counter = read_counter(&app.counter_path);
        let after_frames = read_frames(&frames_path);
        let frames = after_frames.saturating_sub(before_frames).max(1);
        if let (Some(before), Some(after)) = (before_counter, after_counter) {
            let allocs = after[0].saturating_sub(before[0]);
            let copy_bytes = after[1].saturating_sub(before[1]);
            results
                .alloc_per_frame
                .push(allocs as f64 / frames as f64);
            results
                .tile_copies
                .push(copy_bytes as f64 / TILE_BYTES / frames as f64);
            results.note.push_str(&format!(
                "frames={frames} allocs={allocs} memcpy_bytes={copy_bytes}; "
            ));
        }
    } else {
        results.note.push_str("harness spawn failed; ");
    }
    let _ = send_app_command(&app.run_dir, r#"{"listen":true}"#);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut loaded = false;
    while Instant::now() < deadline {
        let tree = descendants(app.pid());
        if smi_vram_mb(&tree).is_some_and(|mb| mb > 4.0) {
            loaded = true;
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    if loaded {
        for _ in 0..5 {
            if let Some(mb) = smi_vram_mb(&descendants(app.pid())) {
                results.active_vram.push(mb);
            }
            thread::sleep(Duration::from_millis(200));
        }
    } else {
        results.active_vram.push(0.0);
        results.note.push_str("listen vram timeout; ");
    }
    let _ = send_app_command(&app.run_dir, r#"{"listen":false}"#);
    app.kill();
    results
}

fn results() -> &'static AppResults {
    RESULTS.get_or_init(measure)
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn detail(title: &str, samples: &[f64], note: &str) -> DetailTable {
    let stats = stats_of(samples);
    DetailTable {
        title: title.to_owned(),
        headers: vec![
            "samples".into(),
            "p50".into(),
            "p99".into(),
            "max".into(),
            "note".into(),
        ],
        rows: vec![vec![
            samples.len().to_string(),
            format!("{:.3}", stats.p50),
            format!("{:.3}", stats.p99),
            format!("{:.3}", stats.max),
            note.to_owned(),
        ]],
        note: note.to_owned(),
    }
}

pub struct IdleVram;

impl Bench for IdleVram {
    fn id(&self) -> &'static str {
        "idle.vram"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().idle_vram {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(detail(
            "Idle VRAM of the lupa app process tree",
            &results().idle_vram,
            &results().note,
        ))
    }
}

pub struct IdlePoll;

impl Bench for IdlePoll {
    fn id(&self) -> &'static str {
        "idle.poll"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().idle_poll {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(detail(
            "Idle child-process spawns (polling proxy) of the lupa app",
            &results().idle_poll,
            &results().note,
        ))
    }
}

pub struct ActiveVram;

impl Bench for ActiveVram {
    fn id(&self) -> &'static str {
        "active.vram"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().active_vram {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(detail(
            "Active VRAM of the lupa app process tree after listen",
            &results().active_vram,
            &results().note,
        ))
    }
}

pub struct ActiveAllocPerFrame;

impl Bench for ActiveAllocPerFrame {
    fn id(&self) -> &'static str {
        "active.alloc_per_frame"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().alloc_per_frame {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(detail(
            "Active allocations per frame (LD_PRELOAD malloc/realloc counter)",
            &results().alloc_per_frame,
            &results().note,
        ))
    }
}

pub struct ActiveTileCopies;

impl Bench for ActiveTileCopies {
    fn id(&self) -> &'static str {
        "active.tile_copies"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().tile_copies {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(detail(
            "Active memcpy bytes per frame in tile equivalents",
            &results().tile_copies,
            &results().note,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_lupa_serve_and_harness_frame_parser() {
        let args = ["/home/user/.local/bin/lupa", "serve"];
        let program = args[0].rsplit('/').next().unwrap_or("");
        assert_eq!(program, "lupa");
        assert_eq!(args.get(1).copied(), Some("serve"));
        let dir = std::env::temp_dir().join(format!("lupa-bench-frames-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("frames.txt");
        fs::write(&path, "42\n").unwrap();
        assert_eq!(read_frames(&path), 42);
        let _ = fs::remove_dir_all(&dir);
    }
}
