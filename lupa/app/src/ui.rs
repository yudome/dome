use std::fs;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lupa_agent::Orchestrator;
use lupa_engine::Listen;
use rustix::event::{PollFd, PollFlags};
use serde_json::Value;

use crate::shared::Shared;
use crate::util::{Shutdown, poll_timeout, wait_fd};

pub struct UiCtx {
    pub shared: Arc<Shared>,
    pub orchestrator: Arc<Orchestrator>,
}

pub fn spawn(
    listener: UnixListener,
    ctx: Arc<UiCtx>,
    shutdown: Shutdown,
) -> io::Result<JoinHandle<()>> {
    listener.set_nonblocking(true)?;
    thread::Builder::new()
        .name("lupa-ui".to_owned())
        .spawn(move || ui_loop(listener, ctx, shutdown))
        .map_err(|error| io::Error::other(error.to_string()))
}

pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    UnixListener::bind(path)
}

fn ui_loop(listener: UnixListener, ctx: Arc<UiCtx>, shutdown: Shutdown) {
    loop {
        if shutdown.is_set() {
            break;
        }
        let listener_fd = listener.as_fd();
        let shutdown_fd = shutdown.fd();
        let mut fds = [
            PollFd::new(&listener_fd, PollFlags::IN),
            PollFd::new(&shutdown_fd, PollFlags::IN),
        ];
        match poll_timeout(&mut fds, Duration::from_millis(1000)) {
            Ok(0) => continue,
            Ok(_) => {
                if fds[1]
                    .revents()
                    .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
                {
                    break;
                }
                if !fds[0].revents().intersects(PollFlags::IN) {
                    continue;
                }
            }
            Err(_) => break,
        }
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(true);
                    handle_connection(&ctx, &stream);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
}

fn handle_connection(ctx: &UiCtx, stream: &UnixStream) {
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut data = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        let mut reader = stream;
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => {
                data.extend_from_slice(&chunk[..count]);
                if data.contains(&b'\n') {
                    break;
                }
                if data.len() > 65_536 {
                    return;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if wait_fd(stream.as_fd(), PollFlags::IN, deadline).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
    let Ok(text) = String::from_utf8(data) else {
        return;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            handle_command(ctx, &value);
        }
    }
}

pub fn handle_command(ctx: &UiCtx, value: &Value) {
    let Some(object) = value.as_object() else {
        return;
    };
    if let Some(text) = object.get("send").and_then(Value::as_str) {
        send(ctx, text);
    }
    if let Some(tool) = object.get("tool") {
        handle_tool(ctx, tool);
    }
    if let Some(ink) = object.get("ink") {
        ctx.shared.add_user_stroke(ink);
    }
    if let Some(listen) = object.get("listen") {
        set_listen(ctx, listen);
    }
    if let Some(down) = object.get("ptt").and_then(Value::as_bool) {
        apply_listen(ctx, Listen::Ptt(down));
    }
    if let Some(confirm) = object.get("confirm") {
        handle_confirm(ctx, confirm, object.get("yes"));
    }
    if let Some(catalog) = object.get("catalog") {
        match lupa_mind::DaemonCatalog::from_json(catalog) {
            Ok(catalog) => ctx.shared.set_daemon_catalog(catalog),
            Err(error) => ctx
                .shared
                .log_app(&format!("daemon catalog rejected: {error}")),
        }
    }
    if let Some(autonomous) = object.get("autonomy").and_then(Value::as_bool) {
        ctx.orchestrator.set_autonomous(autonomous);
        ctx.shared.push_state();
    }
    if object.get("stop").and_then(Value::as_bool) == Some(true) {
        stop_all(ctx);
    }
    if object.get("kill").and_then(Value::as_bool) == Some(true) {
        kill_all(ctx);
    }
    crate::memory::handle_command(&ctx.shared, object);
    if let Some(id) = object.get("invoke").and_then(Value::as_str) {
        match id {
            "stop" => stop_all(ctx),
            "kill" => kill_all(ctx),
            "listen" => apply_listen(ctx, Listen::Toggle),
            "autonomy" => {
                let _ = ctx.orchestrator.toggle_autonomous();
                ctx.shared.push_state();
            }
            other => {
                ctx.orchestrator.voice(other);
            }
        }
    }
}

fn handle_tool(ctx: &UiCtx, value: &Value) {
    let Some(map) = value.as_object() else {
        return;
    };
    let Some(id) = map.get("id").and_then(Value::as_str) else {
        return;
    };
    let Some(on) = map.get("on").and_then(Value::as_bool) else {
        return;
    };
    ctx.shared.set_tool_active(id, on);
}

fn send(ctx: &UiCtx, text: &str) {
    ctx.shared.clear_lupa_strokes();
    ctx.shared.set_transcript(text);
    if ctx.orchestrator.is_locked() || text.trim().is_empty() {
        return;
    }
    if ctx.shared.toggle_tool_intent(text) {
        return;
    }
    let target = ctx.shared.target_window();
    ctx.shared.prepare_request_ink(target);
    if let Some(element) = ctx.shared.click_this_target(text, target)
        && let Some(direct) = ctx.shared.direct_actions()
    {
        direct.submit(
            &ctx.orchestrator,
            format!("click #{}", element.0),
            target,
            text,
        );
        ctx.shared.clear_active_ink();
        return;
    }
    ctx.orchestrator.reset_fast_path();
    let handled = ctx.orchestrator.fast_path_final(text, target);
    ctx.orchestrator.reset_fast_path();
    if handled {
        ctx.shared.clear_active_ink();
        return;
    }
    let windows = ctx.shared.window_summaries();
    let orchestrator = ctx.orchestrator.clone();
    let request = text.to_owned();
    let shared = ctx.shared.clone();
    let _ = thread::Builder::new()
        .name("lupa-plan".to_owned())
        .spawn(move || {
            let context = shared
                .memory()
                .map(|memory| memory.retrieve_block(&request))
                .unwrap_or_default();
            let context = context.trim();
            let memory_context = (!context.is_empty()).then_some(context);
            let _ = orchestrator.submit_with_windows(&request, &windows, memory_context);
        });
}

fn parse_listen(value: &Value) -> Option<Listen> {
    match value {
        Value::Bool(true) => Some(Listen::On),
        Value::Bool(false) => Some(Listen::Off),
        Value::String(text) => match text.as_str() {
            "on" => Some(Listen::On),
            "off" => Some(Listen::Off),
            "toggle" => Some(Listen::Toggle),
            "ptt" => Some(Listen::Ptt(true)),
            "ptt-up" | "ptt-off" => Some(Listen::Ptt(false)),
            _ => None,
        },
        Value::Object(map) => {
            let mode = map.get("mode").and_then(Value::as_str).unwrap_or("ptt");
            let down = map.get("down").and_then(Value::as_bool).unwrap_or(true);
            match mode {
                "on" => Some(Listen::On),
                "off" => Some(Listen::Off),
                "toggle" => Some(Listen::Toggle),
                "ptt" => Some(Listen::Ptt(down)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn set_listen(ctx: &UiCtx, value: &Value) {
    if let Some(mode) = parse_listen(value) {
        apply_listen(ctx, mode);
    }
}

fn apply_listen(ctx: &UiCtx, mode: Listen) {
    let fallback = match mode {
        Listen::On => true,
        Listen::Off => false,
        Listen::Toggle => !ctx.shared.listening(),
        Listen::Ptt(down) => down,
    };
    if !fallback {
        ctx.orchestrator.reset_fast_path();
        ctx.shared.update_state(|state| {
            state.partial.clear();
        });
    }
    if let Some(engine) = ctx.shared.engine() {
        if let Err(error) = engine.listen_async(mode, ctx.shared.clone(), fallback) {
            ctx.shared.log_app(&format!("engine listen queue: {error}"));
            ctx.shared.update_state(|state| {
                state.listening = fallback;
            });
        }
    } else {
        ctx.shared.update_state(|state| {
            state.listening = fallback;
        });
    }
}

fn handle_confirm(ctx: &UiCtx, confirm: &Value, outer_yes: Option<&Value>) {
    let (id, yes) = match confirm {
        Value::Object(map) => {
            let Some(id) = map.get("id").and_then(Value::as_str) else {
                return;
            };
            let yes = if let Some(flag) = map.get("yes").and_then(Value::as_bool) {
                flag
            } else if let Some(flag) = map.get("no").and_then(Value::as_bool) {
                !flag
            } else {
                return;
            };
            (id.to_owned(), yes)
        }
        Value::String(id) => {
            let Some(flag) = outer_yes.and_then(Value::as_bool) else {
                return;
            };
            (id.clone(), flag)
        }
        _ => return,
    };
    ctx.orchestrator.confirm(&id, yes);
    ctx.shared.push_state();
}

fn stop_all(ctx: &UiCtx) {
    if let Some(engine) = ctx.shared.engine() {
        let _ = engine.omni_cancel();
    }
    ctx.shared.cancel_input();
    ctx.orchestrator.stop_all();
    ctx.shared.release_held();
    ctx.shared.push_state();
}

fn kill_all(ctx: &UiCtx) {
    if let Some(engine) = ctx.shared.engine() {
        let _ = engine.omni_cancel();
    }
    ctx.shared.cancel_input();
    ctx.orchestrator.hard_kill();
    ctx.shared.release_held();
    ctx.shared.push_state();
}
