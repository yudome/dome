use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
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
    pub app: String,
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

struct StagedTile {
    desc: MediaDesc,
    data: Option<Vec<u8>>,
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
    staged: Vec<StagedTile>,
    needs_full: bool,
    perception: Option<PerceptionView>,
    batch_at: Option<Instant>,
    ready_at: Option<Instant>,
}

fn trace_path() -> Option<&'static PathBuf> {
    static TRACE: OnceLock<Option<PathBuf>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            env::var_os("LUPA_BENCH_CAPTURE_TRACE")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .as_ref()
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
        assembly.frames = desc.frames;
        assembly.tiles = 0;
        assembly.changed.clear();
        assembly.staged.clear();
        assembly.dirty = false;
    }
    assembly.staged.push(StagedTile {
        desc: *desc,
        data: data.map(<[u8]>::to_vec),
    });
    assembly.tiles = assembly.tiles.saturating_add(1);
    let expected = assembly.cols.saturating_mul(assembly.rows).max(1);
    let complete = desc.flags & media::flags::LAST != 0
        || (desc.flags & media::flags::FULL != 0 && assembly.tiles >= expected);
    if !complete {
        return;
    }
    if trace_path().is_some() {
        assembly.batch_at = Some(Instant::now());
    }
    let staged = std::mem::take(&mut assembly.staged);
    for staged in staged {
        if let Some(bytes) = staged.data.as_deref() {
            copy_tile(assembly, &staged.desc, bytes);
        }
        assembly.changed.push(Rect::new(
            staged.desc.tile_x() as i32,
            staged.desc.tile_y() as i32,
            staged.desc.width as i32,
            staged.desc.height as i32,
        ));
    }
    assembly.tiles = 0;
    assembly.dirty = true;
    if trace_path().is_some() {
        assembly.ready_at = Some(Instant::now());
    }
    pending_frames.insert(desc.stream_id);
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
        let app = item
            .get("class")
            .or_else(|| item.get("initialClass"))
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
            app,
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
    orchestrator: &Orchestrator,
    shared: &Shared,
    requested: &mut HashMap<u64, u32>,
    fallback_zero: &mut bool,
    last_error: &mut Option<String>,
) {
    let listed = listed_windows(lister);
    let listed_pid: BTreeMap<u64, u32> = listed
        .iter()
        .filter(|spec| spec.id != 0)
        .map(|spec| (spec.id, spec.pid))
        .collect();
    let live: BTreeSet<u64> = listed_pid.keys().copied().collect();
    let stale: Vec<u64> = shared
        .plan_windows()
        .into_iter()
        .filter(|window| {
            !live.contains(window)
                || listed_pid
                    .get(window)
                    .zip(shared.window_pid(*window))
                    .is_some_and(|(new, old)| *new != old)
        })
        .collect();
    for window in stale {
        shared.close_window(orchestrator, window);
        requested.remove(&window);
    }
    let replaced: Vec<u64> = requested
        .iter()
        .filter(|(window, pid)| listed_pid.get(window).is_none_or(|new| new != *pid))
        .map(|(window, _)| *window)
        .collect();
    for window in replaced {
        requested.remove(&window);
    }
    shared.note_window_specs(&listed);
    if let Some(a11y) = a11y {
        shared.register_windows_pending(&listed);
        a11y.sync_windows(listed.clone());
    }
    let desired = desired_windows(&listed, shared);
    let desired_set: BTreeSet<u64> = desired.iter().copied().collect();
    for &window in &desired {
        if requested.contains_key(&window) {
            continue;
        }
        match client.request_capture(window, true, true) {
            Ok(()) => {
                requested.insert(window, listed_pid.get(&window).copied().unwrap_or(0));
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
    requested.retain(|window, _| desired_set.contains(window));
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
fn publish_pending(
    assemblies: &mut HashMap<u32, FrameAssembly>,
    pending_frames: &mut BTreeSet<u32>,
    shared: &Arc<Shared>,
    orchestrator: &Arc<Orchestrator>,
    engine: Option<&EngineHandle>,
    omni_frame_last: &mut Option<(Instant, u64)>,
) {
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
        if let Some(engine) = engine
            && engine.omni_loaded()
            && window != 0
            && window == shared.target_window()
            && frame.data.len() >= (width as usize * height as usize * 4)
        {
            let hash = frame_hash(&frame);
            let now = Instant::now();
            let due = omni_frame_last
                .is_none_or(|(last, _)| now.duration_since(last) >= OMNI_FRAME_INTERVAL);
            let changed = omni_frame_last.is_none_or(|(_, last_hash)| last_hash != hash);
            if due && changed {
                let thumb = downscale_rgba(&frame, OMNI_FRAME_MAX_SIDE);
                match engine.send_omni_frame(lupa_core::clock::now_ns(), &thumb) {
                    Ok(()) => *omni_frame_last = Some((now, hash)),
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
        let invalidated = assembly.needs_full || assembly.perception != Some(perception);
        assembly.needs_full = false;
        assembly.perception = Some(perception);
        assembly.dirty = false;
        assembly.changed.clear();
        pending_frames.remove(&stream_id);
        let tracing = trace_path().is_some();
        let trace_batch = if tracing {
            assembly.batch_at.take()
        } else {
            None
        };
        let trace_ready = if tracing {
            assembly.ready_at.take()
        } else {
            None
        };
        let trace_start = tracing.then(|| trace_batch.unwrap_or_else(Instant::now));
        let copy_ms = match (trace_batch, trace_ready) {
            (Some(start), Some(ready)) => ready.saturating_duration_since(start).as_secs_f64() * 1e3,
            _ => 0.0,
        };
        let mut ipc_ms = 0.0;
        let mut ingest_ms = 0.0;
        let mut ingested = false;
        if let Some(engine) = engine {
            match perception {
                PerceptionView::Pending => {}
                PerceptionView::Ocr => {
                    let full = (width > 0 && height > 0)
                        .then(|| Rect::new(0, 0, width as i32, height as i32));
                    let dirty = if invalidated {
                        full.into_iter().collect::<Vec<_>>()
                    } else {
                        coalesce_tiles(&changed_tiles, width, height)
                    };
                    if !dirty.is_empty() {
                        let ipc_start = tracing.then(Instant::now);
                        let result = engine.ocr_frame(window, &frame, &dirty);
                        if let Some(start) = ipc_start {
                            ipc_ms = start.elapsed().as_secs_f64() * 1e3;
                        }
                        match result {
                            Ok(detections) => {
                                let refs: Vec<Detection<'_>> = detections
                                    .iter()
                                    .map(|detection| Detection {
                                        rect: scale_rect(detection.rect, scale),
                                        kind: detection.kind,
                                        score: detection.score,
                                        text: detection.text.as_deref(),
                                        icon_label: detection.icon_label.as_deref(),
                                    })
                                    .collect();
                                let changed: Vec<Rect> =
                                    dirty.iter().map(|&rect| scale_rect(rect, scale)).collect();
                                let ingest_start = tracing.then(Instant::now);
                                shared.ingest(orchestrator, window, &changed, &refs);
                                if let Some(start) = ingest_start {
                                    ingest_ms = start.elapsed().as_secs_f64() * 1e3;
                                }
                                ingested = true;
                            }
                            Err(error) => {
                                assembly.needs_full = true;
                                shared.log_app(&format!("ocr failed: {error}"));
                            }
                        }
                    }
                }
                PerceptionView::A11y { canvas: None } => {}
                PerceptionView::A11y { canvas: Some(region) } => {
                    let cx = (region.x as f32 * scale).round() as i32;
                    let cy = (region.y as f32 * scale).round() as i32;
                    let cw = (region.w as f32 * scale).round() as i32;
                    let ch = (region.h as f32 * scale).round() as i32;
                    let Some(crop_rect) =
                        clip_rect(Rect::new(cx, cy, cw, ch), width, height)
                    else {
                        assembly.data = frame.data;
                        continue;
                    };
                    let (dirty_crop, changed) = if invalidated {
                        (
                            vec![Rect::new(0, 0, crop_rect.w, crop_rect.h)],
                            vec![region],
                        )
                    } else {
                        let translated: Vec<Rect> = changed_tiles
                            .iter()
                            .filter_map(|tile| {
                                let tile = clip_rect(*tile, width, height)?;
                                let x0 = tile.x.max(crop_rect.x);
                                let y0 = tile.y.max(crop_rect.y);
                                let x1 = tile.right().min(crop_rect.right());
                                let y1 = tile.bottom().min(crop_rect.bottom());
                                (x1 > x0 && y1 > y0).then_some(Rect::new(
                                    x0 - crop_rect.x,
                                    y0 - crop_rect.y,
                                    x1 - x0,
                                    y1 - y0,
                                ))
                            })
                            .collect();
                        let dirty_crop = coalesce_tiles(
                            &translated,
                            crop_rect.w as u32,
                            crop_rect.h as u32,
                        );
                        let changed = dirty_crop
                            .iter()
                            .map(|&rect| {
                                let rect = scale_rect(rect, scale);
                                Rect::new(
                                    rect.x + region.x,
                                    rect.y + region.y,
                                    rect.w,
                                    rect.h,
                                )
                            })
                            .collect();
                        (dirty_crop, changed)
                    };
                    if !dirty_crop.is_empty()
                        && let Some(crop) = crop_rgba(&frame, crop_rect)
                    {
                        let ipc_start = tracing.then(Instant::now);
                        let result = engine.ocr_frame(window, &crop, &dirty_crop);
                        if let Some(start) = ipc_start {
                            ipc_ms = start.elapsed().as_secs_f64() * 1e3;
                        }
                        match result {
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
                                            icon_label: detection.icon_label.as_deref(),
                                        }
                                    })
                                    .collect();
                                let ingest_start = tracing.then(Instant::now);
                                shared.ingest(orchestrator, window, &changed, &refs);
                                if let Some(start) = ingest_start {
                                    ingest_ms = start.elapsed().as_secs_f64() * 1e3;
                                }
                                ingested = true;
                            }
                            Err(error) => {
                                assembly.needs_full = true;
                                shared.log_app(&format!("ocr failed: {error}"));
                            }
                        }
                    }
                }
            }
        }
        assembly.data = frame.data;
        if ingested
            && let Some(start) = trace_start
            && let Some(path) = trace_path()
        {
            let total_ms = start.elapsed().as_secs_f64() * 1e3;
            let line = format!(
                "{} {} {:.6} {:.6} {:.6} {:.6}",
                window,
                u8::from(invalidated),
                total_ms,
                copy_ms,
                ipc_ms,
                ingest_ms
            );
            let write_start = Instant::now();
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(file, "{line}");
            }
            let write_ms = write_start.elapsed().as_secs_f64() * 1e3;
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(file, "W {write_ms:.6}");
            }
        }
    }
}

fn clip_rect(rect: Rect, width: u32, height: u32) -> Option<Rect> {
    let x0 = rect.x.clamp(0, width as i32);
    let y0 = rect.y.clamp(0, height as i32);
    let x1 = rect.right().clamp(0, width as i32);
    let y1 = rect.bottom().clamp(0, height as i32);
    (x1 > x0 && y1 > y0).then_some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

fn coalesce_tiles(rects: &[Rect], width: u32, height: u32) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    for &rect in rects {
        let Some(rect) = clip_rect(rect, width, height) else {
            continue;
        };
        if !out.contains(&rect) {
            out.push(rect);
        }
    }
    loop {
        let mut merged = false;
        'pairs: for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                let a = out[i];
                let b = out[j];
                let combined = if a.x == b.x && a.w == b.w && (a.bottom() == b.y || b.bottom() == a.y)
                {
                    Some(Rect::new(a.x, a.y.min(b.y), a.w, a.h + b.h))
                } else if a.y == b.y && a.h == b.h && (a.right() == b.x || b.right() == a.x) {
                    Some(Rect::new(a.x.min(b.x), a.y, a.w + b.w, a.h))
                } else if a == b {
                    Some(a)
                } else {
                    None
                };
                if let Some(combined) = combined {
                    out[i] = combined;
                    out.swap_remove(j);
                    merged = true;
                    break 'pairs;
                }
            }
        }
        if !merged {
            break;
        }
    }
    out.sort_unstable_by_key(|rect| (rect.y, rect.x));
    out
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
    let mut requested: HashMap<u64, u32> = HashMap::new();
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
                &orchestrator,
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
                                staged: Vec::new(),
                                needs_full: true,
                                perception: None,
                                batch_at: None,
                                ready_at: None,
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
                    if !pending_frames.is_empty() {
                        publish_pending(
                            &mut assemblies,
                            &mut pending_frames,
                            &shared,
                            &orchestrator,
                            engine.as_ref(),
                            &mut omni_frame_last,
                        );
                    }
                }
            }
            publish_pending(
                &mut assemblies,
                &mut pending_frames,
                &shared,
                &orchestrator,
                engine.as_ref(),
                &mut omni_frame_last,
            );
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
                    &orchestrator,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(frames: u32, flags: u32, stream_id: u32, x: u32, y: u32) -> MediaDesc {
        let mut desc = MediaDesc {
            kind: media::kind::SCREEN_TILE,
            stream_id,
            pts_ns: 0,
            width: 2,
            height: 2,
            stride: 8,
            format: media::FORMAT_VIDEO_RGBA8,
            channels: 0,
            sample_rate: 0,
            slot: 0,
            byte_len: 16,
            frames,
            flags,
            seq: 1,
        };
        desc.set_tile(x, y);
        desc
    }

    fn assembly() -> FrameAssembly {
        FrameAssembly {
            window: 1,
            width: 4,
            height: 4,
            cols: 2,
            rows: 2,
            scale: 1.0,
            data: vec![0; 64],
            frames: u32::MAX,
            tiles: 0,
            dirty: false,
            changed: Vec::new(),
            staged: Vec::new(),
            needs_full: true,
            perception: None,
            batch_at: None,
            ready_at: None,
        }
    }

    fn pixel(frame: &Rgba, x: usize, y: usize) -> u8 {
        frame.data[(y * 4 + x) * 4]
    }

    #[test]
    fn partial_tile_batches_publish_only_after_last_tile() {
        let mut assembly = assembly();
        let mut pending = BTreeSet::new();
        let one = vec![1; 16];
        let two = vec![2; 16];
        let three = vec![3; 16];
        apply_tile(
            &mut assembly,
            &desc(5, 0, 3, 0, 0),
            Some(&one),
            &mut pending,
        );
        apply_tile(
            &mut assembly,
            &desc(5, 0, 3, 2, 0),
            Some(&two),
            &mut pending,
        );
        assert!(!pending.contains(&3));
        let before = Rgba::new(4, 4, assembly.data.clone());
        assert_eq!(pixel(&before, 0, 0), 0);
        assert_eq!(pixel(&before, 2, 0), 0);

        apply_tile(
            &mut assembly,
            &desc(5, media::flags::LAST, 3, 2, 2),
            Some(&three),
            &mut pending,
        );
        assert!(pending.contains(&3));
        assert!(assembly.dirty);
        let frame = Rgba::new(4, 4, assembly.data.clone());
        assert_eq!(pixel(&frame, 0, 0), 1);
        assert_eq!(pixel(&frame, 1, 1), 1);
        assert_eq!(pixel(&frame, 2, 0), 2);
        assert_eq!(pixel(&frame, 3, 1), 2);
        assert_eq!(pixel(&frame, 2, 2), 3);
        assert_eq!(pixel(&frame, 0, 0), 1);
    }

    #[test]
    fn full_tile_batches_without_last_wait_for_every_tile() {
        let mut assembly = assembly();
        let mut pending = BTreeSet::new();
        let data = vec![7; 16];
        for _ in 0..3 {
            apply_tile(
                &mut assembly,
                &desc(6, media::flags::FULL, 3, 0, 0),
                Some(&data),
                &mut pending,
            );
            assert!(!pending.contains(&3));
        }
        apply_tile(
            &mut assembly,
            &desc(6, media::flags::FULL, 3, 2, 2),
            Some(&data),
            &mut pending,
        );
        assert!(pending.contains(&3));
    }

    #[test]
    fn coalesce_tiles_merges_only_contiguous_grid_tiles() {
        let grid: Vec<Rect> = (0..2)
            .flat_map(|row| (0..2).map(move |col| Rect::new(col * 2, row * 2, 2, 2)))
            .collect();
        assert_eq!(coalesce_tiles(&grid, 4, 4), vec![Rect::new(0, 0, 4, 4)]);
        let tiles = vec![Rect::new(2, 2, 2, 2), Rect::new(-1, -1, 2, 2)];
        assert_eq!(
            coalesce_tiles(&tiles, 4, 4),
            vec![Rect::new(0, 0, 1, 1), Rect::new(2, 2, 2, 2)]
        );
    }

    #[test]
    fn incomplete_batch_is_discarded_when_next_frame_starts() {
        let mut assembly = assembly();
        let mut pending = BTreeSet::new();
        apply_tile(
            &mut assembly,
            &desc(5, 0, 3, 0, 0),
            Some(&[1; 16]),
            &mut pending,
        );
        apply_tile(
            &mut assembly,
            &desc(6, media::flags::LAST, 3, 2, 0),
            Some(&[2; 16]),
            &mut pending,
        );
        assert!(pending.contains(&3));
        let frame = Rgba::new(4, 4, assembly.data.clone());
        assert_eq!(pixel(&frame, 0, 0), 0);
        assert_eq!(pixel(&frame, 2, 0), 2);
    }
}
