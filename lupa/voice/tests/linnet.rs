use std::time::Instant;

use lupa_voice::{Backend, Linnet, Pcm, synthesize, synthesize_16k};

#[test]
#[ignore = "needs Linnet 35M model on disk"]
fn linnet_offline_ttfb_rtf_and_16k() {
    let mut backend = Linnet::new(Linnet::default_dir());
    let t_load = Instant::now();
    backend.load().unwrap();
    println!(
        "load_ms={:.1} sample_rate={}",
        t_load.elapsed().as_secs_f64() * 1000.0,
        backend.sample_rate()
    );

    let text = "The launcher opened. I found the text field and typed your query.";
    let mut samples = Vec::new();
    let t0 = Instant::now();
    let mut ttfb_ms = None;
    let cancel = || false;
    backend
        .synthesize(text, &cancel, &mut |pcm| {
            if ttfb_ms.is_none() {
                ttfb_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
            }
            samples.extend_from_slice(pcm);
            true
        })
        .unwrap();
    let synth_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let pcm = Pcm {
        sample_rate: backend.sample_rate(),
        samples,
    };
    let dur_ms = pcm.samples.len() as f64 * 1000.0 / pcm.sample_rate as f64;
    let peak = pcm.samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    let rms = (pcm
        .samples
        .iter()
        .map(|&s| (s as f64) * (s as f64))
        .sum::<f64>()
        / pcm.samples.len() as f64)
        .sqrt();
    let nonzero = pcm.samples.iter().filter(|&&s| s.abs() > 1e-4).count() as f64
        / pcm.samples.len() as f64;
    println!(
        "sample_rate={} samples={} duration_ms={dur_ms:.1}",
        pcm.sample_rate,
        pcm.samples.len()
    );
    println!("peak={peak:.3} rms={rms:.3} nonzero_frac={nonzero:.3}");
    println!(
        "ttfb_ms={:.1} synth_ms={synth_ms:.1} rtf={:.3}",
        ttfb_ms.unwrap(),
        synth_ms / dur_ms
    );
    assert!(peak > 0.05, "output silent: peak {peak}");
    assert!(nonzero > 0.3, "mostly silent output: {nonzero}");
    assert!(
        (1500.0..12_000.0).contains(&dur_ms),
        "implausible duration {dur_ms} ms"
    );

    let p16 = pcm.to_16k();
    println!(
        "16k samples={} duration_ms={:.1}",
        p16.len(),
        p16.len() as f64 * 1000.0 / 16_000.0
    );
    assert!(
        (p16.len() as f64 / 16.0 - dur_ms).abs() < 5.0,
        "16k length mismatch"
    );
    assert!(p16.iter().any(|&s| s.abs() > 0.05));

    let short = synthesize(&mut backend, "Hello 42.").unwrap();
    assert!(short.samples.len() > 4_000);
    assert!(short.samples.iter().any(|&s| s.abs() > 0.05));
    let short16 = synthesize_16k(&mut backend, "Hello 42.").unwrap();
    println!(
        "short native_ms={:.1} 16k_samples={}",
        short.duration_ms(),
        short16.len()
    );
    assert!((short16.len() as f32 - short.duration_ms() * 16.0).abs() < 10.0);
    assert!(short16.iter().any(|&s| s.abs() > 0.05));
}
