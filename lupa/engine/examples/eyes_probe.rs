use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::EngineClient;
use lupa_eyes::Rgba;
use serde_json::{Value, json};

struct Engine {
    child: Child,
    dir: PathBuf,
    worker_pid: Option<u32>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(pid) = self.worker_pid {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn worker_pid(engine_pid: u32) -> Option<u32> {
    let path = format!("/proc/{engine_pid}/task/{engine_pid}/children");
    let text = fs::read_to_string(path).ok()?;
    text.split_whitespace()
        .filter_map(|value| value.parse::<u32>().ok())
        .next()
}

fn wait_worker(engine_pid: u32) -> Option<u32> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(pid) = worker_pid(engine_pid) {
            return Some(pid);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn parse_apps(text: &str, pid: u32) -> u64 {
    text.lines()
        .filter_map(|line| {
            let (pid_text, memory) = line.split_once(',')?;
            if pid_text.trim().parse::<u32>().ok()? != pid {
                return None;
            }
            memory.trim().parse::<u64>().ok()
        })
        .sum()
}

fn query_text(args: &[&str]) -> String {
    Command::new("/usr/bin/nvidia-smi")
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default()
}

fn worker_vram_mb(pid: Option<u32>) -> u64 {
    let Some(pid) = pid else {
        return 0;
    };
    parse_apps(
        &query_text(&[
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ]),
        pid,
    )
}

fn gpu_stats() -> String {
    query_text(&[
        "--query-gpu=memory.free,memory.used,utilization.gpu",
        "--format=csv,noheader,nounits",
    ])
}

fn status_value(client: &EngineClient) -> Value {
    match client.status() {
        Ok(status) => json!({
            "residency": status.residency,
            "listening": status.listening,
            "vram": status.vram,
        }),
        Err(error) => json!({ "error": error.to_string() }),
    }
}

fn connect_retry(socket: &Path) -> EngineClient {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match EngineClient::connect_to(socket) {
            Ok(client) => return client,
            Err(error) => {
                if Instant::now() >= deadline {
                    panic!("connect failed: {error}");
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn read_frames(path: &Path) -> Vec<Rgba> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .expect("open frames")
        .read_to_end(&mut bytes)
        .expect("read frames");
    assert_eq!(&bytes[..4], b"LFR1");
    let mut off = 4usize;
    let count = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) as usize;
    off += 4;
    let mut frames = Vec::with_capacity(count);
    for _ in 0..count {
        let w = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let h = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap());
        off += 8;
        let len = w as usize * h as usize * 4;
        let data = bytes[off..off + len].to_vec();
        off += len;
        frames.push(Rgba::new(w, h, data));
    }
    assert_eq!(off, bytes.len());
    frames
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let engine_bin = args.get(1).cloned().expect("engine binary");
    let worker_bin = args.get(2).cloned().expect("worker binary");
    let frames_path = args.get(3).cloned().expect("frames file");
    let frames = read_frames(Path::new(&frames_path));

    let dir = PathBuf::from(format!("/tmp/opencode/eyes-probe-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("lupa-engine.sock");
    let ep = std::env::var("LUPA_EYES_EP").unwrap_or_else(|_| "tensorrt".to_string());
    let spawn_started = Instant::now();
    let child = Command::new(&engine_bin)
        .env("LUPA_ENGINE_SOCKET", &socket)
        .env("LUPA_ENGINE_IDLE_MS", "600000")
        .env("LUPA_ENGINE_WORKER", &worker_bin)
        .env("LUPA_EYES_EP", &ep)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn engine");
    let engine_pid = child.id();
    let mut server = Engine {
        child,
        dir: dir.clone(),
        worker_pid: None,
    };
    let client = connect_retry(&socket);
    let spawn_connect_ms = spawn_started.elapsed().as_secs_f64() * 1e3;
    let before = status_value(&client);
    let before_gpu = gpu_stats();

    let started = Instant::now();
    let residency = client.warm(false, true).expect("warm eyes");
    let warm_ms = started.elapsed().as_secs_f64() * 1e3;
    let pid = wait_worker(engine_pid);
    server.worker_pid = pid;
    let after_warm = status_value(&client);
    let warm_worker_mb = worker_vram_mb(pid);
    let warm_gpu = gpu_stats();

    let mut first_ocr_ms = 0.0;
    let mut total_ocr_ms = 0.0;
    let mut counts = Vec::with_capacity(frames.len());
    for (index, frame) in frames.iter().enumerate() {
        let window = index as u64 + 1;
        let started = Instant::now();
        client.send_frame(window, frame).expect("send frame");
        let count = client.ocr(window).expect("ocr");
        let elapsed = started.elapsed().as_secs_f64() * 1e3;
        if index == 0 {
            first_ocr_ms = elapsed;
        }
        total_ocr_ms += elapsed;
        counts.push(count);
    }
    let after_ocr = status_value(&client);
    let ocr_worker_mb = worker_vram_mb(pid);
    let ocr_gpu = gpu_stats();

    let started = Instant::now();
    client
        .send_frame(999_999, &frames[0])
        .expect("send warm frame");
    let warm_count = client.ocr(999_999).expect("warm ocr");
    let warm_ocr_ms = started.elapsed().as_secs_f64() * 1e3;
    let final_status = status_value(&client);
    let final_worker_mb = worker_vram_mb(pid);
    let final_gpu = gpu_stats();

    let result = json!({
        "engine_bin": engine_bin,
        "worker_bin": worker_bin,
        "ep": ep,
        "engine_pid": engine_pid,
        "worker_pid": pid,
        "spawn_connect_ms": spawn_connect_ms,
        "warm_ms": warm_ms,
        "residency": residency,
        "first_ocr_ms": first_ocr_ms,
        "warm_rescan_ms": warm_ocr_ms,
        "total_ocr_ms": total_ocr_ms,
        "frames": frames.len(),
        "counts_total": counts.iter().sum::<usize>(),
        "counts_first": counts.first().copied(),
        "counts": counts,
        "warm_count": warm_count,
        "before": {
            "status": before,
            "worker_mb": 0,
            "gpu": before_gpu,
        },
        "after_warm": {
            "status": after_warm,
            "worker_mb": warm_worker_mb,
            "gpu": warm_gpu,
        },
        "after_ocr": {
            "status": after_ocr,
            "worker_mb": ocr_worker_mb,
            "gpu": ocr_gpu,
        },
        "final": {
            "status": final_status,
            "worker_mb": final_worker_mb,
            "gpu": final_gpu,
        },
    });
    println!("{}", serde_json::to_string(&result).unwrap());
    let _ = client.unload();
    drop(client);
}
