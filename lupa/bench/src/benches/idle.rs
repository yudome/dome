use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::recorder::Recorder;
use crate::runner::Bench;

const IDLE_WINDOW: Duration = Duration::from_secs(3);
const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

struct Reaper(Child);

impl Drop for Reaper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct SocketCleanup(PathBuf);

impl Drop for SocketCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct EngineSample {
    rss_mb: Vec<f64>,
    cpu_percent: f64,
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

fn measure_engine(binary: &Path) -> Option<EngineSample> {
    let socket =
        std::env::temp_dir().join(format!("lupa-bench-engine-{}.sock", std::process::id()));
    let _ = fs::remove_file(&socket);
    let mut command = engine_command(binary, &socket);
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let _cleanup = SocketCleanup(socket.clone());
    let mut reaper = Reaper(child);
    let wait_started = Instant::now();
    while !socket.exists() {
        if wait_started.elapsed() > Duration::from_secs(5) {
            return None;
        }
        if matches!(reaper.0.try_wait(), Ok(Some(_))) {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let pid = reaper.0.id();
    thread::sleep(Duration::from_millis(100));
    let ticks_start = read_ticks(pid)?;
    let started = Instant::now();
    let mut rss_mb = Vec::new();
    while started.elapsed() < IDLE_WINDOW {
        thread::sleep(SAMPLE_INTERVAL);
        if matches!(reaper.0.try_wait(), Ok(Some(_))) {
            return None;
        }
        if let Some(kb) = read_rss_kb(pid) {
            rss_mb.push(kb as f64 / 1024.0);
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let ticks_end = read_ticks(pid)?;
    if rss_mb.is_empty() {
        return None;
    }
    let hz = clock_ticks_per_second();
    let cpu_percent =
        ticks_end.saturating_sub(ticks_start) as f64 / hz as f64 / elapsed * 100.0;
    Some(EngineSample { rss_mb, cpu_percent })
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
        engine_binary().err()
    }

    fn run(&self, recorder: &mut Recorder) {
        let Ok(binary) = engine_binary() else {
            return;
        };
        let Some(sample) = measure_engine(&binary) else {
            return;
        };
        match self {
            Self::Rss => {
                for mb in sample.rss_mb {
                    recorder.record(mb);
                }
            }
            Self::Cpu => recorder.record(sample.cpu_percent),
        }
    }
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
