use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lupa_omni::{Config, LlamaOmni};
use lupa_stream::{Modality, OmniModel, TokenGroupItem};

struct VramPeak {
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU32>,
    join: Option<JoinHandle<()>>,
}

impl VramPeak {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let peak = Arc::new(AtomicU32::new(0));
        let stop_thread = Arc::clone(&stop);
        let peak_thread = Arc::clone(&peak);
        let pid = std::process::id().to_string();
        let join = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Acquire) {
                if let Ok(output) = Command::new("nvidia-smi")
                    .args([
                        "--query-compute-apps=pid,used_memory",
                        "--format=csv,noheader,nounits",
                    ])
                    .output()
                {
                    let text = String::from_utf8_lossy(&output.stdout);
                    for line in text.lines() {
                        let mut parts = line.split(',');
                        let Some(p) = parts.next() else { continue };
                        let Some(mem) = parts.next() else { continue };
                        if p.trim() == pid
                            && let Ok(mb) = mem.trim().parse::<u32>()
                        {
                            peak_thread.fetch_max(mb, Ordering::AcqRel);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Self {
            stop,
            peak,
            join: Some(join),
        }
    }

    fn stop(mut self) -> u32 {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.peak.load(Ordering::Acquire)
    }
}

fn make_image(width: u32, height: u32) -> Vec<u8> {
    let mut data = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let button = x * 3 > width * 2 && y * 4 > height * 3;
            data[i] = if button { 40 } else { 235 };
            data[i + 1] = if button { 110 } else { 235 };
            data[i + 2] = if button { 220 } else { 235 };
            data[i + 3] = 255;
        }
    }
    data
}

fn env_i32(name: &str, default: i32) -> i32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
#[ignore]
fn image_budget_probe() {
    let cap = env_i32("LUPA_OMNI_IMAGE_MAX", 560);
    let ngl = env_i32("LUPA_OMNI_GPU_LAYERS", 0);
    let config = Config {
        n_gpu_layers: ngl,
        image_max_tokens: cap,
        threads: 4,
        ..Config::default()
    };
    println!(
        "config image_max_tokens={} ngl={} n_ctx={} n_batch={} n_ubatch={}",
        config.image_max_tokens, config.n_gpu_layers, config.n_ctx, config.n_batch, config.n_ubatch
    );
    let sampler = (ngl != 0).then(VramPeak::start);
    let mut omni = LlamaOmni::new(config).expect("load omni");
    omni.push_text(0, "user: begin.").unwrap();
    omni.prefill(&[TokenGroupItem {
        t_ns: 0,
        modality: Modality::Text,
        tokens: 3,
    }]);
    assert!(omni.take_errors().is_empty());

    let tick = make_image(448, 252);
    let t0 = Instant::now();
    omni.push_image(1_000_000_000, &tick, 448, 252).unwrap();
    omni.prefill(&[TokenGroupItem {
        t_ns: 1_000_000_000,
        modality: Modality::Vision,
        tokens: 512,
    }]);
    let tick_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let errs = omni.take_errors();
    assert!(errs.is_empty(), "tick errors: {errs:?}");
    let stats = omni.stats().expect("stats");
    let tick_tokens = stats.last_image_tokens;
    println!("tick_image_tokens={tick_tokens} tick_prefill_ms={tick_ms:.2}");

    let q0 = Instant::now();
    let answer = omni
        .ask_max("Describe the dominant colors in the image briefly.", 16)
        .expect("ask");
    let answer_ms = q0.elapsed().as_secs_f64() * 1000.0;
    let errs = omni.take_errors();
    assert!(errs.is_empty(), "ask errors: {errs:?}");
    assert!(!answer.trim().is_empty());
    println!("answer_latency_ms={answer_ms:.2} answer={answer}");

    let full = make_image(1536, 864);
    let f0 = Instant::now();
    omni.push_image(2_000_000_000, &full, 1536, 864).unwrap();
    omni.prefill(&[TokenGroupItem {
        t_ns: 2_000_000_000,
        modality: Modality::Vision,
        tokens: 512,
    }]);
    let full_ms = f0.elapsed().as_secs_f64() * 1000.0;
    let errs = omni.take_errors();
    assert!(errs.is_empty(), "full frame errors: {errs:?}");
    let stats = omni.stats().expect("stats");
    let full_tokens = stats.last_image_tokens;
    let vram_mb = sampler.map(VramPeak::stop).unwrap_or(0);
    println!(
        "full_frame_image_tokens={full_tokens} full_frame_prefill_ms={full_ms:.2} peak_vram_mb={vram_mb}"
    );
    println!(
        "RESULT cap={cap} tick_tokens={tick_tokens} tick_ms={tick_ms:.2} answer_ms={answer_ms:.2} full_tokens={full_tokens} full_ms={full_ms:.2} vram_mb={vram_mb}"
    );

    assert!(
        tick_tokens > 0 && tick_tokens <= cap as u32,
        "llama.cpp image token count {tick_tokens} outside 1..={cap}"
    );
    assert!(
        full_tokens > 0 && full_tokens <= cap as u32,
        "llama.cpp image token count {full_tokens} outside 1..={cap}"
    );
    if cap >= 280 {
        assert_eq!(
            tick_tokens, 84,
            "448x252 tick image token count from llama.cpp changed"
        );
    }
    if cap >= 560 {
        assert_eq!(
            full_tokens, 527,
            "1536x864 full frame token count from llama.cpp changed"
        );
        assert!(
            full_tokens > 280,
            "560 budget must exceed the 280-token default cap"
        );
    } else if cap == 280 {
        assert_eq!(
            full_tokens, 264,
            "1536x864 full frame token count from llama.cpp changed"
        );
    }
}
