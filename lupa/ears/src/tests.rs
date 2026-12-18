use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use crate::api::transcribe;
use crate::capture::CHUNK_SAMPLES;
use crate::eot::{EotModel, EndOfTurn};
use crate::models::{ensure_files, ModelPaths, EOT_FILES, VAD_FILES};
use crate::test_audio::{concat, espeak, read_audio_16k, silence};
use crate::vad::Vad;
use crate::{Ears, EarsConfig, Ep, Event, wake::WakeWord};

static HEAVY: Mutex<()> = Mutex::new(());

fn heavy() -> MutexGuard<'static, ()> {
    HEAVY.lock().unwrap_or_else(|e| e.into_inner())
}

fn pad_to_chunk(samples: &[f32]) -> Vec<f32> {
    let mut out = samples.to_vec();
    out.resize(out.len().div_ceil(CHUNK_SAMPLES) * CHUNK_SAMPLES, 0.0);
    out
}

fn process_cpu_seconds() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts);
    }
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

fn noise(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn synth_fan(seconds: f32) -> Vec<f32> {
    let mut seed = 0x1234_5678u32;
    let mut state = 0.0f32;
    (0..(seconds * 16_000.0) as usize)
        .map(|_| {
            let raw = noise(&mut seed);
            state += 0.08 * (raw - state);
            state * 0.11
        })
        .collect()
}

fn synth_keyboard(seconds: f32) -> Vec<f32> {
    let mut seed = 0x8765_4321u32;
    let mut out = vec![0.0f32; (seconds * 16_000.0) as usize];
    let mut pos = 4_000usize;
    while pos < out.len() {
        let len = 240 + (noise(&mut seed).abs() * 240.0) as usize;
        let amp = 0.12 + noise(&mut seed).abs() * 0.22;
        for i in 0..len.min(out.len() - pos) {
            let decay = 1.0 - i as f32 / len as f32;
            out[pos + i] += noise(&mut seed) * amp * decay * decay;
        }
        pos += 3_200 + (noise(&mut seed).abs() * 3_200.0) as usize;
    }
    out
}

fn synth_music(seconds: f32) -> Vec<f32> {
    (0..(seconds * 16_000.0) as usize)
        .map(|i| {
            let t = i as f32 / 16_000.0;
            let beat = 0.8 + 0.2 * (2.0 * std::f32::consts::PI * 1.5 * t).sin();
            beat
                * 0.035
                * ((2.0 * std::f32::consts::PI * 220.0 * t).sin()
                    + (2.0 * std::f32::consts::PI * 277.18 * t).sin()
                    + (2.0 * std::f32::consts::PI * 329.63 * t).sin())
        })
        .collect()
}

fn synth_speech() -> Vec<f32> {
    let mut out = Vec::new();
    for phrase in [
        "hello world turn on the lights",
        "the quick brown fox jumps over the lazy dog",
        "please open the browser and play some music",
        "what time is it in the morning",
    ] {
        out.extend_from_slice(&espeak(phrase));
        out.extend_from_slice(&silence(0.5));
    }
    out
}

fn synth_silence(seconds: f32) -> Vec<f32> {
    silence(seconds)
}

#[test]
#[ignore]
fn eval_idle_listening_cpu() {
    let _guard = heavy();
    let clips = [
        ("silence", synth_silence(10.0)),
        ("keyboard", synth_keyboard(10.0)),
        ("fan", synth_fan(10.0)),
        ("music", synth_music(10.0)),
        ("speech", synth_speech()),
    ];
    let mut total_cpu = 0.0f64;
    let mut total_audio = 0.0f64;
    for (name, audio) in clips {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let config = EarsConfig {
            wake_activates: false,
            eot_model: None,
            ..Default::default()
        };
        let mut ears = Ears::new(config, move |event| sink.lock().unwrap().push(event)).unwrap();
        let chunks = pad_to_chunk(&audio);
        let mut probe = crate::gate::EnergyGate::new();
        let open_chunks = chunks
            .as_chunks::<CHUNK_SAMPLES>()
            .0
            .iter()
            .filter(|chunk| probe.accept(*chunk))
            .count();
        let total_chunks = chunks.len() / CHUNK_SAMPLES;
        let cpu_start = process_cpu_seconds();
        let wall_start = Instant::now();
        for (index, chunk) in chunks.as_chunks::<CHUNK_SAMPLES>().0.iter().enumerate() {
            ears.feed(chunk, index as u64 * 40_000_000).unwrap();
        }
        let cpu = process_cpu_seconds() - cpu_start;
        let wall = wall_start.elapsed().as_secs_f64();
        let audio_s = chunks.len() as f64 / 16_000.0;
        total_cpu += cpu;
        total_audio += audio_s;
        println!(
            "idle {name}: gate_open={open_chunks}/{total_chunks} audio={audio_s:.1}s cpu={cpu:.3}s cpu%={:.2}% wall={wall:.2}s events={}",
            cpu / audio_s * 100.0,
            events.lock().unwrap().len()
        );
    }
    println!(
        "idle total: audio={total_audio:.1}s cpu={total_cpu:.3}s cpu%={:.2}%",
        total_cpu / total_audio * 100.0
    );
}

fn process_vram_mb() -> u64 {
    let Ok(output) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ])
        .output()
    else {
        return 0;
    };
    let pid = std::process::id().to_string();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            let mut parts = line.split(',');
            if parts.next()?.trim() == pid {
                parts.next()?.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
}

fn report_perf(name: &str, ep: Ep, mut values_ms: Vec<f64>, cpu: f64, wall: f64, vram: u64) {
    values_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |q: f64| {
        values_ms[((q * values_ms.len() as f64).ceil() as usize).saturating_sub(1)]
    };
    println!(
        "perf {name}: ep={ep} n={} p50={:.3}ms p99={:.3}ms cpu%={:.1} vram_mb={vram}",
        values_ms.len(),
        pct(0.50),
        pct(0.99),
        if wall > 0.0 { cpu / wall * 100.0 } else { 0.0 }
    );
}

#[test]
#[ignore]
fn eval_ep_performance() {
    let _guard = heavy();
    let models = ModelPaths::default();
    let requested = crate::ep::from_env();
    let audio = synth_speech();
    let chunks = pad_to_chunk(&audio);

    let mut wake = WakeWord::new_with_ep(&models.wake, 0.5, requested).unwrap();
    let wake_ep = wake.ep();
    let vram = process_vram_mb();
    let cpu_start = process_cpu_seconds();
    let wall_start = Instant::now();
    let mut wake_ms = Vec::new();
    for chunk in chunks.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        let start = Instant::now();
        wake.score(chunk).unwrap();
        wake_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let cpu = process_cpu_seconds() - cpu_start;
    let wall = wall_start.elapsed().as_secs_f64();
    report_perf("wake", wake_ep, wake_ms, cpu, wall, vram);
    drop(wake);

    let vad = Vad::new_with_ep(&models.vad, requested).unwrap();
    let vad_ep = vad.ep();
    let vram = process_vram_mb();
    let cpu_start = process_cpu_seconds();
    let wall_start = Instant::now();
    let mut vad_ms = Vec::new();
    for chunk in chunks.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        let start = Instant::now();
        vad.accept(chunk);
        vad_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let cpu = process_cpu_seconds() - cpu_start;
    let wall = wall_start.elapsed().as_secs_f64();
    report_perf("silero", vad_ep, vad_ms, cpu, wall, vram);
    drop(vad);

    let mut predictive = crate::predictive::PredictiveStt::new_with_ep(&models.foreword, requested).unwrap();
    let foreword_ep = predictive.ep();
    let vram = process_vram_mb();
    let mut padded = audio.clone();
    padded.resize(padded.len().div_ceil(1280) * 1280, 0.0);
    let cpu_start = process_cpu_seconds();
    let wall_start = Instant::now();
    let mut foreword_ms = Vec::new();
    for chunk in padded.chunks(1280) {
        let start = Instant::now();
        predictive.feed(chunk).unwrap();
        foreword_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    predictive.finish().unwrap();
    let cpu = process_cpu_seconds() - cpu_start;
    let wall = wall_start.elapsed().as_secs_f64();
    report_perf("foreword", foreword_ep, foreword_ms, cpu, wall, vram);
    drop(predictive);

    let mut eot = EndOfTurn::new_with_ep(EotModel::SmartTurn, &models.smart_turn, requested).unwrap();
    let eot_ep = eot.ep();
    let vram = process_vram_mb();
    let clip = &audio[..audio.len().min(3 * 16_000)];
    let cpu_start = process_cpu_seconds();
    let wall_start = Instant::now();
    let mut eot_ms = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        eot.probability(clip).unwrap();
        eot_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let cpu = process_cpu_seconds() - cpu_start;
    let wall = wall_start.elapsed().as_secs_f64();
    report_perf("smart_turn", eot_ep, eot_ms, cpu, wall, vram);
}

#[test]
fn mixed_ep_defaults_and_actual_reporting() {
    let config = EarsConfig::default();
    assert_eq!(config.wake_ep, Ep::Cpu);
    assert_eq!(config.vad_ep, Ep::Cpu);
    assert_eq!(config.predictive_ep, Ep::Cuda);
    assert_eq!(config.eot_ep, Ep::Cuda);
    let models = config.models.clone();
    if !models.wake.is_file()
        || !models.vad.is_file()
        || !models.foreword.join("encoder_step.onnx").is_file()
        || !models.smart_turn.is_file()
    {
        return;
    }
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let mut ears = Ears::new(config, move |event| sink.lock().unwrap().push(event)).unwrap();
    assert_eq!(ears.wake_ep(), Ep::Cpu);
    assert_eq!(ears.vad_ep(), Ep::Cpu);
    ears.load_full().unwrap();
    let predictive = ears.predictive_ep().expect("predictive session");
    let eot = ears.eot_ep().expect("eot session");
    assert!(matches!(predictive, Ep::Cuda | Ep::Cpu));
    assert!(matches!(eot, Ep::Cuda | Ep::Cpu));
    println!(
        "mixed ep actual wake={:?} vad={:?} predictive={:?} eot={:?}",
        ears.wake_ep(),
        ears.vad_ep(),
        predictive,
        eot
    );
}

#[test]
#[ignore]
fn predictive_fixture_matches_baseline() {
    let _guard = heavy();
    let models = ModelPaths::default();
    let mut stt = crate::predictive::PredictiveStt::new_with_ep(
        &models.foreword,
        crate::ep::from_env(),
    )
    .unwrap();
    let ep = stt.ep();
    let baseline_text = match ep {
        Ep::Cpu | Ep::Cuda => include_str!("../testdata/foreword_baseline_cpu.json"),
        other => panic!("unexpected predictive ep {other}"),
    };
    let baseline: serde_json::Value = serde_json::from_str(baseline_text).unwrap();
    type Step = (String, Vec<i64>, Vec<u32>);
    fn run_steps(
        stt: &mut crate::predictive::PredictiveStt,
        audio: &[f32],
    ) -> Vec<Step> {
        stt.reset();
        let mut steps = Vec::new();
        for chunk in audio.chunks(1280) {
            for update in stt.feed(chunk).unwrap() {
                let (tokens, probs) = stt.snapshot();
                steps.push((
                    update.text,
                    tokens,
                    probs.iter().map(|p| p.to_bits()).collect(),
                ));
            }
        }
        let fin = stt.finish().unwrap();
        let (tokens, probs) = stt.snapshot();
        steps.push((
            fin.text,
            tokens,
            probs.iter().map(|p| p.to_bits()).collect(),
        ));
        steps
    }
    fn compare_steps(
        name: &str,
        steps: &[Step],
        expected: &[Step],
        max_ulp: u32,
        worst_ulp: &mut u32,
    ) {
        assert_eq!(steps.len(), expected.len(), "{name} step count");
        for (index, ((text, tokens, probs), (want_text, want_tokens, want_probs))) in
            steps.iter().zip(expected.iter()).enumerate()
        {
            assert_eq!(text, want_text, "{name} step {index} transcript");
            assert_eq!(tokens, want_tokens, "{name} step {index} tokens");
            assert_eq!(
                probs.len(),
                want_probs.len(),
                "{name} step {index} probs"
            );
            for (token_index, (&got, &want)) in probs.iter().zip(want_probs.iter()).enumerate() {
                let ulp = got.abs_diff(want);
                *worst_ulp = (*worst_ulp).max(ulp);
                assert!(
                    ulp <= max_ulp,
                    "{name} step {index} token {token_index} prob {got:08x} vs {want:08x} ulp {ulp} max {max_ulp}"
                );
            }
        }
    }
    let expected_model = baseline["model_sha256"]
        .as_str()
        .expect("baseline missing model_sha256");
    let active_model = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for name in ["encoder_step.onnx", "cross_kv.onnx", "decoder_step.onnx"] {
            hasher.update(std::fs::read(models.foreword.join(name)).unwrap());
        }
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    if active_model != expected_model {
        panic!("fixture is for model {expected_model}, active model is {active_model}");
    }
    let fixtures = [
        ("lights", "hello world turn on the lights"),
        ("fox", "the quick brown fox jumps over the lazy dog"),
        ("browser", "please open the browser and play some music"),
    ];
    let max_ulp = if ep == Ep::Cuda { 110_170 } else { 256 };
    let mut worst_ulp = 0u32;
    let mut cpu = if ep == Ep::Cuda {
        Some(crate::predictive::PredictiveStt::new_with_ep(&models.foreword, Ep::Cpu).unwrap())
    } else {
        None
    };
    for (name, phrase) in fixtures {
        let audio = espeak(phrase);
        let steps = run_steps(&mut stt, &audio);
        if let Some(cpu) = cpu.as_mut() {
            let expected = run_steps(cpu, &audio);
            compare_steps(name, &steps, &expected, max_ulp, &mut worst_ulp);
            continue;
        }
        let expected: Vec<Step> = baseline
            .get(name)
            .and_then(serde_json::Value::as_array)
            .unwrap_or_else(|| panic!("baseline missing {name}"))
            .iter()
            .map(|expected| {
                let tokens = expected["tokens"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|value| value.as_i64().unwrap())
                    .collect();
                let probs = expected["probs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|value| u32::from_str_radix(value.as_str().unwrap(), 16).unwrap())
                    .collect();
                (
                    expected["text"].as_str().unwrap().to_string(),
                    tokens,
                    probs,
                )
            })
            .collect();
        compare_steps(name, &steps, &expected, max_ulp, &mut worst_ulp);
    }
    eprintln!("fixture baseline ep={ep} worst_prob_ulp={worst_ulp}");
}

#[test]
fn ears_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Ears>();
}

#[test]
fn wake_threshold_sidecar_and_override() {
    let dir = std::env::temp_dir().join(format!("lupa-ears-wake-sidecar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("wake.onnx");
    std::fs::write(&model, b"stub").unwrap();
    let mut config = EarsConfig::default();
    config.models.wake = model;
    assert_eq!(crate::resolve_wake_threshold(&config).unwrap(), 0.5);
    let sidecar = dir.join("wake.json");
    std::fs::write(&sidecar, r#"{"threshold":0.64,"source":"test"}"#).unwrap();
    assert_eq!(crate::resolve_wake_threshold(&config).unwrap(), 0.64);
    config.wake_threshold = 0.8;
    assert_eq!(crate::resolve_wake_threshold(&config).unwrap(), 0.8);
    std::fs::write(&sidecar, "not json").unwrap();
    config.wake_threshold = EarsConfig::default().wake_threshold;
    assert!(crate::resolve_wake_threshold(&config).is_err());
    std::fs::remove_file(&sidecar).unwrap();
    assert_eq!(crate::resolve_wake_threshold(&config).unwrap(), 0.5);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn vad_detects_speech_and_silence() {
    let _guard = heavy();
    let models = ModelPaths::default();
    ensure_files(&models.root, VAD_FILES).unwrap();
    let vad = Vad::new(&models.vad).unwrap();
    let speech = espeak("hello world turn on the lights");
    let quiet = silence(1.0);

    let mut quiet_detected = 0usize;
    let mut quiet_chunks = 0usize;
    for chunk in quiet.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        quiet_chunks += 1;
        if vad.accept(chunk) {
            quiet_detected += 1;
        }
    }
    let pad = pad_to_chunk(&speech);
    let mut speech_detected = 0usize;
    let mut speech_chunks = 0usize;
    for chunk in pad.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        speech_chunks += 1;
        if vad.accept(chunk) {
            speech_detected += 1;
        }
    }
    let mut tail = 0usize;
    for _ in 0..10 {
        if vad.accept(&[0.0; CHUNK_SAMPLES]) {
            tail += 1;
        }
    }
    println!(
        "vad: silence {quiet_detected}/{quiet_chunks} speech {speech_detected}/{speech_chunks} tail {tail}/10"
    );
    assert_eq!(quiet_detected, 0);
    assert!(speech_detected > 3);
    assert_eq!(tail, 0);
}

#[test]
#[ignore]
fn ort_and_sherpa_same_process() {
    let _guard = heavy();
    let models = ModelPaths::default();
    let wake_path = models.root.join(crate::models::WAKE_FILES[0].rel);
    let mut wake = WakeWord::new(&wake_path, 0.5).unwrap();
    let mut audio = espeak("hey jarvis");
    audio.extend_from_slice(&silence(0.6));
    audio = pad_to_chunk(&audio);
    let mut best = 0.0f32;
    for chunk in audio.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        best = best.max(wake.score(chunk).unwrap());
    }
    assert!(best >= 0.5, "wake score {best}");
    let vad = Vad::new(&models.vad).unwrap();
    let speech = pad_to_chunk(&espeak("hello world turn on the lights"));
    let mut detected = 0usize;
    for chunk in speech.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        if vad.accept(chunk) {
            detected += 1;
        }
    }
    println!("combined wake score {best:.4} sherpa vad speech chunks {detected}");
    assert!(detected > 3, "{detected}");
    drop(wake);
}





#[test]
#[ignore]
fn ears_toggle_vad_and_eot() {
    let _guard = heavy();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let mut ears = Ears::new(EarsConfig::default(), move |event| sink.lock().unwrap().push(event)).unwrap();
    ears.set_listening(true).unwrap();
    let audio = concat(&[
        &silence(0.5),
        &crate::test_audio::espeak_rate("turn on the lights and play some music", 120),
        &silence(0.8),
    ]);
    ears.feed(&audio, 0).unwrap();
    let collected = events.lock().unwrap().clone();
    for event in &collected {
        println!("toggle event: {event:?}");
    }
    let eot_probs: Vec<f32> = collected
        .iter()
        .filter_map(|event| match event {
            Event::EotProb { p, .. } => Some(*p),
            _ => None,
        })
        .collect();
    println!("eot probs: {eot_probs:?}");
    assert!(!eot_probs.is_empty());
    assert!(eot_probs.iter().all(|p| (0.0..=1.0).contains(p)));
    assert!(collected.iter().any(|e| matches!(e, Event::Partial { .. })));
    let final_text: String = collected
        .iter()
        .filter_map(|e| match e {
            Event::Final { text, .. } => Some(text.to_lowercase()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(final_text.contains("light"), "{final_text}");
}

#[test]
#[ignore]
fn ears_push_to_talk_emits_final() {
    let _guard = heavy();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let mut ears = Ears::new(EarsConfig::default(), move |event| sink.lock().unwrap().push(event)).unwrap();
    ears.push_to_talk(true).unwrap();
    let audio = crate::test_audio::espeak_rate("play music", 100);
    ears.feed(&audio, 0).unwrap();
    ears.push_to_talk(false).unwrap();
    let collected = events.lock().unwrap().clone();
    for event in &collected {
        println!("ptt event: {event:?}");
    }
    let final_text = collected
        .iter()
        .find_map(|e| match e {
            Event::Final { text, .. } => Some(text.to_lowercase()),
            _ => None,
        })
        .expect("ptt final");
    assert!(final_text.contains("music"), "{final_text}");
}

#[test]
#[ignore]
fn ears_predictive_emits_partials_and_final() {
    let _guard = heavy();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let mut ears = Ears::new(EarsConfig::default(), move |event| sink.lock().unwrap().push(event)).unwrap();
    ears.push_to_talk(true).unwrap();
    let audio = crate::test_audio::espeak_rate("hello world turn on the lights", 120);
    ears.feed(&audio, 0).unwrap();
    ears.push_to_talk(false).unwrap();
    let collected = events.lock().unwrap().clone();
    let mut predicted = Vec::new();
    for event in &collected {
        if let Event::Partial {
            text,
            predicted: true,
            confidence,
            t_ns,
        } = event
        {
            predicted.push((text.clone(), *confidence, *t_ns));
        }
    }
    println!("predicted partials: {predicted:?}");
    assert!(!predicted.is_empty(), "no predicted partials");
    assert!(predicted.iter().all(|(text, _, _)| !text.is_empty()));
    assert!(predicted.iter().any(|(_, confidence, _)| *confidence > 0.0));
    assert!(
        !collected
            .iter()
            .any(|event| matches!(event, Event::Partial { predicted: false, .. }))
    );
    let finals: Vec<String> = collected
        .iter()
        .filter_map(|event| match event {
            Event::Final { text, .. } => Some(text.to_lowercase()),
            _ => None,
        })
        .collect();
    println!("predictive finals: {finals:?}");
    assert!(!finals.is_empty());
    assert!(finals.iter().any(|text| text.contains("lights")), "{finals:?}");
    let dispatched = transcribe(&audio).unwrap();
    println!("api transcribe: {dispatched}");
    assert!(dispatched.to_lowercase().contains("world"), "{dispatched}");
}


#[test]
#[ignore]
fn ears_residency_lazy_load_and_unload() {
    let _guard = heavy();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let mut ears = Ears::new(
        EarsConfig::default(),
        move |event| sink.lock().unwrap().push(event),
    )
    .unwrap();
    assert!(!ears.heavy_loaded);
    assert!(ears.predictive.is_none() && ears.eot.is_none());
    ears.load_listen_only().unwrap();
    assert!(!ears.heavy_loaded);
    ears.load_full().unwrap();
    assert!(ears.heavy_loaded);
    assert!(ears.predictive.is_some() && ears.eot.is_some());
    ears.unload_heavy();
    assert!(!ears.heavy_loaded);
    assert!(ears.predictive.is_none() && ears.eot.is_none());
    ears.set_listening(true).unwrap();
    assert!(ears.heavy_loaded && ears.predictive.is_some());
    ears.set_listening(false).unwrap();
    ears.unload_heavy();
    ears.push_to_talk(true).unwrap();
    assert!(ears.heavy_loaded);
    ears.push_to_talk(false).unwrap();
    ears.unload_heavy();
    let mut wake_config = EarsConfig {
        wake_activates: true,
        ..Default::default()
    };
    wake_config.models.wake = wake_config.models.root.join(crate::models::WAKE_FILES[0].rel);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let mut ears = Ears::new(wake_config, move |event| sink.lock().unwrap().push(event)).unwrap();
    assert!(!ears.heavy_loaded);
    let mut audio = espeak("hey jarvis");
    audio.extend_from_slice(&silence(0.6));
    ears.feed(&audio, 0).unwrap();
    assert!(ears.heavy_loaded);
    assert!(ears.toggle);
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, Event::Wake { .. }))
    );
}

#[test]
#[ignore]
fn wake_word_scores_espeak() {
    let _guard = heavy();
    let models = ModelPaths::default();
    let mut wake = WakeWord::new(&models.wake, 0.5).unwrap();
    for phrase in [
        "hey jarvis",
        "hey jarvis what time is it",
        "hey lupa open the browser",
        "the weather is nice today",
    ] {
        wake.reset().unwrap();
        let mut padded = espeak(phrase);
        padded.extend_from_slice(&silence(0.6));
        let padded = pad_to_chunk(&padded);
        let mut best = 0.0f32;
        for chunk in padded.as_chunks::<CHUNK_SAMPLES>().0.iter() {
            best = best.max(wake.score(chunk).unwrap());
        }
        println!("wake {phrase:?}: max score {best:.4}");
    }
}


#[test]
#[ignore]
fn eval_predictive_models() {
    let _guard = heavy();
    let models = ModelPaths::default();
    let audio = espeak("hello world turn on the lights");
    let dir = &models.foreword;
    if !dir.join("encoder_step.onnx").is_file() {
        println!("foreword: no onnx in {}", dir.display());
        return;
    }
    let mut stt = crate::predictive::PredictiveStt::new(dir).unwrap();
    let start = Instant::now();
    let updates = stt.feed(&audio).unwrap();
    let fin = stt.finish().unwrap();
    let elapsed = start.elapsed().as_secs_f64();
    let last = updates.last().unwrap();
    println!(
        "foreword: dir={} steps={} rtf~{:.3} text={:?} words={:?}",
        dir.display(),
        updates.len(),
        elapsed / (audio.len() as f64 / 16000.0),
        fin.text,
        fin.words
    );
    assert!(!last.words.is_empty() || !fin.words.is_empty());
    let lower = fin.text.to_lowercase();
    assert!(lower.contains("world") && lower.contains("lights"), "foreword: {}", fin.text);
}

#[test]
#[ignore]
fn foreword_lupa_real_model() {
    let _guard = heavy();
    let paths = ModelPaths::default();
    let dir = &paths.foreword;
    assert!(dir.ends_with("foreword-lupa"), "resolved {}", dir.display());
    let audio = espeak("hello world turn on the lights");
    let mut stt = crate::predictive::PredictiveStt::new(dir).unwrap();
    let start = Instant::now();
    let updates = stt.feed(&audio).unwrap();
    let fin = stt.finish().unwrap();
    let elapsed = start.elapsed().as_secs_f64();
    let last = updates.last().unwrap();
    println!(
        "foreword-lupa: dir={} steps={} rtf~{:.3} text={:?} words={:?}",
        dir.display(),
        updates.len(),
        elapsed / (audio.len() as f64 / 16000.0),
        fin.text,
        fin.words
    );
    assert!(!last.words.is_empty() || !fin.words.is_empty());
    let lower = fin.text.to_lowercase();
    assert!(lower.contains("world") && lower.contains("lights"), "{}", fin.text);
}

#[test]
#[ignore]
fn eval_eot_models() {
    let _guard = heavy();
    let models = ModelPaths::default();
    ensure_files(&models.root, EOT_FILES).unwrap();
    let audio = espeak("hello world turn on the lights");
    let half = &audio[..audio.len() / 2];
    let silence_audio = silence(2.0);
    let mut eot = EndOfTurn::new(EotModel::SmartTurn, &models.smart_turn).unwrap();
    let full_p = eot.probability(&audio).unwrap();
    let half_p = eot.probability(half).unwrap();
    let silence_p = eot.probability(&silence_audio).unwrap();
    let start = Instant::now();
    let _ = eot.probability(&audio).unwrap();
    let latency_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "eot SmartTurn: full={full_p:.4} half={half_p:.4} silence={silence_p:.4} latency={latency_ms:.2}ms"
    );
    assert!(full_p > 0.5, "SmartTurn full {full_p}");
    assert!(half_p < full_p, "SmartTurn half {half_p} full {full_p}");
}


#[test]
#[ignore]
fn eval_vad_accuracy() {
    let _guard = heavy();
    let models = ModelPaths::default();
    ensure_files(&models.root, VAD_FILES).unwrap();
    let vad = Vad::new(&models.vad).unwrap();
    let phrases = [
        "hello world",
        "turn on the lights",
        "play music",
        "open the browser",
        "what time is it",
    ];
    let mut phrases_detected = 0usize;
    for phrase in phrases {
        vad.reset();
        let speech = espeak(phrase);
        let padded = pad_to_chunk(&concat(&[&silence(0.3), &speech, &silence(0.5)]));
        let mut saw_speech = false;
        for chunk in padded.as_chunks::<CHUNK_SAMPLES>().0.iter() {
            if vad.accept(chunk) {
                saw_speech = true;
            }
        }
        if saw_speech {
            phrases_detected += 1;
        }
    }
    let quiet = silence(2.0);
    let mut quiet_detected = 0usize;
    let mut quiet_chunks = 0usize;
    vad.reset();
    for chunk in quiet.as_chunks::<CHUNK_SAMPLES>().0.iter() {
        quiet_chunks += 1;
        if vad.accept(chunk) {
            quiet_detected += 1;
        }
    }
    println!(
        "vad synthetic: phrases detected {phrases_detected}/{} silence false chunks {quiet_detected}/{quiet_chunks}",
        phrases.len()
    );
    assert_eq!(phrases_detected, phrases.len());
    assert_eq!(quiet_detected, 0);
}

fn normalize_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect()
}

fn edit_distance(a: &[String], b: &[String]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, wa) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, wb) in b.iter().enumerate() {
            let cost = usize::from(wa != wb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn collect_librispeech(root: &Path, limit: usize) -> Vec<(PathBuf, String)> {
    let mut utts = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".trans.txt"))
            {
                let text = std::fs::read_to_string(&path).unwrap();
                let parent = path.parent().unwrap().to_path_buf();
                for line in text.lines() {
                    if let Some((id, transcript)) = line.split_once(' ') {
                        let flac = parent.join(format!("{id}.flac"));
                        if flac.exists() {
                            out.push((flac, transcript.to_string()));
                        }
                    }
                }
            }
        }
    }
    walk(root, &mut utts);
    utts.sort_by(|a, b| a.0.cmp(&b.0));
    if limit > 0 && utts.len() > limit {
        let step = utts.len() / limit;
        let mut picked = Vec::new();
        let mut index = 0;
        while picked.len() < limit && index < utts.len() {
            picked.push(utts[index].clone());
            index += step.max(1);
        }
        utts = picked;
    }
    utts
}

struct WordUpdate {
    time: f64,
    words: Vec<(String, f32)>,
}

fn norm_single(word: &str) -> String {
    normalize_words(word).join(" ")
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(values[values.len() / 2])
}

fn emission_latencies(
    updates: &[WordUpdate],
    ref_words: &[String],
    ref_ends: &[f64],
) -> Vec<f64> {
    let final_words: Vec<String> = updates
        .iter()
        .rev()
        .find(|u| !u.words.is_empty())
        .map(|u| u.words.iter().map(|(w, _)| w.clone()).collect())
        .unwrap_or_default();
    let mut latencies = Vec::new();
    for i in 0..ref_words.len().min(final_words.len()) {
        if final_words[i] != ref_words[i] {
            continue;
        }
        let mut onset = None;
        for update in updates.iter().rev() {
            if update.words.get(i).map(|(w, _)| w == &ref_words[i]).unwrap_or(false) {
                onset = Some(update.time);
            } else {
                break;
            }
        }
        if let Some(time) = onset {
            latencies.push((time - ref_ends[i]) * 1000.0);
        }
    }
    latencies
}

fn librispeech_root() -> PathBuf {
    let base = lupa_core::paths::eval();
    let candidates = [
        base.join("ears/LibriSpeech/test-clean"),
        base.join("LibriSpeech/test-clean"),
        base.join("librispeech/test-clean"),
    ];
    candidates
        .into_iter()
        .find(|p| p.is_dir())
        .unwrap_or_else(|| base.join("ears/LibriSpeech/test-clean"))
}

fn load_alignments() -> Option<serde_json::Value> {
    let path = lupa_core::paths::eval().join("ears/alignments_50.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn reference_alignment(
    alignments: &serde_json::Value,
    root: &Path,
    path: &Path,
) -> Option<(Vec<String>, Vec<f64>)> {
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().into_owned();
    let entries = alignments.get(rel)?.as_array()?;
    let mut words = Vec::new();
    let mut ends = Vec::new();
    for entry in entries {
        let word = entry.get("word")?.as_str()?;
        let end = entry.get("end")?.as_f64()?;
        let norm = normalize_words(word);
        if norm.len() == 1 {
            words.push(norm[0].clone());
            ends.push(end);
        }
    }
    Some((words, ends))
}

fn report_latency(label: &str, latencies: &[f64]) {
    let Some(med) = median(latencies.to_vec()) else {
        println!("latency {label}: no aligned words");
        return;
    };
    let before = latencies.iter().filter(|&&v| v < 0.0).count() as f64 / latencies.len() as f64 * 100.0;
    let mut sorted = latencies.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p25 = sorted[sorted.len() / 4];
    let p75 = sorted[sorted.len() * 3 / 4];
    println!(
        "latency {label}: median={med:.1}ms p25={p25:.1} p75={p75:.1} before_end={before:.1}% words={}",
        latencies.len()
    );
}


fn eval_predictive_wer(label: &str) {
    let limit = std::env::var("LUPA_WER_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(50usize);
    eval_predictive_wer_limit(label, limit);
}

fn eval_predictive_wer_limit(label: &str, limit: usize) {
    let paths = ModelPaths::default();
    let dir = &paths.foreword;
    if !dir.join("encoder_step.onnx").is_file() {
        println!("wer {label}: missing onnx in {}", dir.display());
        return;
    }
    let root = librispeech_root();
    let mut utts = collect_librispeech(&root, 50);
    utts.truncate(limit);
    assert!(utts.len() >= limit.min(40), "found only {} utterances", utts.len());
    let alignments = load_alignments();
    let audio_cache: Vec<(Vec<f32>, String)> = utts
        .iter()
        .map(|(path, transcript)| (read_audio_16k(path), transcript.clone()))
        .collect();
    let mut stt = crate::predictive::PredictiveStt::new(dir).unwrap();
    let start = Instant::now();
    let mut total_words = 0usize;
    let mut total_errors = 0usize;
    let mut latencies = Vec::new();
    for ((path, _), (audio, transcript)) in utts.iter().zip(&audio_cache) {
        stt.reset();
        let mut updates = stt.feed(audio).unwrap();
        let fin = stt.finish().unwrap();
        updates.push(fin.clone());
        let text = if fin.text.trim().is_empty() {
            updates
                .iter()
                .rev()
                .find(|u| !u.text.trim().is_empty())
                .map(|u| u.text.clone())
                .unwrap_or_default()
        } else {
            fin.text.clone()
        };
        let reference = normalize_words(transcript);
        let hypothesis = normalize_words(&text);
        total_errors += edit_distance(&reference, &hypothesis);
        total_words += reference.len();
        if let Some(alignments) = &alignments
            && let Some((words, ends)) = reference_alignment(alignments, &root, path)
        {
            let word_updates: Vec<WordUpdate> = updates
                .iter()
                .map(|u| WordUpdate {
                    time: f64::from(u.time_s),
                    words: u
                        .words
                        .iter()
                        .map(|w| (norm_single(&w.word), w.confidence))
                        .filter(|(w, _)| !w.is_empty())
                        .collect(),
                })
                .collect();
            latencies.extend(emission_latencies(&word_updates, &words, &ends));
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let wer = total_errors as f64 / total_words.max(1) as f64 * 100.0;
    let audio_s = audio_cache.iter().map(|(a, _)| a.len()).sum::<usize>() as f64 / 16_000.0;
    println!(
        "wer {label}: {wer:.2}% ({total_errors}/{total_words} words, {} utts, {:.1}s audio decode {:.1}s rtf {:.3} dir={})",
        utts.len(),
        audio_s,
        elapsed,
        elapsed / audio_s,
        dir.display()
    );
    report_latency(label, &latencies);
}


#[test]
#[ignore]
fn eval_wer_predictive_50() {
    let _guard = heavy();
    eval_predictive_wer("foreword");
}

#[test]
#[ignore]
fn eval_wer_predictive_foreword_50() {
    let _guard = heavy();
    eval_predictive_wer("foreword");
}

#[test]
#[ignore]
fn eval_predictive_latency_foreword() {
    let _guard = heavy();
    eval_predictive_wer_limit("foreword-10", 10);
}
