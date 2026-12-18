use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use lupa_core::ids::AgentId;
use lupa_hands::{Batch, Button, KeyError, PluginClient, Point, Preset, fb};
use crate::runner::DetailTable;

pub const TARGET_CLASS: &str = "lupa-bench-target";
pub const POINTER_BUTTON_LEFT: u32 = 272;

#[derive(Clone, Debug)]
pub enum Ev {
    Motion { ns: u64, seat: String, x: f64, y: f64 },
    PointerLeave { seat: String },
    KeyboardLeave { seat: String },
    Button { ns: u64, seat: String, button: u32, state: u32, x: f64, y: f64 },
    Axis { seat: String, axis: u32, value: f64 },
    Key {
        ns: u64,
        seat: String,
        state: u32,
        mods: u32,
        text: String,
    },
}

pub fn mono_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

pub fn hex_bytes(hex: &str) -> String {
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    let raw = hex.as_bytes();
    let mut i = 0;
    while i + 1 < raw.len() {
        let hi = (raw[i] as char).to_digit(16);
        let lo = (raw[i + 1] as char).to_digit(16);
        if let (Some(hi), Some(lo)) = (hi, lo) {
            bytes.push((hi * 16 + lo) as u8);
        }
        i += 2;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn parse_event(line: &str) -> Option<Ev> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 3 {
        return None;
    }
    let ns: u64 = parts[1].parse().ok()?;
    let seat = parts[2].to_string();
    match parts[0] {
        "P_LEAVE" => Some(Ev::PointerLeave { seat }),
        "K_LEAVE" => Some(Ev::KeyboardLeave { seat }),
        "P_MOTION" if parts.len() >= 5 => Some(Ev::Motion {
            ns,
            seat,
            x: parts[3].parse().ok()?,
            y: parts[4].parse().ok()?,
        }),
        "P_BUTTON" if parts.len() >= 5 => Some(Ev::Button {
            ns,
            seat,
            button: parts[3].parse().ok()?,
            state: parts[4].parse().ok()?,
            x: parts.get(5).and_then(|value| value.parse().ok()).unwrap_or(-1.0),
            y: parts.get(6).and_then(|value| value.parse().ok()).unwrap_or(-1.0),
        }),
        "P_AXIS" if parts.len() >= 5 => Some(Ev::Axis {
            seat,
            axis: parts[3].parse().ok()?,
            value: parts[4].parse().ok()?,
        }),
        "K_KEY" if parts.len() >= 6 => Some(Ev::Key {
            ns,
            seat,
            state: parts[4].parse().ok()?,
            mods: parts[5].parse().ok()?,
            text: hex_bytes(parts.get(6).copied().unwrap_or("")),
        }),
        _ => None,
    }
}

pub fn build_target() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("lupa-hands-bench-target");
    fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let header = dir.join("xdg-shell-client-protocol.h");
    let code = dir.join("xdg-shell-protocol.c");
    let xml = "/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml";
    let run = |program: &str, args: &[String]| -> Result<(), String> {
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "{program} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    };
    run(
        "wayland-scanner",
        &[
            "client-header".into(),
            xml.into(),
            header.to_string_lossy().into_owned(),
        ],
    )?;
    run(
        "wayland-scanner",
        &[
            "private-code".into(),
            xml.into(),
            code.to_string_lossy().into_owned(),
        ],
    )?;
    let pc = Command::new("pkg-config")
        .args(["--cflags", "--libs", "wayland-client", "xkbcommon"])
        .output()
        .map_err(|e| format!("pkg-config: {e}"))?;
    if !pc.status.success() {
        return Err("pkg-config wayland-client xkbcommon failed".into());
    }
    let flags: Vec<String> = String::from_utf8_lossy(&pc.stdout)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let src = dir.join("target.c");
    fs::write(&src, include_str!("../hands-target/target.c"))
        .map_err(|e| format!("write {}: {e}", src.display()))?;
    let bin = dir.join("target");
    let mut args = vec![
        "-O2".to_string(),
        "-Wall".to_string(),
        "-I".to_string(),
        dir.to_string_lossy().into_owned(),
        "-o".to_string(),
        bin.to_string_lossy().into_owned(),
        src.to_string_lossy().into_owned(),
        code.to_string_lossy().into_owned(),
    ];
    args.extend(flags);
    run("cc", &args)?;
    Ok(bin)
}

pub struct Target {
    pub child: Child,
    pub rx: Receiver<Ev>,
}

impl Target {
    pub fn spawn(class: &str, default_only: bool) -> Result<Self, String> {
        let bin = build_target()?;
        let mut command = Command::new(&bin);
        command.args(["--class", class]);
        if default_only {
            command.arg("--default-seat-only");
        }
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|e| format!("spawn target: {e}"))?;
        let stdout = child.stdout.take().ok_or("target stdout unavailable")?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(ev) = parse_event(&line) {
                    let _ = tx.send(ev);
                }
            }
        });
        Ok(Self { child, rx })
    }

    pub fn drain(&self) {
        while self.rx.try_recv().is_ok() {}
    }

    pub fn recv_until(&self, timeout: Duration, mut pred: impl FnMut(&Ev) -> bool) -> Option<Ev> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            match self.rx.recv_timeout(remaining) {
                Ok(ev) if pred(&ev) => return Some(ev),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    pub fn collect(&self) -> Vec<Ev> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Running {
    pub child: Child,
    pub pid: libc::pid_t,
    pub start_ns: u64,
    pub started: Instant,
}

impl Running {
    pub fn spawn(program: &str, args: &[String]) -> Result<Self, String> {
        let start_ns = mono_ns();
        let started = Instant::now();
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {program}: {e}"))?;
        let pid = child.id() as libc::pid_t;
        Ok(Self {
            child,
            pid,
            start_ns,
            started,
        })
    }

    pub fn spawn_stdin(program: &str, args: &[String], input: &str) -> Result<Self, String> {
        let start_ns = mono_ns();
        let started = Instant::now();
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {program}: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let pid = child.id() as libc::pid_t;
        Ok(Self {
            child,
            pid,
            start_ns,
            started,
        })
    }

    pub fn reap(mut self) -> (bool, f64, f64) {
        let mut status = 0;
        let mut rusage: libc::rusage = unsafe { std::mem::zeroed() };
        let result = unsafe { libc::wait4(self.pid, &mut status, 0, &mut rusage) };
        let wall_ms = self.started.elapsed().as_secs_f64() * 1e3;
        let cpu_ms = (rusage.ru_utime.tv_sec as f64 * 1e3
            + rusage.ru_utime.tv_usec as f64 / 1e3)
            + (rusage.ru_stime.tv_sec as f64 * 1e3
                + rusage.ru_stime.tv_usec as f64 / 1e3);
        let ok = result >= 0
            && libc::WIFEXITED(status)
            && libc::WEXITSTATUS(status) == 0;
        let _ = &mut self.child;
        (ok, cpu_ms, wall_ms)
    }

    pub fn start_ns(&self) -> u64 {
        self.start_ns
    }

    pub fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn self_cpu_ms() -> f64 {
    let mut rusage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe {
        libc::getrusage(libc::RUSAGE_SELF, &mut rusage);
    }
    (rusage.ru_utime.tv_sec as f64 * 1e3 + rusage.ru_utime.tv_usec as f64 / 1e3)
        + (rusage.ru_stime.tv_sec as f64 * 1e3 + rusage.ru_stime.tv_usec as f64 / 1e3)
}

pub fn hyprctl(args: &[&str]) -> Result<String, String> {
    let output = Command::new("hyprctl")
        .args(args)
        .output()
        .map_err(|e| format!("hyprctl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "hyprctl {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub address: u64,
    pub at_x: f64,
    pub at_y: f64,
    pub width: f64,
    pub height: f64,
    pub monitor: usize,
}

#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub name: String,
    pub scale: f64,
    pub focused: bool,
}

pub fn find_window(class: &str) -> Option<Win> {
    let raw = hyprctl(&["-j", "clients"]).ok()?;
    let clients: Vec<serde_json::Value> = serde_json::from_str(&raw).ok()?;
    for client in clients {
        if client["class"].as_str() != Some(class) {
            continue;
        }
        if client["mapped"].as_bool() != Some(true) || client["visible"].as_bool() != Some(true) {
            continue;
        }
        let address = client["address"].as_str()?;
        let address = u64::from_str_radix(address.trim_start_matches("0x"), 16).ok()?;
        let at = client["at"].as_array()?;
        let size = client["size"].as_array()?;
        return Some(Win {
            address,
            at_x: at.first()?.as_f64()?,
            at_y: at.get(1)?.as_f64()?,
            width: size.first()?.as_f64()?,
            height: size.get(1)?.as_f64()?,
            monitor: client["monitor"].as_u64()? as usize,
        });
    }
    None
}

pub fn monitors() -> Result<Vec<MonitorInfo>, String> {
    let raw = hyprctl(&["-j", "monitors"])?;
    let values: Vec<serde_json::Value> =
        serde_json::from_str(&raw).map_err(|e| format!("monitors json: {e}"))?;
    let mut out = Vec::new();
    for value in values {
        out.push(MonitorInfo {
            name: value["name"].as_str().unwrap_or("").to_string(),
            scale: value["scale"].as_f64().unwrap_or(1.0),
            focused: value["focused"].as_bool().unwrap_or(false),
        });
    }
    Ok(out)
}

pub fn focus_target() {
    let _ = hyprctl(&[
        "dispatch",
        &format!("hl.dsp.focus({{window=\"class:{TARGET_CLASS}\"}})"),
    ]);
}

pub fn wait_stable_window(
    class: &str,
    pred: impl Fn(&Win) -> bool,
    timeout: Duration,
) -> Result<Win, String> {
    let deadline = Instant::now() + timeout;
    let mut last: Option<Win> = None;
    let mut stable = 0;
    while Instant::now() < deadline {
        if let Some(win) = find_window(class)
            && pred(&win)
        {
            if last.as_ref() == Some(&win) {
                stable += 1;
                if stable >= 3 {
                    return Ok(win);
                }
            } else {
                last = Some(win);
                stable = 0;
            }
        }
        thread::sleep(Duration::from_millis(30));
    }
    Err(format!("window {class} did not settle"))
}

pub fn wait_stable_win(pred: impl Fn(&Win) -> bool, timeout: Duration) -> Result<Win, String> {
    wait_stable_window(TARGET_CLASS, pred, timeout)
}

pub fn wait_target_window() -> Result<Win, String> {
    wait_stable_window(TARGET_CLASS, |_| true, Duration::from_secs(6))?;
    focus_target();
    thread::sleep(Duration::from_millis(80));
    wait_stable_window(TARGET_CLASS, |_| true, Duration::from_secs(2))
}

pub fn active_window() -> Option<(u64, String)> {
    let raw = hyprctl(&["-j", "activewindow"]).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let address = value["address"].as_str()?;
    let address = u64::from_str_radix(address.trim_start_matches("0x"), 16).ok()?;
    Some((address, value["class"].as_str().unwrap_or("").to_string()))
}

pub fn cursor_pos() -> Result<(f64, f64), String> {
    let raw = hyprctl(&["-j", "cursorpos"])?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("cursorpos json: {e}"))?;
    Ok((
        value["x"].as_f64().ok_or("cursorpos x")?,
        value["y"].as_f64().ok_or("cursorpos y")?,
    ))
}

pub fn lua_repl(code: &str) -> Result<String, String> {
    hyprctl(&["repl", code])
}

pub fn set_monitor(name: &str, mode: &str, position: &str, scale: &str) -> Result<(), String> {
    let code = format!(
        "hl.monitor({{ output = \"{name}\", mode = \"{mode}\", position = \"{position}\", scale = \"{scale}\" }}); return \"ok\""
    );
    lua_repl(&code)?;
    thread::sleep(Duration::from_millis(250));
    Ok(())
}

pub fn user_pointer_move(x: f64, y: f64) -> Result<(), String> {
    let progress = Running::spawn(
        "yudaemond",
        &[
            "pointer".to_string(),
            format!("move:{},{}", x.round() as i32, y.round() as i32),
            "wait:5".to_string(),
        ],
    )?;
    progress.reap();
    Ok(())
}

pub fn user_pointer_move_points(points: &[(f64, f64)]) -> Vec<String> {
    let mut args = vec!["pointer".to_string()];
    for (i, (x, y)) in points.iter().enumerate() {
        args.push(format!("move:{},{}", x.round() as i32, y.round() as i32));
        if i + 1 < points.len() {
            args.push("wait:12".to_string());
        }
    }
    args
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = (p * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

pub fn summary(vals: &[f64]) -> Option<(f64, f64, f64)> {
    if vals.is_empty() {
        return None;
    }
    let mut sorted = vals.to_vec();
    sorted.sort_by(f64::total_cmp);
    Some((
        percentile(&sorted, 0.50),
        percentile(&sorted, 0.99),
        *sorted.last().unwrap(),
    ))
}

pub fn report_latency(
    tool: &str,
    operation: &str,
    vals: &[f64],
    walls: &[f64],
    cpus: &[f64],
    errors: usize,
) {
    match summary(vals) {
        Some((p50, p99, max)) => {
            let wall = summary(walls).map(|s| s.0).unwrap_or(0.0);
            let cpu = summary(cpus).map(|s| s.0).unwrap_or(0.0);
            let extra = if operation == "text" {
                format!(" chars_s={:.1}", 100.0 / (p50.max(1e-6) / 1000.0))
            } else {
                String::new()
            };
            println!(
                "[latency] {:<8} {:<6} n={:>2} p50={:.3}ms p99={:.3}ms max={:.3}ms err={} wall_p50={:.2}ms cpu_p50={:.2}ms{}",
                tool, operation, vals.len(), p50, p99, max, errors, wall, cpu, extra
            );
        }
        None => println!(
            "[latency] {:<8} {:<6} n=0 err={} unavailable",
            tool, operation, errors
        ),
    }
}

pub fn report_na(tool: &str, operation: &str, reason: &str) {
    println!("[latency] {:<8} {:<6} n/a ({})", tool, operation, reason);
}

pub fn tool_available(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(name).is_file())
        })
        .unwrap_or(false)
}

pub fn in_sandbox() -> bool {
    std::env::var_os("YUDAE_SANDBOX")
        .filter(|v| !v.is_empty())
        .is_some()
}

pub struct Lupa {
    pub client: PluginClient,
    pub agent: AgentId,
}

impl Lupa {
    pub fn connect(agent: u16) -> Result<Self, String> {
        let client = PluginClient::connect(
            AgentId(agent),
            0x7a00u16.wrapping_add(agent),
            Duration::from_secs(2),
        )
        .map_err(|e| format!("lupa connect agent {agent}: {e}"))?;
        Ok(Self {
            client,
            agent: AgentId(agent),
        })
    }

    pub fn drain_feedback(&mut self) {
        while let Ok(Some(_)) = self.client.wait_feedback(Duration::ZERO) {}
    }

    pub fn submit(
        &mut self,
        window: u64,
        batch: &Batch,
        start: Point,
    ) -> Result<(u64, usize), String> {
        self.drain_feedback();
        let mut ops = Vec::new();
        batch.encode_from(start, self.agent, window, &mut ops);
        let expected = ops.len();
        let started = mono_ns();
        self.client
            .submit(batch, window, start)
            .map_err(|e| format!("lupa submit: {e}"))?;
        Ok((started, expected))
    }

    pub fn wait_acks(&mut self, expected: usize, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut acks = 0usize;
        while acks < expected {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(format!("lupa ack timeout ({acks}/{expected})"));
            };
            match self.client.wait_feedback(remaining) {
                Ok(Some(feedback)) if feedback.kind == fb::ACK => acks += 1,
                Ok(Some(feedback)) if feedback.kind == fb::ERROR => {
                    return Err(format!(
                        "lupa error code {} kind {}",
                        feedback.code, feedback.reserved
                    ));
                }
                Ok(Some(_)) => {}
                Ok(None) => return Err(format!("lupa ack short ({acks}/{expected})")),
                Err(error) => return Err(format!("lupa feedback: {error}")),
            }
        }
        self.drain_feedback();
        Ok(())
    }

    pub fn submit_wait(
        &mut self,
        window: u64,
        batch: &Batch,
        start: Point,
        timeout: Duration,
    ) -> Result<(u64, f64, f64), String> {
        let cpu_before = self_cpu_ms();
        let (started, expected) = self.submit(window, batch, start)?;
        self.wait_acks(expected, timeout)?;
        let wall_ms = (mono_ns().saturating_sub(started)) as f64 / 1e6;
        let cpu_ms = (self_cpu_ms() - cpu_before).max(0.0);
        Ok((started, wall_ms, cpu_ms))
    }
}

pub fn key_code_error(error: KeyError) -> String {
    format!("key: {error}")
}


pub fn ascii100() -> String {
    let phrase =
        "the quick brown fox jumps over the lazy dog while the calm river flows past the old stone bridge and birds sing";
    phrase.chars().take(100).collect::<String>()
}

pub fn collect_typed(events: &[Ev], seat: &str) -> String {
    let mut out = String::new();
    for ev in events {
        if let Ev::Key { seat: s, state: 1, text, .. } = ev
            && s == seat
        {
            out.push_str(text);
        }
    }
    out
}

pub fn drain_for(target: &Target, ms: u64) -> Vec<Ev> {
    let deadline = Instant::now() + Duration::from_millis(ms);
    let mut out = Vec::new();
    while Instant::now() < deadline {
        if let Ok(ev) = target.rx.recv_timeout(Duration::from_millis(10)) {
            out.push(ev);
        }
    }
    out.extend(target.collect());
    out
}

pub fn ensure_pointer_over_target(target: &Target, win: &Win) {
    let x = win.at_x + win.width * 0.5;
    let y = win.at_y + win.height * 0.5;
    let _ = user_pointer_move(x, y);
    thread::sleep(Duration::from_millis(60));
    target.drain();
}


pub fn type_with_cli(
    target: &Target,
    seat: &str,
    program: &str,
    args: &[String],
    timeout: Duration,
) -> Result<String, String> {
    target.drain();
    let running = Running::spawn(program, args)?;
    let ok = {
        let (ok, _cpu, _wall) = running.reap();
        ok
    };
    let events = drain_for(target, 200);
    let got = collect_typed(&events, seat);
    if !ok {
        return Err("command failed".into());
    }
    let _ = timeout;
    Ok(got)
}

pub fn type_with_cli_stdin(
    target: &Target,
    seat: &str,
    program: &str,
    input: &str,
) -> Result<String, String> {
    target.drain();
    let running = Running::spawn_stdin(program, &[], input)?;
    let (ok, _cpu, _wall) = running.reap();
    let events = drain_for(target, 300);
    let got = collect_typed(&events, seat);
    if !ok {
        return Err("command failed".into());
    }
    Ok(got)
}

pub const WPM_CORPUS_TEXT: &str = include_str!("../fixtures/wpm.txt");
pub const WPM_MIN_SECONDS: f64 = 10.0;
pub const CLICK_MIN_SECONDS: f64 = 2.0;
pub const CLICK_TARGET_HALF: f64 = 24.0;
pub const CLICK_FIXED_HALF: f64 = 32.0;
const CLICK_BATCH: usize = 128;
const CLICK_MIN_SAMPLES: u64 = 10;

pub fn wpm_sentences() -> Vec<String> {
    WPM_CORPUS_TEXT
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn wpm_chunks() -> Vec<String> {
    let sentences = wpm_sentences();
    let last = sentences.len().saturating_sub(1);
    sentences
        .into_iter()
        .enumerate()
        .map(|(index, sentence)| if index == last { sentence } else { format!("{sentence} ") })
        .collect()
}

pub fn wpm_corpus() -> String {
    wpm_sentences().join(" ")
}

pub fn wpm_from_chars(correct: usize, elapsed_s: f64) -> f64 {
    if !elapsed_s.is_finite() || elapsed_s <= 0.0 {
        return 0.0;
    }
    correct as f64 / 5.0 * 60.0 / elapsed_s
}

pub fn clicks_from_pairs(clicks: u64, elapsed_s: f64) -> f64 {
    if !elapsed_s.is_finite() || elapsed_s <= 0.0 {
        return 0.0;
    }
    clicks as f64 * 60.0 / elapsed_s
}

pub fn correct_prefix_chars(expected: &str, got: &str) -> usize {
    expected
        .chars()
        .zip(got.chars())
        .take_while(|(expected, got)| expected == got)
        .count()
}

fn accuracy_percent(correct: usize, total: usize) -> f64 {
    if total == 0 {
        return 0.0;
    }
    correct as f64 / total as f64 * 100.0
}

fn finite_or_na(value: f64, digits: usize) -> String {
    if value.is_finite() {
        format!("{value:.digits$}")
    } else {
        "n/a".into()
    }
}

fn accuracy_or_na(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.2}%")
    } else {
        "n/a".into()
    }
}

fn preset_name(preset: Preset) -> &'static str {
    match preset {
        Preset::Deliberate => "deliberate",
        Preset::Balanced => "balanced",
        Preset::Fast => "fast",
        Preset::Instant => "instant",
    }
}

#[derive(Clone, Debug)]
pub struct WpmRow {
    pub variant: String,
    pub wpm: f64,
    pub accuracy: f64,
    pub correct: usize,
    pub total: usize,
    pub elapsed_s: f64,
    pub passes: u32,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct WpmResults {
    pub rows: Vec<WpmRow>,
    pub error: Option<String>,
}

impl WpmResults {
    pub fn lupa_max_wpm(&self) -> f64 {
        self.rows
            .iter()
            .filter(|row| row.variant.starts_with("lupa "))
            .map(|row| row.wpm)
            .filter(|value| value.is_finite())
            .fold(0.0, f64::max)
    }

    pub fn lupa_min_accuracy(&self) -> f64 {
        if self.error.is_some() {
            return 0.0;
        }
        let mut seen = false;
        let mut min = f64::INFINITY;
        for row in self.rows.iter().filter(|row| row.variant.starts_with("lupa ")) {
            seen = true;
            min = min.min(row.accuracy);
        }
        if seen && min.is_finite() { min } else { 0.0 }
    }

    pub fn detail(&self) -> DetailTable {
        let rows = self
            .rows
            .iter()
            .map(|row| {
                vec![
                    row.variant.clone(),
                    finite_or_na(row.wpm, 1),
                    accuracy_or_na(row.accuracy),
                    format!("{}/{}", row.correct, row.total),
                    if row.elapsed_s > 0.0 { format!("{:.2}s", row.elapsed_s) } else { "-".into() },
                    if row.passes > 0 { row.passes.to_string() } else { "-".into() },
                    row.note.clone(),
                ]
            })
            .collect();
        DetailTable {
            title: "hands.wpm".into(),
            headers: ["variant", "WPM", "accuracy", "correct/total", "elapsed", "passes", "note"]
                .map(str::to_owned)
                .to_vec(),
            rows,
            note: match &self.error {
                Some(error) => format!("error: {error}"),
                None => "WPM = correct characters / 5 / minutes, extrapolated to 60s from elapsed measured at the target; max is one text op per sentence. lupa-hands exposes Preset only for move/drag ops; Batch::type_text has no typing-pace option and the plugin drains queued commands without waiting on timestamps, so motion presets do not pace typing and only one lupa WPM row is reported.".into(),
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClickRow {
    pub variant: String,
    pub mode: String,
    pub clicks_per_min: f64,
    pub accuracy: f64,
    pub clicks: u64,
    pub hits: u64,
    pub elapsed_s: f64,
    pub move_ms: f64,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct ClickResults {
    pub rows: Vec<ClickRow>,
    pub error: Option<String>,
}

impl ClickResults {
    pub fn lupa_max_clicks(&self) -> f64 {
        self.rows
            .iter()
            .filter(|row| row.variant == "lupa" && row.mode.starts_with("fixed"))
            .map(|row| row.clicks_per_min)
            .filter(|value| value.is_finite())
            .fold(0.0, f64::max)
    }

    pub fn lupa_min_accuracy(&self) -> f64 {
        if self.error.is_some() {
            return 0.0;
        }
        let mut seen = false;
        let mut min = f64::INFINITY;
        for row in self.rows.iter().filter(|row| row.variant == "lupa" && row.clicks > 0) {
            seen = true;
            min = min.min(row.accuracy);
        }
        if seen && min.is_finite() { min } else { 0.0 }
    }

    pub fn detail(&self) -> DetailTable {
        let rows = self
            .rows
            .iter()
            .map(|row| {
                vec![
                    row.variant.clone(),
                    row.mode.clone(),
                    finite_or_na(row.clicks_per_min, 1),
                    accuracy_or_na(row.accuracy),
                    format!("{}/{}", row.hits, row.clicks),
                    if row.elapsed_s > 0.0 { format!("{:.2}s", row.elapsed_s) } else { "-".into() },
                    if row.move_ms.is_finite() { format!("{:.3}", row.move_ms) } else { "-".into() },
                    row.note.clone(),
                ]
            })
            .collect();
        DetailTable {
            title: "hands.clicks_per_min".into(),
            headers: ["variant", "mode", "clicks/min", "hit%", "hits/clicks", "elapsed", "move ms", "note"]
                .map(str::to_owned)
                .to_vec(),
            rows,
            note: match &self.error {
                Some(error) => format!("error: {error}"),
                None => "click = complete raw wl_pointer press+release pair at the target; each click is one Op::Click, target has no double-click recognizer, and no Op::Double is used, so rapid clicks are not merged. Random targets are uniform in the window margin and hit when the press is inside a 48x48 rect. Realistic elapsed is wall time from the first op submit to the last release at the target; move ms is the mean target timestamp delta from the first motion event of each move to its click release.".into(),
            },
        }
    }
}

fn na_wpm(tool: &str, note: &str) -> WpmRow {
    WpmRow {
        variant: format!("{tool} max"),
        wpm: f64::NAN,
        accuracy: f64::NAN,
        correct: 0,
        total: 0,
        elapsed_s: 0.0,
        passes: 0,
        note: note.to_owned(),
    }
}

fn na_click(variant: &str, mode: &str, note: &str) -> ClickRow {
    ClickRow {
        variant: variant.to_owned(),
        mode: mode.to_owned(),
        clicks_per_min: f64::NAN,
        accuracy: f64::NAN,
        clicks: 0,
        hits: 0,
        elapsed_s: 0.0,
        move_ms: f64::NAN,
        note: note.to_owned(),
    }
}

fn text_batches(chunks: &[String]) -> Vec<Batch> {
    let mut batches = Vec::new();
    let mut current = Batch::new();
    let mut ops = 0usize;
    for chunk in chunks {
        let cost = chunk.len().div_ceil(24) + 1;
        if ops > 0 && ops + cost > 900 {
            batches.push(current);
            current = Batch::new();
            ops = 0;
        }
        current = current.type_text(chunk);
        ops += cost;
    }
    if ops > 0 {
        batches.push(current);
    }
    batches
}

fn collect_key_text(
    target: &Target,
    seat: &str,
    expected_chars: usize,
    timeout: Duration,
) -> (String, u64) {
    let mut text = String::new();
    let mut last_ns = 0u64;
    let deadline = Instant::now() + timeout;
    while text.chars().count() < expected_chars {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        match target.rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(Ev::Key { ns, seat: event_seat, state: 1, text: piece, .. })
                if event_seat == seat =>
            {
                text.push_str(&piece);
                last_ns = last_ns.max(ns);
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    (text, last_ns)
}

fn measure_wpm_lupa_max(
    lupa: &mut Lupa,
    target: &Target,
    win: &Win,
    corpus: &str,
    chunks: &[String],
) -> Result<WpmRow, String> {
    target.drain();
    let batches = text_batches(chunks);
    let expected_chars = corpus.chars().count();
    let start_ns = mono_ns();
    let mut last_ns = 0u64;
    let mut total = 0usize;
    let mut correct = 0usize;
    let mut passes = 0u32;
    loop {
        target.drain();
        for batch in &batches {
            lupa.submit_wait(
                win.address,
                batch,
                Point::new(0.0, 0.0),
                Duration::from_secs(10),
            )?;
        }
        let (got, end_ns) =
            collect_key_text(target, "lupa-1", expected_chars, Duration::from_secs(10));
        if end_ns == 0 {
            return Err("lupa max: no text events at target".into());
        }
        last_ns = last_ns.max(end_ns);
        total += expected_chars;
        correct += correct_prefix_chars(corpus, &got);
        passes += 1;
        let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
        if elapsed_s >= WPM_MIN_SECONDS || passes >= 1000 {
            break;
        }
    }
    let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
    Ok(WpmRow {
        variant: "lupa max".into(),
        wpm: wpm_from_chars(correct, elapsed_s),
        accuracy: accuracy_percent(correct, total),
        correct,
        total,
        elapsed_s,
        passes,
        note: "one batch per pass; one text op per sentence".into(),
    })
}

fn measure_wpm_cli(
    target: &Target,
    seat: &str,
    tool: &str,
    args: &[String],
    corpus: &str,
) -> Result<WpmRow, String> {
    target.drain();
    let expected = corpus.chars().count();
    let start_ns = mono_ns();
    let mut last_ns = 0u64;
    let mut total = 0usize;
    let mut correct = 0usize;
    let mut passes = 0u32;
    loop {
        target.drain();
        let running = Running::spawn(tool, args)?;
        let (ok, _cpu, _wall) = running.reap();
        if !ok {
            return Err(format!("{tool} failed"));
        }
        let (got, end_ns) =
            collect_key_text(target, seat, expected, Duration::from_millis(1000));
        if end_ns == 0 {
            return Err(format!("{tool}: no text events at target"));
        }
        last_ns = last_ns.max(end_ns);
        total += expected;
        correct += correct_prefix_chars(corpus, &got);
        passes += 1;
        let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
        if elapsed_s >= WPM_MIN_SECONDS || passes >= 1000 {
            break;
        }
    }
    let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
    Ok(WpmRow {
        variant: format!("{tool} max"),
        wpm: wpm_from_chars(correct, elapsed_s),
        accuracy: accuracy_percent(correct, total),
        correct,
        total,
        elapsed_s,
        passes,
        note: "whole corpus per invocation".into(),
    })
}

fn measure_wpm_inner() -> Result<WpmResults, String> {
    let corpus = wpm_corpus();
    let chunks = wpm_chunks();
    let target = Target::spawn(TARGET_CLASS, false)?;
    let win = wait_target_window()?;
    focus_target();
    let mut lupa = Lupa::connect(1)?;
    let mut rows = Vec::new();
    rows.push(measure_wpm_lupa_max(&mut lupa, &target, &win, &corpus, &chunks)?);
    if tool_available("wtype") {
        match measure_wpm_cli(
            &target,
            "Hyprland",
            "wtype",
            std::slice::from_ref(&corpus),
            &corpus,
        ) {
            Ok(row) => rows.push(row),
            Err(error) => rows.push(na_wpm("wtype", &format!("error: {error}"))),
        }
    } else {
        rows.push(na_wpm("wtype", "not installed"));
    }
    if tool_available("wlrctl") {
        match measure_wpm_cli(
            &target,
            "Hyprland",
            "wlrctl",
            &["keyboard".into(), "type".into(), corpus.clone()],
            &corpus,
        ) {
            Ok(row) => rows.push(row),
            Err(error) => rows.push(na_wpm("wlrctl", &format!("error: {error}"))),
        }
    } else {
        rows.push(na_wpm("wlrctl", "not installed"));
    }
    if in_sandbox() {
        rows.push(na_wpm("ydotool", "skipped in sandbox: uinput hits host"));
    } else if tool_available("ydotool") {
        rows.push(na_wpm("ydotool", "uinput reference not run"));
    } else {
        rows.push(na_wpm("ydotool", "not installed"));
    }
    Ok(WpmResults { rows, error: None })
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn target(&mut self, win: &Win) -> (f64, f64) {
        let margin = 64.0f64.min(win.width * 0.2).min(win.height * 0.2);
        let span_x = (win.width - margin * 2.0).max(1.0);
        let span_y = (win.height - margin * 2.0).max(1.0);
        (margin + self.unit() * span_x, margin + self.unit() * span_y)
    }
}

fn inside_rect(x: f64, y: f64, cx: f64, cy: f64, half: f64) -> bool {
    (x - cx).abs() <= half && (y - cy).abs() <= half
}

fn wait_motion(target: &Target, seat: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match target.rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(Ev::Motion { seat: event_seat, .. }) if event_seat == seat => break,
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    target.drain();
}

type ClickObservation = (Vec<(f64, f64, u64)>, Option<u64>);

fn collect_click_events(
    target: &Target,
    seat: &str,
    expected: usize,
    timeout: Duration,
) -> Result<ClickObservation, String> {
    let deadline = Instant::now() + timeout;
    let mut press = None;
    let mut first_motion = None;
    let mut pairs = Vec::with_capacity(expected);
    while pairs.len() < expected {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(format!("click timeout ({}/{} pairs)", pairs.len(), expected));
        };
        match target.rx.recv_timeout(remaining) {
            Ok(Ev::Motion { ns, seat: event_seat, .. }) if event_seat == seat => {
                first_motion.get_or_insert(ns);
            }
            Ok(Ev::Button { ns, seat: event_seat, button, state, x, y })
                if event_seat == seat && button == POINTER_BUTTON_LEFT =>
            {
                if state == 1 {
                    press = Some((x, y));
                } else if state == 0 {
                    let (px, py) = press.take().ok_or("button release without press")?;
                    pairs.push((px, py, ns));
                }
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Err(format!("click timeout ({}/{} pairs)", pairs.len(), expected));
            }
        }
    }
    Ok((pairs, first_motion))
}

fn collect_click_pairs(
    target: &Target,
    seat: &str,
    expected: usize,
    timeout: Duration,
) -> Result<Vec<(f64, f64, u64)>, String> {
    collect_click_events(target, seat, expected, timeout).map(|(pairs, _)| pairs)
}

fn measure_clicks_lupa_fixed(
    lupa: &mut Lupa,
    target: &Target,
    win: &Win,
    center: (f64, f64),
) -> Result<ClickRow, String> {
    target.drain();
    let center_point = Point::new(center.0 as f32, center.1 as f32);
    lupa.submit_wait(
        win.address,
        &Batch::new().move_to(center_point, Preset::Instant),
        center_point,
        Duration::from_secs(3),
    )?;
    wait_motion(target, "lupa-1", Duration::from_millis(500));
    let mut batch = Batch::new();
    for _ in 0..CLICK_BATCH {
        batch = batch.click(Button::Left);
    }
    let start_ns = mono_ns();
    let mut last_ns = 0u64;
    let mut clicks = 0u64;
    let mut hits = 0u64;
    loop {
        target.drain();
        lupa.submit_wait(win.address, &batch, center_point, Duration::from_secs(10))?;
        let pairs = collect_click_pairs(target, "lupa-1", CLICK_BATCH, Duration::from_secs(5))?;
        for (x, y, ns) in pairs {
            clicks += 1;
            if inside_rect(x, y, center.0, center.1, CLICK_FIXED_HALF) {
                hits += 1;
            }
            last_ns = last_ns.max(ns);
        }
        let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
        if elapsed_s >= CLICK_MIN_SECONDS {
            break;
        }
    }
    let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
    Ok(ClickRow {
        variant: "lupa".into(),
        mode: "fixed max".into(),
        clicks_per_min: clicks_from_pairs(clicks, elapsed_s),
        accuracy: accuracy_percent(hits as usize, clicks as usize),
        clicks,
        hits,
        elapsed_s,
        move_ms: f64::NAN,
        note: format!("one {}-click batch per round trip", CLICK_BATCH),
    })
}

fn measure_clicks_lupa_preset(
    lupa: &mut Lupa,
    target: &Target,
    win: &Win,
    center: (f64, f64),
    preset: Preset,
) -> Result<ClickRow, String> {
    target.drain();
    let mut rng = Lcg(0x9e3779b97f4a7c15);
    let mut current = Point::new(center.0 as f32, center.1 as f32);
    let mut wall_start_ns = 0u64;
    let mut last_release_ns = 0u64;
    let mut move_total_ms = 0.0f64;
    let mut move_count = 0usize;
    let mut clicks = 0u64;
    let mut hits = 0u64;
    loop {
        let (tx, ty) = rng.target(win);
        let destination = Point::new(tx as f32, ty as f32);
        let batch = Batch::new().move_to(destination, preset).click(Button::Left);
        let submit_wall_ns = mono_ns();
        if clicks == 0 {
            wall_start_ns = submit_wall_ns;
        }
        lupa.submit_wait(win.address, &batch, current, Duration::from_secs(5))?;
        let (pairs, first_motion) = collect_click_events(target, "lupa-1", 1, Duration::from_secs(5))?;
        for (x, y, ns) in pairs {
            clicks += 1;
            if inside_rect(x, y, tx, ty, CLICK_TARGET_HALF) {
                hits += 1;
            }
            if let Some(first_motion) = first_motion {
                move_total_ms += ns.saturating_sub(first_motion) as f64 / 1e6;
                move_count += 1;
            }
            last_release_ns = last_release_ns.max(ns);
        }
        current = destination;
        let elapsed_s = last_release_ns.saturating_sub(wall_start_ns) as f64 / 1e9;
        if elapsed_s >= CLICK_MIN_SECONDS && clicks >= CLICK_MIN_SAMPLES {
            break;
        }
    }
    let elapsed_s = mono_ns().saturating_sub(wall_start_ns) as f64 / 1e9;
    Ok(ClickRow {
        variant: "lupa".into(),
        mode: format!("random {}", preset_name(preset)),
        clicks_per_min: clicks_from_pairs(clicks, elapsed_s),
        accuracy: accuracy_percent(hits as usize, clicks as usize),
        clicks,
        hits,
        elapsed_s,
        move_ms: if move_count > 0 { move_total_ms / move_count as f64 } else { f64::NAN },
        note: "op submit -> target release wall; move ms = first motion -> release".into(),
    })
}

fn measure_clicks_wlrctl_fixed(target: &Target, win: &Win, center: (f64, f64)) -> Result<ClickRow, String> {
    focus_target();
    ensure_pointer_over_target(target, win);
    let nudge = |dx: &str| -> Result<(), String> {
        let running = Running::spawn(
            "wlrctl",
            &["pointer".into(), "move".into(), dx.into(), "0".into()],
        )?;
        let (ok, _cpu, _wall) = running.reap();
        if !ok { return Err("wlrctl pointer move failed".into()); }
        Ok(())
    };
    nudge("1")?;
    nudge("-1")?;
    thread::sleep(Duration::from_millis(20));
    target.drain();
    let start_ns = mono_ns();
    let mut last_ns = 0u64;
    let mut clicks = 0u64;
    let mut hits = 0u64;
    loop {
        target.drain();
        let running = Running::spawn(
            "wlrctl",
            &["pointer".into(), "click".into(), "left".into()],
        )?;
        let (ok, _cpu, _wall) = running.reap();
        if !ok {
            return Err("wlrctl click failed".into());
        }
        let pairs = collect_click_pairs(target, "Hyprland", 1, Duration::from_secs(2))?;
        for (x, y, ns) in pairs {
            clicks += 1;
            if inside_rect(x, y, center.0, center.1, CLICK_FIXED_HALF) {
                hits += 1;
            }
            last_ns = last_ns.max(ns);
        }
        let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
        if elapsed_s >= CLICK_MIN_SECONDS && clicks >= CLICK_MIN_SAMPLES {
            break;
        }
    }
    let elapsed_s = last_ns.saturating_sub(start_ns) as f64 / 1e9;
    Ok(ClickRow {
        variant: "wlrctl".into(),
        mode: "fixed max".into(),
        clicks_per_min: clicks_from_pairs(clicks, elapsed_s),
        accuracy: accuracy_percent(hits as usize, clicks as usize),
        clicks,
        hits,
        elapsed_s,
        move_ms: f64::NAN,
        note: "one wlrctl pointer click process per click".into(),
    })
}

fn measure_clicks_wlrctl_random(target: &Target, win: &Win, center: (f64, f64)) -> Result<ClickRow, String> {
    ensure_pointer_over_target(target, win);
    let mut rng = Lcg(0x9e3779b97f4a7c15);
    let mut tracked = center;
    let mut wall_start_ns = 0u64;
    let mut last_release_ns = 0u64;
    let mut move_total_ms = 0.0f64;
    let mut move_count = 0usize;
    let mut clicks = 0u64;
    let mut hits = 0u64;
    loop {
        let (tx, ty) = rng.target(win);
        let dx = (tx - tracked.0).round() as i32;
        let dy = (ty - tracked.1).round() as i32;
        target.drain();
        if clicks == 0 {
            wall_start_ns = mono_ns();
        }
        let moving = Running::spawn(
            "wlrctl",
            &[
                "pointer".into(),
                "move".into(),
                dx.to_string(),
                dy.to_string(),
            ],
        )?;
        let (ok, _cpu, _wall) = moving.reap();
        if !ok {
            return Err("wlrctl pointer move failed".into());
        }
        let clicking = Running::spawn(
            "wlrctl",
            &["pointer".into(), "click".into(), "left".into()],
        )?;
        let (ok, _cpu, _wall) = clicking.reap();
        if !ok {
            return Err("wlrctl click failed".into());
        }
        tracked.0 += f64::from(dx);
        tracked.1 += f64::from(dy);
        let (pairs, first_motion) = collect_click_events(target, "Hyprland", 1, Duration::from_secs(2))?;
        for (x, y, ns) in pairs {
            clicks += 1;
            if inside_rect(x, y, tx, ty, CLICK_TARGET_HALF) {
                hits += 1;
            }
            if let Some(first_motion) = first_motion {
                move_total_ms += ns.saturating_sub(first_motion) as f64 / 1e6;
                move_count += 1;
            }
            last_release_ns = last_release_ns.max(ns);
        }
        let elapsed_s = last_release_ns.saturating_sub(wall_start_ns) as f64 / 1e9;
        if elapsed_s >= CLICK_MIN_SECONDS && clicks >= CLICK_MIN_SAMPLES {
            break;
        }
    }
    let elapsed_s = mono_ns().saturating_sub(wall_start_ns) as f64 / 1e9;
    Ok(ClickRow {
        variant: "wlrctl".into(),
        mode: "random".into(),
        clicks_per_min: clicks_from_pairs(clicks, elapsed_s),
        accuracy: accuracy_percent(hits as usize, clicks as usize),
        clicks,
        hits,
        elapsed_s,
        move_ms: if move_count > 0 { move_total_ms / move_count as f64 } else { f64::NAN },
        note: "wlrctl relative move to random rect, then click".into(),
    })
}

fn measure_clicks_inner() -> Result<ClickResults, String> {
    let target = Target::spawn(TARGET_CLASS, false)?;
    let win = wait_target_window()?;
    focus_target();
    ensure_pointer_over_target(&target, &win);
    let center = (win.width * 0.5, win.height * 0.5);
    let mut lupa = Lupa::connect(1)?;
    let mut rows = Vec::new();
    rows.push(measure_clicks_lupa_fixed(&mut lupa, &target, &win, center)?);
    for preset in [Preset::Deliberate, Preset::Balanced, Preset::Fast, Preset::Instant] {
        rows.push(measure_clicks_lupa_preset(&mut lupa, &target, &win, center, preset)?);
    }
    if tool_available("wlrctl") {
        match measure_clicks_wlrctl_fixed(&target, &win, center) {
            Ok(row) => rows.push(row),
            Err(error) => rows.push(na_click("wlrctl", "fixed max", &format!("error: {error}"))),
        }
        match measure_clicks_wlrctl_random(&target, &win, center) {
            Ok(row) => rows.push(row),
            Err(error) => rows.push(na_click("wlrctl", "random", &format!("error: {error}"))),
        }
    } else {
        rows.push(na_click("wlrctl", "fixed max", "not installed"));
        rows.push(na_click("wlrctl", "random", "not installed"));
    }
    rows.push(na_click("wtype", "n/a", "typing only"));
    if in_sandbox() {
        rows.push(na_click("ydotool", "n/a", "skipped in sandbox: uinput hits host"));
    } else if tool_available("ydotool") {
        rows.push(na_click("ydotool", "n/a", "uinput reference not run"));
    } else {
        rows.push(na_click("ydotool", "n/a", "not installed"));
    }
    Ok(ClickResults { rows, error: None })
}

pub fn measure_wpm() -> WpmResults {
    match measure_wpm_inner() {
        Ok(results) => results,
        Err(error) => WpmResults { rows: Vec::new(), error: Some(error) },
    }
}

static WPM_RESULTS: OnceLock<WpmResults> = OnceLock::new();
static CLICK_RESULTS: OnceLock<ClickResults> = OnceLock::new();

pub fn wpm_results() -> &'static WpmResults {
    WPM_RESULTS.get_or_init(measure_wpm)
}

pub fn clicks_results() -> &'static ClickResults {
    CLICK_RESULTS.get_or_init(|| match measure_clicks_inner() {
        Ok(results) => results,
        Err(error) => ClickResults { rows: Vec::new(), error: Some(error) },
    })
}

pub fn measure_clicks() -> ClickResults {
    match measure_clicks_inner() {
        Ok(results) => results,
        Err(error) => ClickResults { rows: Vec::new(), error: Some(error) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wpm_fixture_is_fixed_public_domain_prose() {
        let sentences = wpm_sentences();
        let corpus = wpm_corpus();
        let words = corpus.split_whitespace().count();
        assert!(sentences.len() > 20, "sentences={}", sentences.len());
        assert!((1900..=2200).contains(&words), "words={words}");
        assert!(corpus.is_ascii(), "fixture must be ASCII");
        assert_eq!(wpm_chunks().concat(), corpus);
    }

    #[test]
    fn wpm_and_click_formulas_extrapolate_per_minute() {
        assert!((wpm_from_chars(500, 10.0) - 600.0).abs() < 1e-9);
        assert_eq!(wpm_from_chars(10, 0.0), 0.0);
        assert!((clicks_from_pairs(300, 30.0) - 600.0).abs() < 1e-9);
        assert_eq!(clicks_from_pairs(10, 0.0), 0.0);
    }

    #[test]
    fn correct_prefix_counts_only_matching_leading_characters() {
        assert_eq!(correct_prefix_chars("hello", "hello"), 5);
        assert_eq!(correct_prefix_chars("hello", "heXlo"), 2);
        assert_eq!(correct_prefix_chars("hello", "he"), 2);
        assert_eq!(correct_prefix_chars("hello", ""), 0);
    }

    #[test]
    fn button_events_carry_target_local_coordinates() {
        let event = parse_event("P_BUTTON 42 lupa-1 272 1 12.500 34.250").unwrap();
        match event {
            Ev::Button { seat, button, state, x, y, .. } => {
                assert_eq!(seat, "lupa-1");
                assert_eq!(button, POINTER_BUTTON_LEFT);
                assert_eq!(state, 1);
                assert!((x - 12.5).abs() < 1e-9);
                assert!((y - 34.25).abs() < 1e-9);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn accuracy_gate_uses_worst_lupa_row_not_reference_rows() {
        let row = |variant: &str, accuracy: f64| WpmRow {
            variant: variant.into(),
            wpm: 1.0,
            accuracy,
            correct: 100,
            total: 100,
            elapsed_s: 1.0,
            passes: 1,
            note: String::new(),
        };
        let results = WpmResults {
            rows: vec![row("lupa max", 100.0), row("lupa fast", 99.5), row("wtype max", 0.0)],
            error: None,
        };
        assert_eq!(results.lupa_min_accuracy(), 99.5);
    }

    #[test]
    fn click_accuracy_gate_uses_worst_lupa_row() {
        let row = |mode: &str, accuracy: f64| ClickRow {
            variant: "lupa".into(),
            mode: mode.into(),
            clicks_per_min: 1.0,
            accuracy,
            clicks: 10,
            hits: 10,
            elapsed_s: 1.0,
            move_ms: f64::NAN,
            note: String::new(),
        };
        let results = ClickResults {
            rows: vec![row("fixed max", 100.0), row("random fast", 90.0), row("wlrctl", 100.0)],
            error: None,
        };
        assert_eq!(results.lupa_max_clicks(), 1.0);
        assert_eq!(results.lupa_min_accuracy(), 90.0);
    }
}
