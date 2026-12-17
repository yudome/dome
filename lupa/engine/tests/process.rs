use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::{EngineClient, Residency};

fn temp_socket(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lupa-engine-process-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("lupa-engine.sock")
}

fn spawn_engine(socket: &PathBuf) -> Child {
    Command::new(env!("CARGO_BIN_EXE_lupa-engine"))
        .env("LUPA_ENGINE_SOCKET", socket)
        .env("LUPA_ENGINE_IDLE_MS", "60000")
        .env("LUPA_EYES_EP", "cpu")
        .env("LUPA_VOICE_MODEL", "linnet")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn lupa-engine")
}

fn connect_retry(socket: &PathBuf) -> EngineClient {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match EngineClient::connect_to(socket) {
            Ok(client) => return client,
            Err(error) => {
                assert!(Instant::now() < deadline, "connect failed: {error}");
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn wait_exit(child: &mut Child, timeout: Duration) -> bool {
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

#[test]
fn sigterm_clean_shutdown_unlinks_socket() {
    let socket = temp_socket("sigterm");
    let mut child = spawn_engine(&socket);
    let client = connect_retry(&socket);
    assert_eq!(client.status().unwrap().residency, Residency::default());
    assert!(client.speak("hello").is_err());
    assert!(client.cut().is_ok());
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    assert!(wait_exit(&mut child, Duration::from_secs(3)));
    assert!(!socket.exists());
    drop(client);
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
}

#[test]
fn sigint_without_client_unlinks_socket() {
    let socket = temp_socket("sigint");
    let mut child = spawn_engine(&socket);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "socket not created");
        thread::sleep(Duration::from_millis(10));
    }
    unsafe {
        libc::kill(child.id() as i32, libc::SIGINT);
    }
    assert!(wait_exit(&mut child, Duration::from_secs(3)));
    assert!(!socket.exists());
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
}
