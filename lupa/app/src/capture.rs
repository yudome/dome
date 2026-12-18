use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lupa_agent::Orchestrator;
use lupa_core::pool::PoolView;
use lupa_core::proto::{MediaDesc, media};
use lupa_core::ring::Consumer;
use lupa_eyes::{Detection, Rect, Rgba};
use lupa_hands::{
    CAPTURE_AGENT, CaptureMeta, ConnectOpts, Feedback, PluginClient, fb, resolve_socket_path,
};
use rustix::event::{PollFd, PollFlags};
use rustix::io::{Errno, dup};
use serde_json::Value;

use crate::WindowLister;
use crate::a11y::A11yHandle;
use crate::engine::EngineHandle;
use crate::plugin::FeedbackEvent;
use crate::shared::{PerceptionView, Shared};
use crate::util::{Shutdown, connect_unix, drain_eventfd, poll_timeout};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSpec {
    pub id: u64,
    pub pid: u32,
    pub title: String,
    pub origin: (i32, i32),
    pub size: (u32, u32),
}

struct CaptureConn {
    client: Arc<Mutex<PluginClient>>,
    feedback_poll: OwnedFd,
    media_poll: OwnedFd,
    socket_fd: OwnedFd,
    media: Consumer<MediaDesc>,
    pool: PoolView,
}

fn connect_capture(path: Option<&Path>, timeout: Duration) -> Result<CaptureConn, String> {
    let opts = ConnectOpts { capture: true };
    let mut client = match path {
        Some(path) => PluginClient::connect_to_with(path, CAPTURE_AGENT, 0, timeout, opts),
        None => {
            let path = resolve_socket_path().map_err(|error| error.to_string())?;
            PluginClient::connect_to_with(&path, CAPTURE_AGENT, 0, timeout, opts)
        }
    }
    .map_err(|error| error.to_string())?;
    let feedback_poll = dup(client.feedback_event_fd()).map_err(|error| error.to_string())?;
    let media_fd = client
        .media_event_fd()
        .ok_or_else(|| "capture media event missing".to_owned())?;
    let media_poll = dup(media_fd).map_err(|error| error.to_string())?;
    let socket_fd = dup(client.socket_fd()).map_err(|error| error.to_string())?;
    let capture = client
        .capture()
        .ok_or_else(|| "capture pool missing".to_owned())?;
    let media = capture.media;
    let pool = capture.pool;
    Ok(CaptureConn {
        client: Arc::new(Mutex::new(client)),
        feedback_poll,
        media_poll,
        socket_fd,
        media,
        pool,
    })
}

struct FrameAssembly {
    window: u64,
    width: u32,
    height: u32,
    cols: u32,
    rows: u32,
    scale: f32,
    data: Vec<u8>,
    frames: u32,
    tiles: u32,
    dirty: bool,
    changed: Vec<Rect>,
}

fn scale_rect(rect: Rect, scale: f32) -> Rect {
    let inv = 1.0 / scale.max(0.01);
    let x = (rect.x as f32 * inv).round() as i32;
    let y = (rect.y as f32 * inv).round() as i32;
    let width = ((rect.w as f32 * inv).round() as i32).max(1);
    let height = ((rect.h as f32 * inv).round() as i32).max(1);
    Rect::new(x.max(0), y.max(0), width, height)
}

fn copy_tile(assembly: &mut FrameAssembly, desc: &MediaDesc, data: &[u8]) {
    let source_stride = desc.stride.max(desc.width.saturating_mul(4)) as usize;
    let tile_x = desc.tile_x() as usize;
    let tile_y = desc.tile_y() as usize;
    if tile_x >= assembly.width as usize
        || tile_y >= assembly.height as usize
        || desc.width == 0
        || desc.height == 0
        || data.len() < source_stride
    {
        return;
    }
    for row in 0..desc.height as usize {
        let y = tile_y + row;
        if y >= assembly.height as usize {
            break;
        }
        let source_start = row * source_stride;
        let pixels = (desc.width as usize).min(assembly.width as usize - tile_x);
        let bytes = pixels * 4;
        if source_start + bytes > data.len() {
            break;
        }
        let target_start = (y * assembly.width as usize + tile_x) * 4;
        assembly.data[target_start..target_start + bytes]
            .copy_from_slice(&data[source_start..source_start + bytes]);
    }
}

fn apply_tile(
    assembly: &mut FrameAssembly,
    desc: &MediaDesc,
    data: Option<&[u8]>,
    pending_frames: &mut BTreeSet<u32>,
) {
    if desc.frames != assembly.frames {
        let had_tiles = assembly.dirty;
        assembly.frames = desc.frames;
        assembly.tiles = 0;
        assembly.changed.clear();
        if had_tiles {
            pending_frames.insert(desc.stream_id);
        }
    }
    if let Some(bytes) = data {
        copy_tile(assembly, desc, bytes);
    }
    assembly.changed.push(Rect::new(
        desc.tile_x() as i32,
        desc.tile_y() as i32,
        desc.width as i32,
        desc.height as i32,
    ));
    assembly.tiles = assembly.tiles.saturating_add(1);
    assembly.dirty = true;
    let expected = assembly.cols.saturating_mul(assembly.rows).max(1);
    if assembly.tiles >= expected {
        assembly.tiles = 0;
        pending_frames.insert(desc.stream_id);
    }
}

const OMNI_FRAME_MAX_SIDE: u32 = 448;
const OMNI_FRAME_INTERVAL: Duration = Duration::from_secs(1);

fn downscale_rgba(frame: &Rgba, max_side: u32) -> Rgba {
    let long = frame.width.max(frame.height);
    if long <= max_side || frame.width == 0 || frame.height == 0 {
        return frame.clone();
    }
    let scale = max_side as f32 / long as f32;
    let dst_w = ((frame.width as f32 * scale).round() as u32).max(1);
    let dst_h = ((frame.height as f32 * scale).round() as u32).max(1);
    let mut data = vec![0u8; dst_w as usize * dst_h as usize * 4];
    for y in 0..dst_h {
        let sy = ((u64::from(y) * u64::from(frame.height)) / u64::from(dst_h))
            .min(u64::from(frame.height) - 1) as usize;
        for x in 0..dst_w {
            let sx = ((u64::from(x) * u64::from(frame.width)) / u64::from(dst_w))
                .min(u64::from(frame.width) - 1) as usize;
            let src = (sy * frame.width as usize + sx) * 4;
            let dst = (y as usize * dst_w as usize + x as usize) * 4;
            data[dst..dst + 4].copy_from_slice(&frame.data[src..src + 4]);
        }
    }
    Rgba::new(dst_w, dst_h, data)
}

fn crop_rgba(frame: &Rgba, rect: Rect) -> Option<Rgba> {
    let x0 = rect.x.clamp(0, frame.width as i32) as usize;
    let y0 = rect.y.clamp(0, frame.height as i32) as usize;
    let x1 = rect.right().clamp(0, frame.width as i32) as usize;
    let y1 = rect.bottom().clamp(0, frame.height as i32) as usize;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let width = x1 - x0;
    let height = y1 - y0;
    let mut data = Vec::with_capacity(width * height * 4);
    for y in y0..y1 {
        let start = (y * frame.width as usize + x0) * 4;
        data.extend_from_slice(&frame.data[start..start + width * 4]);
    }
    Some(Rgba::new(width as u32, height as u32, data))
}

fn frame_hash(frame: &Rgba) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in frame.width
        .to_le_bytes()
        .into_iter()
        .chain(frame.height.to_le_bytes())
        .chain(frame.data.iter().copied())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn parse_window_address(value: &Value) -> Option<u64> {
    match value {
        Value::String(text) => {
            let hex = text
                .strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))
                .unwrap_or(text);
            u64::from_str_radix(hex, 16).ok()
        }
        Value::Number(number) => number.as_u64(),
        _ => None,
    }
}

fn hyprctl_windows() -> Vec<WindowSpec> {
    let binary = env::var_os("LUPA_HYPRCTL")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("hyprctl"));
    let (sender, receiver) = std::sync::mpsc::channel();
    let _ = thread::Builder::new()
        .name("lupa-hyprctl".to_owned())
        .spawn(move || {
            let mut command = Command::new(binary);
            command.args(["clients", "-j"]);
            let _ = sender.send(command.output());
        });
    let Ok(Ok(output)) = receiver.recv_timeout(Duration::from_millis(800)) else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_slice::<Value>(&output.stdout) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    for item in items {
        let mapped = item.get("mapped").and_then(Value::as_bool).unwrap_or(false);
        let visible = item.get("visible").and_then(Value::as_bool).unwrap_or(true);
        let hidden = item.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        if !mapped || !visible || hidden {
            continue;
        }
        let Some(id) = item.get("address").and_then(parse_window_address) else {
            continue;
        };
        if id == 0 {
            continue;
        }
        let pid = item.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let origin = item
            .get("at")
            .and_then(Value::as_array)
            .filter(|values| values.len() >= 2)
            .map(|values| {
                (
                    values[0].as_i64().unwrap_or(0) as i32,
                    values[1].as_i64().unwrap_or(0) as i32,
                )
            })
            .unwrap_or((0, 0));
        let size = item
            .get("size")
            .and_then(Value::as_array)
            .filter(|values| values.len() >= 2)
            .map(|values| {
                (
                    values[0].as_u64().unwrap_or(0) as u32,
                    values[1].as_u64().unwrap_or(0) as u32,
                )
            })
            .unwrap_or((0, 0));
        windows.push(WindowSpec {
            id,
            pid,
            title,
            origin,
            size,
        });
    }
    windows.sort_by_key(|window| window.id);
    windows.dedup_by_key(|window| window.id);
    windows
}

fn listed_windows(lister: Option<&WindowLister>) -> Vec<WindowSpec> {
    match lister {
        Some(lister) => lister(),
        None => hyprctl_windows(),
    }
}

fn desired_windows(listed: &[WindowSpec], shared: &Shared) -> Vec<u64> {
    let mut windows = BTreeSet::new();
    for window in listed {
        if window.id != 0 {
            windows.insert(window.id);
        }
    }
    for window in shared.target_windows() {
        if window != 0 {
            windows.insert(window);
        }
    }
    windows.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn refresh_windows(
    client: &mut PluginClient,
    lister: Option<&WindowLister>,
    a11y: Option<&A11yHandle>,
    shared: &Shared,
    requested: &mut HashSet<u64>,
    fallback_zero: &mut bool,
    last_error: &mut Option<String>,
) {
    let listed = listed_windows(lister);
    shared.note_window_specs(&listed);
    if let Some(a11y) = a11y {
        shared.register_windows_pending(&listed);
        a11y.sync_windows(listed.clone());
    }
    let desired = desired_windows(&listed, shared);
    let desired_set: BTreeSet<u64> = desired.iter().copied().collect();
    for &window in &desired {
        if requested.contains(&window) {
            continue;
        }
        match client.request_capture(window, true, true) {
            Ok(()) => {
                requested.insert(window);
                *last_error = None;
            }
            Err(error) => {
                let message = error.to_string();
                if last_error.as_deref() != Some(message.as_str()) {
                    shared.log_app(&format!("capture request failed: {message}"));
                    *last_error = Some(message);
                }
            }
        }
    }
    requested.retain(|window| desired_set.contains(window));
    if !*fallback_zero && requested.is_empty() {
        match client.request_capture(0, true, true) {
            Ok(()) => *fallback_zero = true,
            Err(error) => {
                let message = error.to_string();
                if last_error.as_deref() != Some(message.as_str()) {
                    shared.log_app(&format!("capture focus request failed: {message}"));
                    *last_error = Some(message);
                }
            }
        }
    }
}

fn hypr_event_socket() -> Option<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let signature =
        env::var_os("HYPRLAND_INSTANCE_SIGNATURE").filter(|value| !value.is_empty())?;
    let path = runtime.join("hypr").join(signature).join(".socket2.sock");
    path.exists().then_some(path)
}

fn drain_hypr_events(fd: &OwnedFd, buffer: &mut Vec<u8>) -> (bool, bool) {
    let mut refresh = false;
    let mut closed = false;
    loop {
        let mut chunk = [0u8; 4096];
        match rustix::io::read(fd, &mut chunk) {
            Ok(0) => {
                closed = true;
                break;
            }
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
            Err(Errno::AGAIN) => break,
            Err(Errno::INTR) => continue,
            Err(_) => {
                closed = true;
                break;
            }
        }
    }
    while let Some(pos) = buffer.iter().position(|&byte| byte == b'\n') {
        let line: Vec<u8> = buffer.drain(..=pos).collect();
        let text = String::from_utf8_lossy(&line[..line.len().saturating_sub(1)]);
        if [
            "openwindow>>",
            "closewindow>>",
            "movewindow>>",
            "activewindow>>",
            "workspace>>",
            "focusedmon>>",
            "windowtitle>>",
            "createwindow>>",
            "destroywindow>>",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
        {
            refresh = true;
        }
    }
    (refresh, closed)
}

#[allow(clippy::too_many_arguments)]
pub fn spawn(
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    engine: Option<EngineHandle>,
    feedback_tx: Sender<FeedbackEvent>,
    path: Option<PathBuf>,
    timeout: Duration,
    windows: Option<WindowLister>,
    a11y: Option<A11yHandle>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("lupa-capture".to_owned())
        .spawn(move || {
            capture_loop(
                shared,
                orchestrator,
                engine,
                feedback_tx,
                path,
                timeout,
                windows,
                a11y,
            )
        })
        .expect("spawn capture")
}

#[allow(clippy::too_many_arguments)]
fn capture_loop(
    shared: Arc<Shared>,
    orchestrator: Arc<Orchestrator>,
    engine: Option<EngineHandle>,
    feedback_tx: Sender<FeedbackEvent>,
    path: Option<PathBuf>,
    timeout: Duration,
    windows: Option<WindowLister>,
    a11y: Option<A11yHandle>,
) {
    let shutdown: Shutdown = shared.shutdown.clone();
    let mut metas: HashMap<u32, CaptureMeta> = HashMap::new();
    let mut assemblies: HashMap<u32, FrameAssembly> = HashMap::new();
    let mut orphan_tiles: HashMap<u32, Vec<(MediaDesc, Vec<u8>)>> = HashMap::new();
    let mut requested: HashSet<u64> = HashSet::new();
    let mut fallback_zero = false;
    let mut last_request_error: Option<String> = None;
    let mut retry_at = Instant::now();
    let mut conn: Option<CaptureConn> = None;
    let mut fresh = false;
    let mut hypr_fd: Option<OwnedFd> = None;
    let mut hypr_buf: Vec<u8> = Vec::new();
    let mut last_connect_error: Option<String> = None;
    let mut omni_frame_last: Option<(Instant, u64)> = None;
    let mut pending_frames: BTreeSet<u32> = BTreeSet::new();
    loop {
        if shutdown.is_set() {
            break;
        }
        if conn.is_none() && Instant::now() >= retry_at {
            match connect_capture(path.as_deref(), timeout) {
                Ok(connected) => {
                    conn = Some(connected);
                    metas.clear();
                    assemblies.clear();
                    orphan_tiles.clear();
                    pending_frames.clear();
                    requested.clear();
                    fallback_zero = false;
                    last_request_error = None;
                    fresh = true;
                    if last_connect_error.is_some() {
                        shared.log_app("plugin capture reconnected");
                        last_connect_error = None;
                    }
                    if hypr_fd.is_none()
                        && let Some(hypr_path) = hypr_event_socket()
                        && let Ok(fd) = connect_unix(&hypr_path, Duration::from_millis(100))
                    {
                        hypr_fd = Some(fd);
                        hypr_buf.clear();
                    }
                }
                Err(error) => {
                    if last_connect_error.as_deref() != Some(error.as_str()) {
                        shared.log_app(&format!("plugin capture connect failed: {error}"));
                        last_connect_error = Some(error);
                    }
                    retry_at = Instant::now() + Duration::from_millis(500);
                }
            }
        }
        if fresh && let Some(active) = conn.as_mut() {
            let mut client = active.client.lock().unwrap();
            refresh_windows(
                &mut client,
                windows.as_ref(),
                a11y.as_ref(),
                &shared,
                &mut requested,
                &mut fallback_zero,
                &mut last_request_error,
            );
            fresh = false;
        }
        let timeout_wait = if conn.is_some() {
            Duration::from_millis(1000)
        } else {
            let remaining = retry_at.saturating_duration_since(Instant::now());
            remaining
                .max(Duration::from_millis(5))
                .min(Duration::from_millis(500))
        };
        let mut disconnect = false;
        if let Some(active) = conn.as_mut() {
            let (fb_ready, media_ready, sock_revents, shut_ready, wake_ready, hypr_revents) = {
                let fb_fd = active.feedback_poll.as_fd();
                let media_fd = active.media_poll.as_fd();
                let sock_fd = active.socket_fd.as_fd();
                let shut_fd = shutdown.fd();
                let wake_fd = shared.capture_wake_fd();
                let hypr_borrow = hypr_fd.as_ref().map(|fd| fd.as_fd());
                let mut fds = Vec::with_capacity(6);
                fds.push(PollFd::new(
                    &fb_fd,
                    PollFlags::IN | PollFlags::ERR | PollFlags::HUP,
                ));
                fds.push(PollFd::new(
                    &media_fd,
                    PollFlags::IN | PollFlags::ERR | PollFlags::HUP,
                ));
                fds.push(PollFd::new(
                    &sock_fd,
                    PollFlags::IN | PollFlags::ERR | PollFlags::HUP,
                ));
                fds.push(PollFd::new(&shut_fd, PollFlags::IN));
                fds.push(PollFd::new(&wake_fd, PollFlags::IN));
                if let Some(hypr) = &hypr_borrow {
                    fds.push(PollFd::new(
                        hypr,
                        PollFlags::IN | PollFlags::ERR | PollFlags::HUP,
                    ));
                }
                match poll_timeout(&mut fds, timeout_wait) {
                    Ok(0) => (
                        false,
                        false,
                        PollFlags::empty(),
                        false,
                        false,
                        PollFlags::empty(),
                    ),
                    Ok(_) => (
                        fds[0]
                            .revents()
                            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP),
                        fds[1]
                            .revents()
                            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP),
                        fds[2].revents(),
                        fds[3]
                            .revents()
                            .intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP),
                        fds[4].revents().intersects(PollFlags::IN),
                        fds.get(5).map(|fd| fd.revents()).unwrap_or(PollFlags::empty()),
                    ),
                    Err(_) => (false, false, PollFlags::ERR, false, false, PollFlags::empty()),
                }
            };
            if shut_ready || shutdown.is_set() {
                break;
            }
            let mut refresh = false;
            if wake_ready {
                shared.take_capture_wake();
                refresh = true;
            }
            if fb_ready || media_ready {
                if shutdown.is_set() {
                    break;
                }
                drain_eventfd(active.feedback_poll.as_fd());
                let records: Vec<Feedback> = {
                    let mut client = active.client.lock().unwrap();
                    client.feedback().collect()
                };
                for record in records {
                    if let Some(meta) = record.capture_meta() {
                        shared.add_window(meta.window);
                        if meta.cap_w == 0
                            || meta.cap_h == 0
                            || meta.cap_w > 16_384
                            || meta.cap_h > 16_384
                        {
                            continue;
                        }
                        let Some(bytes) = (meta.cap_w as usize)
                            .checked_mul(meta.cap_h as usize)
                            .and_then(|value| value.checked_mul(4))
                        else {
                            continue;
                        };
                        if bytes > 128 * 1024 * 1024 {
                            continue;
                        }
                        let scale = if meta.scale.is_finite() && meta.scale > 0.0 {
                            meta.scale
                        } else {
                            1.0
                        };
                        metas.insert(meta.stream_id, meta);
                        pending_frames.remove(&meta.stream_id);
                        assemblies.insert(
                            meta.stream_id,
                            FrameAssembly {
                                window: meta.window,
                                width: meta.cap_w,
                                height: meta.cap_h,
                                cols: meta.cols.max(1),
                                rows: meta.rows.max(1),
                                scale,
                                data: vec![0; bytes],
                                frames: u32::MAX,
                                tiles: 0,
                                dirty: false,
                                changed: Vec::new(),
                            },
                        );
                        if let Some(tiles) = orphan_tiles.remove(&meta.stream_id)
                            && let Some(assembly) = assemblies.get_mut(&meta.stream_id)
                        {
                            for (desc, data) in tiles {
                                apply_tile(assembly, &desc, Some(&data), &mut pending_frames);
                            }
                        }
                    } else {
                        if record.kind == fb::PHYS_FOCUS {
                            shared.note_focus(record.window);
                            refresh = true;
                        }
                        if feedback_tx.send(FeedbackEvent::Feedback(record)).is_err() {
                            disconnect = true;
                            break;
                        }
                    }
                }
            }
            if media_ready {
                drain_eventfd(active.media_poll.as_fd());
                while let Some(desc) = active.media.pop() {
                    let thumbnail = desc.flags & media::flags::THUMBNAIL != 0;
                    let screen_tile = desc.kind == media::kind::SCREEN_TILE;
                    if !thumbnail && screen_tile {
                        if let Some(assembly) = assemblies.get_mut(&desc.stream_id) {
                            let data = active.pool.data(desc.slot, desc.byte_len);
                            apply_tile(assembly, &desc, data, &mut pending_frames);
                        } else if let Some(data) = active.pool.data(desc.slot, desc.byte_len) {
                            orphan_tiles
                                .entry(desc.stream_id)
                                .or_default()
                                .push((desc, data.to_vec()));
                        } else {
                            orphan_tiles
                                .entry(desc.stream_id)
                                .or_default()
                                .push((desc, Vec::new()));
                        }
                    }
                    let _ = active.pool.release(desc.slot, desc.seq);
                }
            }
            let pending_ids: Vec<u32> = pending_frames.iter().copied().collect();
            for stream_id in pending_ids {
                let Some(assembly) = assemblies.get_mut(&stream_id) else {
                    pending_frames.remove(&stream_id);
                    continue;
                };
                if !assembly.dirty {
                    pending_frames.remove(&stream_id);
                    continue;
                }
                let window = assembly.window;
                let width = assembly.width;
                let height = assembly.height;
                let scale = assembly.scale;
                let changed_tiles = assembly.changed.clone();
                let data = std::mem::take(&mut assembly.data);
                let frame = Rgba::new(width, height, data);
                if engine.is_some() && width > 0 && height > 0 && scale > 0.0 {
                    shared.set_latest_frame(window, frame.clone(), scale);
                }
                if let Some(engine) = engine.as_ref()
                    && engine.omni_loaded()
                    && window != 0
                    && window == shared.target_window()
                    && frame.data.len() >= (width as usize * height as usize * 4)
                {
                    let hash = frame_hash(&frame);
                    let now = Instant::now();
                    let due = omni_frame_last.is_none_or(|(last, _)| {
                        now.duration_since(last) >= OMNI_FRAME_INTERVAL
                    });
                    let changed = omni_frame_last.is_none_or(|(_, last_hash)| last_hash != hash);
                    if due && changed {
                        let thumb = downscale_rgba(&frame, OMNI_FRAME_MAX_SIDE);
                        match engine.send_omni_frame(lupa_core::clock::now_ns(), &thumb) {
                            Ok(()) => omni_frame_last = Some((now, hash)),
                            Err(error) => {
                                shared.log_app(&format!("omni frame: {error}"));
                            }
                        }
                    }
                }
                let perception = shared.perception(window);
                if perception == PerceptionView::Pending {
                    assembly.data = frame.data;
                    continue;
                }
                assembly.dirty = false;
                pending_frames.remove(&stream_id);
                if let Some(engine) = engine.as_ref() {
                    match perception {
                        PerceptionView::Pending => {}
                        PerceptionView::Ocr => {
                            match engine.ocr_frame(window, &frame) {
                                Ok(detections) => {
                                    let refs: Vec<Detection<'_>> = detections
                                        .iter()
                                        .map(|detection| Detection {
                                            rect: scale_rect(detection.rect, scale),
                                            kind: detection.kind,
                                            score: detection.score,
                                            text: detection.text.as_deref(),
                                            icon_label: None,
                                        })
                                        .collect();
                                    let inv = 1.0 / scale.max(0.01);
                                    let full_width = (width as f32 * inv).round().max(1.0) as i32;
                                    let full_height = (height as f32 * inv).round().max(1.0) as i32;
                                    let changed = Rect::new(0, 0, full_width, full_height);
                                    shared.ingest(&orchestrator, window, &[changed], &refs);
                                }
                                Err(error) => {
                                    shared.log_app(&format!("ocr failed: {error}"));
                                }
                            }
                        }
                        PerceptionView::A11y { canvas: None } => {}
                        PerceptionView::A11y { canvas: Some(region) } => {
                            let cx = (region.x as f32 * scale).round() as i32;
                            let cy = (region.y as f32 * scale).round() as i32;
                            let cw = (region.w as f32 * scale).round() as i32;
                            let ch = (region.h as f32 * scale).round() as i32;
                            let crop_rect = Rect::new(cx, cy, cw, ch);
                            let touched = changed_tiles
                                .iter()
                                .any(|tile| tile.intersects(&crop_rect));
                            if touched
                                && let Some(crop) = crop_rgba(&frame, crop_rect)
                            {
                                match engine.ocr_frame(window, &crop) {
                                    Ok(detections) => {
                                        let refs: Vec<Detection<'_>> = detections
                                            .iter()
                                            .map(|detection| {
                                                let rect = scale_rect(detection.rect, scale);
                                                Detection {
                                                    rect: Rect::new(
                                                        rect.x + region.x,
                                                        rect.y + region.y,
                                                        rect.w,
                                                        rect.h,
                                                    ),
                                                    kind: detection.kind,
                                                    score: detection.score,
                                                    text: detection.text.as_deref(),
                                                    icon_label: None,
                                                }
                                            })
                                            .collect();
                                        shared.ingest(&orchestrator, window, &[region], &refs);
                                    }
                                    Err(error) => {
                                        shared.log_app(&format!("ocr failed: {error}"));
                                    }
                                }
                            }
                        }
                    }
                }
                assembly.data = frame.data;
            }
            if engine.is_none() {
                pending_frames.clear();
            }
            if hypr_revents.intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP)
                && let Some(fd) = hypr_fd.as_ref()
            {
                let (hypr_refresh, closed) = drain_hypr_events(fd, &mut hypr_buf);
                if hypr_refresh {
                    refresh = true;
                }
                if closed {
                    hypr_fd = None;
                    hypr_buf.clear();
                }
            }
            if refresh {
                let mut client = active.client.lock().unwrap();
                refresh_windows(
                    &mut client,
                    windows.as_ref(),
                    a11y.as_ref(),
                    &shared,
                    &mut requested,
                    &mut fallback_zero,
                    &mut last_request_error,
                );
            }
            if sock_revents.intersects(PollFlags::ERR | PollFlags::HUP) {
                disconnect = true;
            } else if sock_revents.intersects(PollFlags::IN) {
                let mut scratch = [0u8; 64];
                match rustix::io::read(&active.socket_fd, &mut scratch) {
                    Ok(0) => disconnect = true,
                    Ok(_) => {}
                    Err(Errno::AGAIN) => {}
                    Err(_) => disconnect = true,
                }
            }
        } else {
            let shut_fd = shutdown.fd();
            let mut fds = [PollFd::new(&shut_fd, PollFlags::IN)];
            let _ = poll_timeout(&mut fds, timeout_wait);
            if shutdown.is_set() {
                break;
            }
        }
        if disconnect {
            conn = None;
            metas.clear();
            assemblies.clear();
            orphan_tiles.clear();
            pending_frames.clear();
            requested.clear();
            fallback_zero = false;
            retry_at = Instant::now() + Duration::from_millis(500);
        }
    }
}
