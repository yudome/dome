use std::process::Command;

use lupa_omni::{Config, LlamaOmni, OmniError, estimate_vram};

#[test]
#[ignore]
fn low_vram_preflight_errors_typed_and_cpu_fallback_loads() {
    let gpu_config = Config::default();
    let estimate = estimate_vram(&gpu_config).expect("estimate_vram");
    println!(
        "estimate devices={} required={}MiB free={}MiB margin={}MiB model={}MiB context={}MiB compute={}MiB mmproj={}MiB fits={}",
        estimate.devices,
        estimate.required_mb(),
        estimate.free_mb(),
        estimate.margin_mb(),
        estimate.model_mb(),
        estimate.context_mb(),
        estimate.compute_mb(),
        estimate.mmproj_mb(),
        estimate.fits(),
    );
    assert!(estimate.devices > 0, "no GPU device: {estimate:?}");
    assert!(estimate.model_bytes > 0);
    assert!(estimate.context_bytes > 0);
    assert!(estimate.compute_bytes > 0);
    assert!(estimate.mmproj_bytes > 0);
    assert!(!estimate.fits(), "expected low VRAM: {estimate:?}");

    let error = match LlamaOmni::new(gpu_config) {
        Ok(_) => panic!("gpu load must fail preflight"),
        Err(error) => error,
    };
    let OmniError::InsufficientVram(typed) = error else {
        panic!("expected InsufficientVram, got {error:?}");
    };
    println!("typed error: {typed:?}");
    assert_eq!(typed.required_bytes, estimate.required_bytes);
    assert_eq!(typed.mmproj_bytes, estimate.mmproj_bytes);
    assert_eq!(typed.devices, estimate.devices);
    assert!(!typed.fits());

    let pid = std::process::id().to_string();
    let output = Command::new("nvidia-smi")
        .args([
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .expect("nvidia-smi");
    let gpu_use: Vec<u64> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (p, mem) = line.split_once(',')?;
            (p.trim() == pid)
                .then(|| mem.trim().parse::<u64>().ok())
                .flatten()
        })
        .collect();
    assert!(
        gpu_use.iter().all(|&mb| mb <= 256),
        "preflight allocated GPU memory beyond CUDA context: {gpu_use:?} MiB"
    );

    let cpu_config = Config {
        n_gpu_layers: 0,
        ..Config::default()
    };
    let omni = LlamaOmni::new(cpu_config).expect("cpu fallback load");
    let stats = omni.stats().expect("stats");
    assert_eq!(stats.n_ctx, 12288);
    assert_eq!(stats.n_past, 0);
    let answer = omni
        .ask_max("Reply with one word: ok", 4)
        .expect("ask cpu");
    println!("cpu fallback answer: {answer:?}");
    assert!(!answer.trim().is_empty());
    assert!(omni.take_errors().is_empty());
}
