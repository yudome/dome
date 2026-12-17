mod common;

use std::time::Instant;

use common::build;
use lupa_voice::Backend;

fn p50(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

const PHRASES: [&str; 6] = [
    "Hello world.",
    "Open the terminal.",
    "The launcher opened.",
    "Let me check which window is focused before I click the button.",
    "There are 42 files in folder 7, and the first one is ready.",
    "I will summarize the changes and ask if you want anything else.",
];

struct Run {
    ttfb: Option<f64>,
    synth_ms: f64,
    dur_ms: f64,
    peak: f32,
}

fn synth_once(backend: &mut dyn Backend, phrase: &str) -> Run {
    let mut len = 0usize;
    let mut first = None;
    let mut peak = 0.0f32;
    let t0 = Instant::now();
    backend
        .synthesize(phrase, &|| false, &mut |pcm| {
            if pcm.is_empty() {
                return true;
            }
            if first.is_none() {
                first = Some(t0.elapsed().as_secs_f64() * 1000.0);
            }
            len += pcm.len();
            peak = pcm.iter().fold(peak, |m, &s| m.max(s.abs()));
            true
        })
        .unwrap();
    let synth_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let dur_ms = len as f64 * 1000.0 / backend.sample_rate() as f64;
    Run {
        ttfb: first,
        synth_ms,
        dur_ms,
        peak,
    }
}

#[test]
#[ignore = "needs TTS models on disk and quiet CPU"]
fn tts_ttfb_rtf_compare() {
    let specs = std::env::var("LUPA_TTS_BACKENDS").unwrap_or_else(|_| "phonon,linnet".into());
    let rayon = std::env::var("RAYON_NUM_THREADS").unwrap_or_else(|_| "auto".into());
    println!("rayon_threads={rayon} backends={specs}");
    for spec in specs.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let mut backend = build(spec);
        let t_load = Instant::now();
        backend.load().unwrap();
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        let cold = synth_once(backend.as_mut(), "Hello world.");
        println!(
            "[{spec}] load_ms={load_ms:.1} first_call_ttfb_ms={:.1} synth_ms={:.1}",
            cold.ttfb.unwrap(),
            cold.synth_ms
        );

        let mut warm_repeats = Vec::new();
        for _ in 0..5 {
            let r = synth_once(backend.as_mut(), "Open the terminal.");
            warm_repeats.push(r.ttfb.unwrap());
        }
        println!(
            "[{spec}] warm_repeat_ttfb_ms={warm_repeats:?} p50={:.1}",
            p50(&mut warm_repeats)
        );

        let mut ttfbs = Vec::new();
        let mut rtfs = Vec::new();
        let mut peaks = Vec::new();
        for (i, phrase) in PHRASES.iter().enumerate() {
            let r = synth_once(backend.as_mut(), phrase);
            let ttfb = r.ttfb.unwrap_or(f64::INFINITY);
            let rtf = r.synth_ms / r.dur_ms;
            println!(
                "[{spec}] phrase {i}: ttfb_ms={ttfb:.1} synth_ms={:.1} dur_ms={:.1} rtf={rtf:.3} peak={:.3}",
                r.synth_ms, r.dur_ms, r.peak
            );
            assert!(r.peak > 0.05, "[{spec}] phrase {i} silent");
            assert!(r.dur_ms > 250.0, "[{spec}] phrase {i} too short: {:.1} ms", r.dur_ms);
            ttfbs.push(ttfb);
            rtfs.push(rtf);
            peaks.push(r.peak);
        }
        let p50_ttfb = p50(&mut ttfbs);
        let p50_rtf = p50(&mut rtfs);
        let min_peak = peaks.iter().cloned().fold(f32::INFINITY, f32::min);
        println!(
            "SUMMARY [{spec}] rayon_threads={rayon} load_ms={load_ms:.1} p50_ttfb_ms={p50_ttfb:.1} p50_rtf={p50_rtf:.3} min_peak={min_peak:.3}"
        );
    }
}
