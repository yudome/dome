use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::{EngineClient, Listen};

struct Engine {
    child: Child,
    dir: PathBuf,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn synth_speech(dir: &Path, seconds: u64) -> Vec<f32> {
    let wav = dir.join("speech.wav");
    let status = Command::new("espeak-ng")
        .args(["-v", "en-us", "-s", "150", "-w"])
        .arg(&wav)
        .arg("hello lupa turn on the lights in the room please")
        .status()
        .expect("espeak-ng");
    assert!(status.success());
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&wav)
        .args(["-f", "f32le", "-ar", "16000", "-ac", "1", "pipe:1"])
        .output()
        .expect("ffmpeg");
    assert!(output.status.success());
    let speech: Vec<f32> = output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect();
    let gap = vec![0.0f32; 6400];
    let target = seconds as usize * 16_000;
    let mut audio = Vec::with_capacity(target);
    while audio.len() < target {
        audio.extend_from_slice(&speech);
        audio.extend_from_slice(&gap);
    }
    audio.truncate(target);
    audio
}

fn cpu_ticks(pid: u32) -> u64 {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return 0;
    };
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return 0;
    };
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime = fields
        .get(11)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let stime = fields
        .get(12)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    utime + stime
}

fn cpu_seconds(pid: u32) -> f64 {
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks <= 0 {
        return 0.0;
    }
    cpu_ticks(pid) as f64 / ticks as f64
}

fn worker_pid(engine_pid: u32) -> Option<u32> {
    let path = format!("/proc/{engine_pid}/task/{engine_pid}/children");
    let text = std::fs::read_to_string(path).ok()?;
    text.split_whitespace()
        .filter_map(|value| value.parse::<u32>().ok())
        .next()
}

fn nvidia_smi_for(pid: u32) -> String {
    let Ok(output) = Command::new("nvidia-smi")
        .args([
            "--query-compute-apps=pid,name,used_memory",
            "--format=csv,noheader",
        ])
        .output()
    else {
        return "nvidia-smi unavailable".to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .filter(|line| {
            line.split_once(',')
                .is_some_and(|(id, _)| id.trim() == pid.to_string())
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn connect_retry(socket: &Path) -> EngineClient {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match EngineClient::connect_to(socket) {
            Ok(client) => return client,
            Err(error) => {
                assert!(Instant::now() < deadline, "connect failed: {error}");
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bin = args
        .windows(2)
        .find(|pair| pair[0] == "--bin")
        .map(|pair| PathBuf::from(&pair[1]))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".local/bin/lupa-engine")
        });
    let seconds: u64 = args
        .windows(2)
        .find(|pair| pair[0] == "--seconds")
        .and_then(|pair| pair[1].parse().ok())
        .unwrap_or(30);
    let warm_eyes = args.iter().any(|arg| arg == "--eyes");
    let warm_omni = args.iter().any(|arg| arg == "--omni");
    let silence = args.iter().any(|arg| arg == "--silence");
    let dir = std::env::temp_dir().join(format!("lupa-live-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("lupa-engine.sock");
    let child = Command::new(&bin)
        .env("LUPA_ENGINE_SOCKET", &socket)
        .env("LUPA_ENGINE_IDLE_MS", "600000")
        .env("CUDA_DISABLE_PERF_BOOST", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn engine");
    let engine_pid = child.id();
    let mut server = Engine {
        child,
        dir: dir.clone(),
    };
    let client = connect_retry(&socket);
    let residency = client
        .warm_with(true, warm_eyes, warm_omni)
        .expect("warm engine");
    println!(
        "warm placements {}",
        serde_json::to_string(&residency.placements).unwrap()
    );
    let pid = worker_pid(engine_pid).expect("worker pid");
    println!("worker pid {pid}");
    client.listen(Listen::On).expect("listen on");
    let status = client.status().expect("status");
    println!(
        "listening placements {}",
        serde_json::to_string(&status.residency.placements).unwrap()
    );
    println!("nvidia-smi before {}", nvidia_smi_for(pid));
    let audio = if silence {
        vec![0.0f32; seconds as usize * 16_000]
    } else {
        synth_speech(&dir, seconds)
    };
    let start_cpu = cpu_seconds(pid);
    let start_wall = Instant::now();
    let mut offset = 0usize;
    while offset < audio.len() {
        let end = (offset + 640).min(audio.len());
        let t_ns = 1_000_000_000 + (offset as u64) * 1_000_000_000 / 16_000;
        loop {
            match client.push_audio(t_ns, &audio[offset..end]) {
                Ok(()) => break,
                Err(_) => thread::sleep(Duration::from_millis(2)),
            }
        }
        offset = end;
        let target = Duration::from_secs_f64(offset as f64 / 16_000.0);
        let elapsed = start_wall.elapsed();
        if target > elapsed {
            thread::sleep(target - elapsed);
        }
    }
    let mut last = cpu_ticks(pid);
    let mut stable = 0;
    let drain_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < drain_deadline {
        thread::sleep(Duration::from_millis(100));
        let ticks = cpu_ticks(pid);
        if ticks == last {
            stable += 1;
            if stable >= 3 {
                break;
            }
        } else {
            stable = 0;
            last = ticks;
        }
    }
    let wall = start_wall.elapsed().as_secs_f64();
    let cpu = (cpu_seconds(pid) - start_cpu).max(0.0);
    let percent = if wall > 0.0 { cpu / wall * 100.0 } else { 0.0 };
    println!(
        "audio_seconds {seconds} wall_seconds {wall:.2} cpu_seconds {cpu:.2} cpu_percent {percent:.1}"
    );
    println!("nvidia-smi after {}", nvidia_smi_for(pid));
    let status = client.status().expect("status");
    println!(
        "final placements {}",
        serde_json::to_string(&status.residency.placements).unwrap()
    );
    let _ = client.unload();
    drop(client);
    server.child.kill().ok();
    let _ = server.child.wait();
}
