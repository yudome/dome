use std::process::Command;
use std::time::Instant;

use lupa_ears::models::ModelPaths;
use lupa_ears::predictive::PredictiveStt;
use lupa_ears::wake::WakeWord;
use lupa_eyes::{DfineDetector, EmbedModel, EmbedPaths, Embedder, Ep, Ocr, Rect, Rgba};
use lupa_omni::{Config as OmniConfig, LlamaOmni};
use lupa_voice::{Backend as VoiceBackend, Device, Linnet, Phonon};
use serde_json::{Value, json};

const CASES: [(&str, bool); 8] = [
    ("wake", false),
    ("stt", false),
    ("tts-linnet", false),
    ("tts-phonon", false),
    ("eyes-ocr", true),
    ("eyes-embed", true),
    ("eyes-detector", true),
    ("omni", true),
];

fn compute_apps() -> String {
    let Ok(output) = Command::new("nvidia-smi")
        .args([
            "--query-compute-apps=pid,name,used_memory",
            "--format=csv,noheader",
        ])
        .output()
    else {
        return String::new();
    };
    if !output.status.success() {
        return String::new();
    }
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn vram_for_pid(pid: u32) -> u64 {
    let Ok(output) = Command::new("nvidia-smi")
        .args([
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ])
        .output()
    else {
        return 0;
    };
    if !output.status.success() {
        return 0;
    }
    let text = String::from_utf8_lossy(&output.stdout);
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

fn cpu_time_s() -> f64 {
    let Ok(stat) = std::fs::read_to_string("/proc/self/stat") else {
        return 0.0;
    };
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return 0.0;
    };
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.len() < 13 {
        return 0.0;
    }
    let utime = fields[11].parse::<u64>().unwrap_or(0);
    let stime = fields[12].parse::<u64>().unwrap_or(0);
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks <= 0 {
        return 0.0;
    }
    (utime + stime) as f64 / ticks as f64
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn measure<F: FnMut()>(warmups: usize, steps: usize, mut step: F) -> (f64, f64, f64) {
    for _ in 0..warmups {
        step();
    }
    let cpu_start = cpu_time_s();
    let wall_start = Instant::now();
    let mut samples = Vec::with_capacity(steps);
    for _ in 0..steps {
        let start = Instant::now();
        step();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let wall = wall_start.elapsed().as_secs_f64();
    let cpu = (cpu_time_s() - cpu_start).max(0.0);
    samples.sort_by(f64::total_cmp);
    let p50 = percentile(&samples, 0.50);
    let p99 = percentile(&samples, 0.99);
    let cpu_percent = if wall > 0.0 { cpu / wall * 100.0 } else { 0.0 };
    (p50, p99, cpu_percent)
}

#[allow(clippy::needless_return)]
fn run_case(case: &str, gpu: bool) -> Value {
    let pid = std::process::id();
    let started = Instant::now();
    match case {
        "wake" => {
            let paths = ModelPaths::default();
            let mut wake = WakeWord::new(&paths.wake, 0.5).unwrap();
            let chunk = vec![0.01f32; 1280];
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let (p50, p99, cpu) = measure(2, 50, || {
                std::hint::black_box(wake.score(&chunk).unwrap());
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, "cpu", load_ms, p50, p99, vram, cpu, 50);
        }
        "stt" => {
            let paths = ModelPaths::default();
            let mut stt = PredictiveStt::new(&paths.foreword).unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let chunk: Vec<f32> = (0..1280).map(|i| (i as f32 * 0.05).sin() * 0.05).collect();
            let (p50, p99, cpu) = measure(2, 20, || {
                std::hint::black_box(stt.feed(&chunk).unwrap());
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, "cpu", load_ms, p50, p99, vram, cpu, 20);
        }
        "tts-linnet" => {
            let mut backend = Linnet::with_threads(Linnet::default_dir(), 2);
            backend.load().unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let (p50, p99, cpu) = measure(2, 5, || {
                backend
                    .synthesize("hello world", &|| false, &mut |pcm| {
                        std::hint::black_box(pcm.len());
                        true
                    })
                    .unwrap();
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, "cpu", load_ms, p50, p99, vram, cpu, 5);
        }
        "tts-phonon" => {
            let mut backend =
                Phonon::with_device(Phonon::default_dir(), Device::Cpu).with_threads(2);
            backend.load().unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let (p50, p99, cpu) = measure(2, 5, || {
                backend
                    .synthesize("hello world", &|| false, &mut |pcm| {
                        std::hint::black_box(pcm.len());
                        true
                    })
                    .unwrap();
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, "cpu", load_ms, p50, p99, vram, cpu, 5);
        }
        "eyes-ocr" => {
            let ep = if gpu { Ep::Auto } else { Ep::Cpu };
            let mut ocr = Ocr::for_model(&Ocr::model_from_env(), ep).unwrap();
            ocr.warmup().unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let actual = ocr.ep().to_string();
            let frame = Rgba::filled(640, 480, [240, 240, 240, 255]);
            let (p50, p99, cpu) = measure(2, 20, || {
                std::hint::black_box(
                    ocr.recognize(&frame, Rect::new(0, 0, 640, 480))
                        .unwrap()
                        .len(),
                );
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, &actual, load_ms, p50, p99, vram, cpu, 20);
        }
        "eyes-embed" => {
            let ep = if gpu { Ep::Auto } else { Ep::Cpu };
            let paths = EmbedPaths::for_model(EmbedModel::default());
            let mut embedder = Embedder::new(&paths, ep).unwrap();
            embedder.warmup().unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let actual = embedder.ep().to_string();
            let frame = Rgba::filled(256, 256, [40, 120, 200, 255]);
            let rects = [
                Rect::new(8, 8, 64, 64),
                Rect::new(96, 8, 64, 64),
                Rect::new(8, 96, 64, 64),
                Rect::new(96, 96, 64, 64),
            ];
            let (p50, p99, cpu) = measure(2, 20, || {
                std::hint::black_box(embedder.image_frame(&frame, &rects).unwrap().len());
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, &actual, load_ms, p50, p99, vram, cpu, 20);
        }
        "eyes-detector" => {
            let ep = if gpu { Ep::Auto } else { Ep::Cpu };
            let mut detector = DfineDetector::from_default(ep).unwrap().unwrap();
            let frame = Rgba::filled(640, 480, [240, 240, 240, 255]);
            detector.detect_frame(&frame).unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let vram = vram_for_pid(pid);
            let actual = if gpu {
                if vram > 0 {
                    "gpu(auto)".to_string()
                } else {
                    "cpu(auto)".to_string()
                }
            } else {
                "cpu".to_string()
            };
            let (p50, p99, cpu) = measure(2, 20, || {
                std::hint::black_box(detector.detect_frame(&frame).unwrap().len());
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, &actual, load_ms, p50, p99, vram, cpu, 20);
        }
        "omni" => {
            let config = OmniConfig {
                n_gpu_layers: if gpu { 999 } else { 0 },
                threads: 2,
                max_new_tokens: 4,
                ..OmniConfig::default()
            };
            let model = LlamaOmni::new(config).unwrap();
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let vram = vram_for_pid(pid);
            let actual = if gpu {
                if vram > 0 {
                    "gpu".to_string()
                } else {
                    "cpu".to_string()
                }
            } else {
                "cpu".to_string()
            };
            let (p50, p99, cpu) = measure(1, 5, || {
                std::hint::black_box(model.ask_max("Say hi.", 4).unwrap());
            });
            let vram = vram_for_pid(pid);
            return finish(case, gpu, &actual, load_ms, p50, p99, vram, cpu, 5);
        }
        other => panic!("unknown case {other}"),
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(
    case: &str,
    gpu: bool,
    actual: &str,
    load_ms: f64,
    p50_ms: f64,
    p99_ms: f64,
    vram_mb: u64,
    cpu_percent: f64,
    steps: usize,
) -> Value {
    json!({
        "case": case,
        "requested": if gpu { "gpu" } else { "cpu" },
        "actual": actual,
        "load_ms": load_ms,
        "p50_ms": p50_ms,
        "p99_ms": p99_ms,
        "vram_mb": vram_mb,
        "cpu_percent": cpu_percent,
        "steps": steps,
    })
}

fn run_case_child(case: &str, gpu: bool) -> ! {
    if gpu && !compute_apps().is_empty() {
        eprintln!("GPU has compute apps: {}", compute_apps());
        std::process::exit(3);
    }
    let value = run_case(case, gpu);
    println!("{value}");
    std::process::exit(0);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(index) = args.iter().position(|arg| arg == "--case") {
        let case = args.get(index + 1).cloned().unwrap_or_default();
        let gpu = args.iter().any(|arg| arg == "--gpu");
        run_case_child(&case, gpu);
    }
    let busy = compute_apps();
    if !busy.is_empty() {
        eprintln!("GPU busy, refusing to measure: {busy}");
        std::process::exit(2);
    }
    let exe = std::env::current_exe().unwrap();
    let mut rows = Vec::new();
    for (case, gpu_supported) in CASES {
        if gpu_supported {
            let busy = compute_apps();
            if !busy.is_empty() {
                eprintln!("GPU became busy, aborting: {busy}");
                std::process::exit(2);
            }
            let output = Command::new(&exe)
                .args(["--case", case, "--gpu"])
                .output()
                .unwrap();
            if !output.status.success() {
                eprintln!(
                    "case {case} gpu failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                std::process::exit(2);
            }
            let line = String::from_utf8_lossy(&output.stdout);
            rows.push(serde_json::from_str::<Value>(line.trim()).unwrap());
        } else {
            rows.push(json!({
                "case": case,
                "requested": "gpu",
                "actual": "n/a (no GPU hook)",
                "load_ms": null,
                "p50_ms": null,
                "p99_ms": null,
                "vram_mb": null,
                "cpu_percent": null,
                "steps": 0,
            }));
        }
        let output = Command::new(&exe).args(["--case", case]).output().unwrap();
        if !output.status.success() {
            eprintln!(
                "case {case} cpu failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            std::process::exit(2);
        }
        let line = String::from_utf8_lossy(&output.stdout);
        rows.push(serde_json::from_str::<Value>(line.trim()).unwrap());
    }
    println!(
        "| model | requested | actual | load ms | p50 ms | p99 ms | VRAM MB | CPU % | steps |"
    );
    println!("|---|---|---|---:|---:|---:|---:|---:|---:|");
    for row in rows {
        let num = |key: &str| match row.get(key) {
            Some(Value::Number(value)) => format!("{:.2}", value.as_f64().unwrap_or(0.0)),
            _ => "n/a".to_string(),
        };
        let int = |key: &str| match row.get(key) {
            Some(Value::Number(value)) => value.to_string(),
            _ => "n/a".to_string(),
        };
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            row["case"].as_str().unwrap_or("?"),
            row["requested"].as_str().unwrap_or("?"),
            row["actual"].as_str().unwrap_or("?"),
            num("load_ms"),
            num("p50_ms"),
            num("p99_ms"),
            int("vram_mb"),
            num("cpu_percent"),
            int("steps"),
        );
    }
}
