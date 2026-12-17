use std::time::Instant;

use lupa_voice::{Backend, Phonon, Pcm, synthesize, synthesize_16k};

fn measure(tag: &str, backend: &mut Phonon, text: &str) -> Pcm {
    let t_load = Instant::now();
    backend.load().unwrap();
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let device = backend.device_name().unwrap_or_default();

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
        "[{tag}] device={device} sample_rate={} samples={} duration_ms={dur_ms:.1}",
        pcm.sample_rate,
        pcm.samples.len()
    );
    println!("[{tag}] load_ms={load_ms:.1}");
    println!("[{tag}] peak={peak:.3} rms={rms:.3} nonzero_frac={nonzero:.3}");
    println!(
        "[{tag}] ttfb_ms={:.1} synth_ms={synth_ms:.1} rtf={:.3}",
        ttfb_ms.unwrap(),
        synth_ms / dur_ms
    );
    assert!(peak > 0.05, "[{tag}] output silent: peak {peak}");
    assert!(nonzero > 0.3, "[{tag}] mostly silent output: {nonzero}");
    assert!(
        (1500.0..12_000.0).contains(&dur_ms),
        "[{tag}] implausible duration {dur_ms} ms"
    );
    assert!((pcm.duration_ms() as f64 - dur_ms).abs() < 0.01);
    pcm
}

#[test]
#[ignore = "needs Phonon 31M model on disk"]
fn phonon_offline_ttfb_rtf_and_16k() {
    let text = "The launcher opened. I found the text field and typed your query.";
    let dir = Phonon::default_dir();

    let mut cpu = Phonon::new(&dir);
    let pcm = measure("cpu", &mut cpu, text);
    let p16 = pcm.to_16k();
    println!(
        "16k samples={} duration_ms={:.1}",
        p16.len(),
        p16.len() as f64 * 1000.0 / 16_000.0
    );
    assert!(
        (p16.len() as f64 / 16.0 - pcm.duration_ms() as f64).abs() < 5.0,
        "16k length mismatch"
    );
    assert!(p16.iter().any(|&s| s.abs() > 0.05));

    let short = synthesize(&mut cpu, "Hello.").unwrap();
    assert!(short.samples.len() > 4_000);
    assert!(short.samples.iter().any(|&s| s.abs() > 0.05));
    let short16 = synthesize_16k(&mut cpu, "Hello.").unwrap();
    println!(
        "short native_ms={:.1} 16k_samples={}",
        short.duration_ms(),
        short16.len()
    );
    assert!((short16.len() as f32 - short.duration_ms() * 16.0).abs() < 10.0);
    assert!(short16.iter().any(|&s| s.abs() > 0.05));

    #[cfg(feature = "cuda")]
    {
        let mut cuda = Phonon::with_device(&dir, lupa_voice::Device::Cuda);
        let pcm = measure("cuda", &mut cuda, text);
        assert!(
            cuda.device_name().unwrap().to_lowercase().contains("cuda"),
            "cuda backend fell back to {}",
            cuda.device_name().unwrap()
        );
        assert!((pcm.samples.len() as i64 - 105_600).abs() < 48_000);
    }
}
