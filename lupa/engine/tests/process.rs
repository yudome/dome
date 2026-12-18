use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::{EngineClient, Residency};

fn temp_socket(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("lupa-engine-process-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("lupa-engine.sock")
}

fn spawn_engine(socket: &PathBuf) -> Child {
    Command::new(env!("CARGO_BIN_EXE_lupa-engine"))
        .env("LUPA_ENGINE_SOCKET", socket)
        .env("LUPA_ENGINE_IDLE_MS", "60000")
        .env("LUPA_EYES_EP", "cpu")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn lupa-engine")
}

fn spawn_engine_with_worker(socket: &PathBuf, worker: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_lupa-engine"))
        .env("LUPA_ENGINE_SOCKET", socket)
        .env("LUPA_ENGINE_IDLE_MS", "60000")
        .env("LUPA_EYES_EP", "cpu")
        .env("LUPA_ENGINE_WORKER", worker)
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
    assert!(client.omni_cancel().is_ok());
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    assert!(wait_exit(&mut child, Duration::from_secs(3)));
    assert!(!socket.exists());
    drop(client);
    let _ = std::fs::remove_dir_all(socket.parent().unwrap());
}

#[test]
fn worker_abort_restarts_and_retries_command() {
    let socket = temp_socket("abort");
    let dir = socket.parent().unwrap().to_path_buf();
    let script = dir.join("abort-worker.py");
    fs::write(
        &script,
        r#"#!/usr/bin/env python3
import os
import signal
import sys
import time

base = os.path.dirname(os.path.abspath(__file__))
marker = os.path.join(base, "invocations")
pids = os.path.join(base, "pids")
count = 0
if os.path.exists(marker):
    count = int(open(marker).read().strip() or "0")
count += 1
open(marker, "w").write(str(count))
with open(pids, "a") as file:
    file.write(str(os.getpid()) + "\n")
commands = 0
for line in sys.stdin:
    commands += 1
    if count == 1 and commands == 2:
        open(os.path.join(base, "aborted"), "w").write(str(os.getpid()))
        os.kill(os.getpid(), signal.SIGABRT)
        time.sleep(1)
        os._exit(134)
    sys.stdout.write('{"ok":true,"residency":{"ears":true,"eyes":false,"omni":false,"placements":{}}}\n')
    sys.stdout.flush()
"#,
    )
    .unwrap();
    let mut permissions = fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&script, permissions).unwrap();

    let mut child = spawn_engine_with_worker(&socket, &script);
    let client = connect_retry(&socket);
    client.warm_with(true, false, false).unwrap();
    let status = client.status().unwrap();
    assert!(status.residency.ears);
    assert_eq!(fs::read_to_string(dir.join("invocations")).unwrap(), "2");
    assert_eq!(
        fs::read_to_string(dir.join("aborted"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let pids: Vec<u32> = fs::read_to_string(dir.join("pids"))
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect();
    assert_eq!(pids.len(), 2);
    assert_ne!(pids[0], pids[1]);
    assert!(status.residency.ears);

    drop(client);
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    assert!(wait_exit(&mut child, Duration::from_secs(3)));
    let _ = fs::remove_dir_all(&dir);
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
