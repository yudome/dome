mod bench;

use bench::{App, Bench};
use dome_remote::{calls::FORBIDDEN, rights::{Preset, Right, Rights}};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;

const FAKE: &str = "#!/bin/sh\necho \"{\\\"frame\\\":{\\\"n\\\":1,\\\"begun\\\":$2}}\"\nwhile read -r l; do\ncase \"$l\" in *copy*) echo '{\"copied\":\"word\"}'; continue;; *bye*) echo '{\"ended\":true}'; exit;; esac\necho \"{\\\"frame\\\":{\\\"heard\\\":$l}}\"\ndone\n";

fn program(b: &Bench) {
    let at = b.dir.path().join("screen");
    std::fs::write(&at, FAKE).unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

async fn term(app: &mut App) -> Value { loop { let v = app.next().await.expect("open"); if !v["term"].is_null() { return v["term"].clone() } } }

async fn until(app: &mut App, right: impl Fn(&Value) -> bool) -> Value { loop { let v = term(app).await; if right(&v) { return v } } }

#[tokio::test]
async fn a_shell_outlives_the_connection() {
    let mut b = Bench::new().await;
    program(&b);
    let mut app = b.with(Preset::Terminal.rights()).await;
    app.send(json!({"term": {"new": [90, 30]}})).await;
    assert_eq!(term(&mut app).await, json!({"tabs": [1], "open": 1}));
    assert_eq!(until(&mut app, |v| v["frame"]["begun"].is_object()).await["frame"]["begun"]["size"], json!([90, 30]));
    app.send(json!({"term": {"do": {"press": "c", "mods": 2, "shell": "rm"}}})).await;
    assert_eq!(until(&mut app, |v| v["frame"]["heard"]["press"].is_string()).await, json!({"id": 1, "frame": {"heard": {"press": "c", "mods": 2}}}));
    drop(app);
    let mut app = b.with(Preset::Terminal.rights()).await;
    app.send(json!({"term": {"list": true}})).await;
    assert_eq!(term(&mut app).await, json!({"tabs": [1]}));
    app.send(json!({"term": {"open": 1, "size": [80, 20]}})).await;
    assert_eq!(term(&mut app).await, json!({"tabs": [1], "open": 1}));
    until(&mut app, |v| v["frame"]["heard"] == json!({"size": [80, 20]})).await;
    until(&mut app, |v| v["frame"]["heard"] == json!({"watch": true})).await;
    app.send(json!({"term": {"do": {"copy": true}}})).await;
    assert_eq!(until(&mut app, |v| v["id"] == 1 && !v["frame"].is_object()).await, json!({"id": 1, "copied": "word"}));
    app.send(json!({"term": {"do": {"text": "bye"}}})).await;
    assert_eq!(until(&mut app, |v| v["tabs"].is_array()).await, json!({"tabs": [], "ended": 1}));
}

#[tokio::test]
async fn a_second_viewer_takes_over_and_a_closed_tab_is_gone() {
    let mut b = Bench::new().await;
    program(&b);
    let mut app = b.with(Preset::Terminal.rights()).await;
    app.send(json!({"term": {"new": [90, 30]}})).await;
    until(&mut app, |v| v["frame"].is_object()).await;
    let mut near = b.here().await;
    near.send(json!({"term": {"open": 1, "size": [80, 20]}})).await;
    until(&mut near, |v| v["frame"].is_object()).await;
    assert_eq!(until(&mut app, |v| v["taken"].is_number()).await, json!({"taken": 1}));
    app.send(json!({"term": {"do": {"text": "lost"}}})).await;
    near.send(json!({"term": {"do": {"text": "mine"}}})).await;
    until(&mut near, |v| { assert_ne!(v["frame"]["heard"]["text"], "lost"); v["frame"]["heard"]["text"] == "mine" }).await;
    near.send(json!({"term": {"end": 1}})).await;
    assert_eq!(until(&mut near, |v| v["tabs"].is_array()).await["tabs"], json!([]));
    near.send(json!({"term": {"open": 1, "size": [80, 20]}})).await;
    assert!(until(&mut near, |v| v["trouble"].is_string()).await["trouble"].as_str().unwrap().contains("gone"));
}

#[tokio::test]
async fn no_shell_without_the_right_and_none_after_it_is_taken() {
    let mut b = Bench::new().await;
    program(&b);
    let mut app = b.with(Preset::Full.rights().with(Right::Terminal, false)).await;
    for ask in [json!({"new": [90, 30]}), json!({"open": 1, "size": [9, 9]}), json!({"list": true}), json!({"end": 1})] {
        app.send(json!({"term": ask})).await;
        assert_eq!(term(&mut app).await, json!({"trouble": FORBIDDEN}));
    }
    drop(app);
    let mut app = b.with(Preset::Terminal.rights()).await;
    app.send(json!({"term": {"new": [90, 30]}})).await;
    until(&mut app, |v| v["frame"].is_object()).await;
    let id = b.keys().devices().unwrap()[0].id.clone();
    b.keys().allow(&id, Rights::none()).unwrap();
    app.send(json!({"term": {"do": {"text": "late"}}})).await;
    until(&mut app, |v| { assert_ne!(v["frame"]["heard"]["text"], "late"); v["trouble"] == FORBIDDEN }).await;
}

#[tokio::test]
async fn shells_end_with_the_computer_that_opened_them() {
    let b = Bench::new().await;
    program(&b);
    let (shells, (say, _said)) = (dome_remote::shells::Shells::default(), tokio::sync::mpsc::unbounded_channel());
    let _open = ["a", "b", ""].map(|by| shells.start(&b.dir.path().join("screen"), &json!([90, 30]), say.clone(), by).unwrap());
    shells.keep(|id| id == "a");
    assert_eq!(shells.tabs(), [1, 3]);
}

fn alive(pid: i32) -> bool {
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

#[tokio::test]
async fn terminals_run_in_their_own_scope() {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    if !std::path::Path::new("/proc/self/cgroup").exists() || !std::path::Path::new(&runtime).join("systemd/private").exists() { return }
    let b = Bench::new().await;
    let at = b.dir.path().join("screen");
    let cgroup_file = b.dir.path().join("cgroup");
    let script = format!("#!/bin/sh\ncat /proc/self/cgroup > '{}'\nwhile read -r l; do :; done\n", cgroup_file.display());
    std::fs::write(&at, script).unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (shells, (say, _said)) = (dome_remote::shells::Shells::default(), tokio::sync::mpsc::unbounded_channel());
    let _seat = shells.start(&at, &json!([90, 30]), say.clone(), "a").unwrap();
    let child = loop {
        if let Ok(text) = std::fs::read_to_string(&cgroup_file) {
            if !text.trim().is_empty() { break text.trim().to_string() }
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let own = std::fs::read_to_string("/proc/self/cgroup").unwrap();
    assert_ne!(child, own.trim());
    shells.end(1);
}

#[tokio::test]
async fn closing_a_terminal_ends_its_process() {
    let b = Bench::new().await;
    let at = b.dir.path().join("screen");
    let pidfile = b.dir.path().join("pid");
    let script = format!("#!/bin/sh\necho $$ > '{}'\nwhile read -r l; do :; done\n", pidfile.display());
    std::fs::write(&at, script).unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (shells, (say, _said)) = (dome_remote::shells::Shells::default(), tokio::sync::mpsc::unbounded_channel());
    let seat = shells.start(&at, &json!([90, 30]), say.clone(), "a").unwrap();
    drop(seat);
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pidfile) {
            if let Ok(pid) = text.trim().parse::<i32>() { break pid }
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert!(alive(pid));
    shells.end(1);
    for _ in 0..100 {
        if !alive(pid) { return }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the terminal process {pid} is still running");
}
