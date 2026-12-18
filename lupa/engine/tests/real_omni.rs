use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::{
    EngineClient, EngineEvent, OmniBackend, Placement, Placements, RealOmni, Residency,
};
use lupa_eyes::Rgba;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lupa-engine-real-omni-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse_wav(path: &Path) -> (u32, Vec<f32>) {
    let data = fs::read(path).unwrap();
    assert_eq!(&data[0..4], b"RIFF");
    let mut pos = 12usize;
    let mut rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut pcm: Vec<f32> = Vec::new();
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        if id == b"fmt " {
            let format = u16::from_le_bytes(data[body..body + 2].try_into().unwrap());
            assert_eq!(format, 1);
            channels = u16::from_le_bytes(data[body + 2..body + 4].try_into().unwrap());
            rate = u32::from_le_bytes(data[body + 4..body + 8].try_into().unwrap());
            bits = u16::from_le_bytes(data[body + 14..body + 16].try_into().unwrap());
        } else if id == b"data" {
            assert_eq!(bits, 16);
            let end = (body + size).min(data.len());
            let ch = channels.max(1) as usize;
            for frame in data[body..end].as_chunks::<2>().0 {
                let sample = i16::from_le_bytes(*frame) as f32 / 32768.0;
                let _ = ch;
                pcm.push(sample);
            }
        }
        pos = body + size + (size & 1);
    }
    (rate, pcm)
}

fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return samples.to_vec();
    }
    let n_out = (samples.len() as u64 * to as u64 / from as u64) as usize;
    let ratio = from as f64 / to as f64;
    let mut out = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples.get(idx).copied().unwrap_or(0.0);
        let b = samples.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

fn render_crop(dir: &Path) -> (Vec<u8>, u32, u32) {
    let script = dir.join("crop.py");
    let out = dir.join("crop.raw");
    let py = r#"import sys
from PIL import Image, ImageDraw, ImageFont
img = Image.new("RGBA", (196, 196), (242, 244, 248, 255))
d = ImageDraw.Draw(img)
try:
    font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 16)
except Exception:
    font = ImageFont.load_default()
d.rectangle([0, 0, 195, 34], fill=(225, 230, 240, 255))
d.text((10, 8), "Notes - Project Phoenix", fill=(20, 20, 20, 255), font=font)
d.line([10, 52, 186, 52], fill=(180, 185, 195, 255), width=2)
d.text((12, 64), "Draft saved to cloud.", fill=(60, 60, 60, 255), font=font)
d.text((12, 94), "Review figures before noon.", fill=(60, 60, 60, 255), font=font)
d.rounded_rectangle([112, 144, 184, 180], radius=6, fill=(30, 100, 220, 255))
d.text((129, 154), "Save", fill=(255, 255, 255, 255), font=font)
open(sys.argv[1], "wb").write(img.tobytes())
"#;
    fs::write(&script, py).unwrap();
    let status = Command::new("python3")
        .arg(&script)
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let rgba = fs::read(&out).unwrap();
    (rgba, 196, 196)
}

fn rss_kb(pid: u32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .unwrap()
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

#[test]
#[ignore]
fn real_omni_load_replans_on_insufficient_vram() {
    let mut omni = RealOmni::new(lupa_omni::Config::default());
    let plan = Placements {
        omni: Placement::Gpu,
        ..Placements::default()
    };
    let actual = omni.load(&plan).expect("InsufficientVram must replan");
    println!(
        "replanned placement {}",
        serde_json::to_string(&actual).unwrap()
    );
    assert_ne!(actual.omni, Placement::Off);
    assert_eq!(actual.omni, omni.load(&plan).unwrap().omni);
    omni.unload();
}

#[test]
#[ignore]
fn engine_binary_omni_placement_preflight() {
    let dir = temp_dir("placement");
    let socket = dir.join("lupa-engine.sock");
    let bin = std::env::var_os("LUPA_ENGINE_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_lupa-engine")));
    let mut child = Command::new(bin)
        .env("LUPA_ENGINE_SOCKET", &socket)
        .env("LUPA_ENGINE_IDLE_MS", "600000")
        .env_remove("LUPA_OMNI_GPU_LAYERS")
        .env_remove("LUPA_PLACEMENT_OMNI")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn lupa-engine");
    let client = connect_retry(&socket);
    let residency = client.warm_omni(true).unwrap();
    let status = client.status().unwrap();
    println!(
        "omni placements {}",
        serde_json::to_string(&residency.placements).unwrap()
    );
    println!("omni vram {}", serde_json::to_string(&status.vram).unwrap());
    assert!(residency.omni);
    assert!(status.residency.omni);
    assert_ne!(residency.placements.omni, lupa_engine::Placement::Off);
    assert_eq!(residency.placements.omni, status.residency.placements.omni);
    assert_eq!(client.unload().unwrap(), Residency::default());
    drop(client);
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn engine_binary_gemma_audio_crop_question_cpu() {
    let dir = temp_dir("gemma");
    let socket = dir.join("lupa-engine.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lupa-engine"))
        .env("LUPA_ENGINE_SOCKET", &socket)
        .env("LUPA_ENGINE_IDLE_MS", "600000")
        .env("LUPA_EYES_EP", "cpu")
        .env("LUPA_OMNI_GPU_LAYERS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn lupa-engine");
    let client = connect_retry(&socket);
    client.warm_omni(true).unwrap();
    let events = client.events();
    let (mut rgba, width, height) = render_crop(&dir);
    let phrases = [
        "Tick zero. Opening the notes document.",
        "Tick one. The document is titled Project Phoenix.",
        "Tick two. I see a save button on the screen.",
        "Tick three. The meeting is on Thursday at three.",
        "Tick four. Remember to review the figures before noon.",
    ];
    for (i, phrase) in phrases.iter().enumerate() {
        let wav = dir.join(format!("t{i}.wav"));
        let status = Command::new("espeak-ng")
            .args(["-w", wav.to_str().unwrap(), "-s", "150", phrase])
            .status()
            .expect("espeak-ng");
        assert!(status.success());
        let (rate, pcm) = parse_wav(&wav);
        let mut pcm = resample(&pcm, rate, 16000);
        pcm.resize(16000, 0.0);
        pcm.truncate(16000);
        let t_ns = i as u64 * 1_000_000_000;
        client.push_audio(t_ns, &pcm).unwrap();
        if i == 2 {
            thread::sleep(Duration::from_millis(150));
            let pixels = std::mem::take(&mut rgba);
            client
                .send_omni_frame(2_200_000_000, &Rgba::new(width, height, pixels))
                .unwrap();
            thread::sleep(Duration::from_millis(150));
        }
    }
    thread::sleep(Duration::from_millis(300));
    client.omni_ask(1, "where is the Save button?").unwrap();
    let deadline = Instant::now() + Duration::from_secs(240);
    let answer = loop {
        match events.recv_timeout(Duration::from_millis(500)) {
            Some(EngineEvent::OmniAnswer { id: 1, text, .. }) => break text,
            Some(_) => {}
            None => assert!(Instant::now() < deadline, "timed out waiting for answer"),
        }
    };
    println!("engine omni answer: {answer}");
    assert!(!answer.trim().is_empty(), "empty answer");
    let low = answer.to_lowercase();
    assert!(
        low.contains("save")
            && (low.contains("right") || low.contains("bottom") || low.contains("corner")),
        "unexpected answer: {answer}"
    );
    assert_eq!(client.unload().unwrap(), Residency::default());
    let parent_rss = rss_kb(child.id());
    println!("engine parent RSS after omni unload: {parent_rss} kB");
    assert!(
        parent_rss < 40 * 1024,
        "parent RSS after omni unload: {parent_rss} kB"
    );
    drop(client);
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}
