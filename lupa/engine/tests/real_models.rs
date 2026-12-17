use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::{EngineClient, EngineEvent, Listen, Residency};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lupa-engine-real-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn espeak_raw(dir: &Path, text: &str) -> Vec<f32> {
    let wav = dir.join("speech.wav");
    let status = Command::new("espeak-ng")
        .args(["-v", "en-us", "-s", "120", "-w"])
        .arg(&wav)
        .arg(text)
        .status()
        .expect("espeak-ng");
    assert!(status.success(), "espeak-ng failed");
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&wav)
        .args(["-f", "f32le", "-ar", "16000", "-ac", "1", "pipe:1"])
        .stdout(Stdio::piped())
        .output()
        .expect("ffmpeg");
    assert!(
        output.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn rss_kb(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .unwrap()
}

fn wait_exit(child: &mut std::process::Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn connect_retry(socket: &PathBuf) -> EngineClient {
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
fn engine_binary_ort_and_sherpa_same_process_espeak_final() {
    let dir = temp_dir("espeak");
    let socket = dir.join("lupa-engine.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lupa-engine"))
        .env("LUPA_ENGINE_SOCKET", &socket)
        .env("LUPA_ENGINE_IDLE_MS", "1000")
        .env("LUPA_EYES_EP", "cpu")
        .env("LUPA_VOICE_MODEL", "linnet")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn lupa-engine");
    let client = connect_retry(&socket);
    client.warm(true, false, false).unwrap();
    let events = client.events();
    client.listen(Listen::On).unwrap();
    let mut audio = vec![0.0f32; 4800];
    audio.extend_from_slice(&espeak_raw(&dir, "hello world turn on the lights"));
    audio.extend_from_slice(&vec![0.0f32; 16000]);
    client.push_audio(1_000_000_000, &audio).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut transcript = None;
    while Instant::now() < deadline {
        if let Some(event) = events.recv_timeout(Duration::from_millis(200))
            && let EngineEvent::Final { text, .. } = event
        {
            transcript = Some(text);
            break;
        }
    }
    let transcript = transcript.expect("no Final event from real ears");
    println!("engine binary Final: {transcript}");
    let lower = transcript.to_lowercase();
    assert!(
        lower.contains("world") || lower.contains("light"),
        "unexpected transcript: {transcript}"
    );
    let warm_rss = rss_kb(child.id());
    println!("engine parent RSS after warm: {warm_rss} kB");
    assert_eq!(
        client.unload().unwrap(),
        Residency::default()
    );
    let unloaded_rss = rss_kb(child.id());
    println!("engine parent RSS after unload: {unloaded_rss} kB");
    assert!(
        unloaded_rss < 40 * 1024,
        "parent RSS after unload: {unloaded_rss} kB"
    );
    assert_eq!(client.status().unwrap().residency, Residency::default());
    client.warm(true, false, false).unwrap();
    let idle_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if client.status().unwrap().residency == Residency::default() {
            break;
        }
        assert!(
            Instant::now() < idle_deadline,
            "worker did not exit on idle unload"
        );
        thread::sleep(Duration::from_millis(50));
    }
    let idle_rss = rss_kb(child.id());
    println!("engine parent RSS after idle unload: {idle_rss} kB");
    assert!(
        idle_rss < 40 * 1024,
        "parent RSS after idle unload: {idle_rss} kB"
    );
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    assert!(
        wait_exit(&mut child, Duration::from_secs(5)),
        "engine did not exit on SIGTERM"
    );
    assert!(!socket.exists(), "socket was not unlinked on SIGTERM");
    drop(client);
    let _ = std::fs::remove_dir_all(&dir);
}
