use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use lupa_agent::{Observation, think};
use lupa_engine::{EngineClient, EngineEvent, Events};
use lupa_eyes::Rgba;
use lupa_mind::{
    Backend, CancelToken, ElementMark, Error as MindError, Request, Scene, Token, Usage,
    build_request,
};
use lupa_omni::{AskOptions, Config, LlamaOmni};

use crate::benches::idle::engine_binary;
use crate::gpu::GpuLock;
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const ACTION_REQUEST: &str = "Click Save";
const SCENE_TEXT: &str = "Save changes before closing?\nProject Phoenix - Notes";
const SLOW_SAMPLES: usize = 20;
const SLOW_WARMUP: usize = 2;
const GROUND_SAMPLES: usize = 10;
const GROUND_TIMEOUT: Duration = Duration::from_secs(5);
const GROUND_QUERY: &str = "Save";
const SCREEN_W: u32 = 900;
const SCREEN_H: u32 = 650;
const BUTTON: (i32, i32, i32, i32) = (680, 540, 160, 56);

const FONT_PATHS: [&str; 3] = [
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
];

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct SocketCleanup(PathBuf);

impl Drop for SocketCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn model_label(config: &Config) -> String {
    config
        .model_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("gemma")
        .to_owned()
}

fn engine_question(request: &Request, context: Option<&str>) -> String {
    let mut out = String::new();
    if !request.system.is_empty() {
        out.push_str(&request.system);
        out.push_str("\n\n");
    }
    for message in &request.messages {
        out.push_str(&message.content);
        out.push_str("\n\n");
    }
    if let Some(context) = context
        && !context.trim().is_empty()
    {
        out.push_str(context);
        out.push_str("\n\n");
    }
    out.push_str("Reply with only the required output.");
    out
}

fn request_grammar(request: &Request) -> Option<String> {
    if request.system.starts_with(lupa_agent::PLAN_SYSTEM_PROMPT) {
        return None;
    }
    let grammar = request
        .grammar
        .clone()
        .unwrap_or_else(lupa_mind::action_grammar);
    Some(grammar.as_str().to_owned())
}

struct GemmaBackend<'a> {
    omni: &'a LlamaOmni,
}

impl Backend for GemmaBackend<'_> {
    fn complete(
        &self,
        request: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, MindError> {
        if request.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        let grammar = request_grammar(request);
        let question = engine_question(request, None);
        let answer = self
            .omni
            .ask_with(
                &question,
                AskOptions {
                    grammar,
                    max_new: 0,
                    lora_scale: 0.0,
                    grounding: false,
                },
            )
            .map_err(MindError::Backend)?;
        if request.cancel.is_cancelled() {
            return Err(MindError::Cancelled);
        }
        let trimmed = answer.trim().to_owned();
        sink(Token(trimmed.clone()));
        Ok(Usage {
            input_tokens: request
                .messages
                .iter()
                .map(|message| message.content.split_whitespace().count() as u64)
                .sum(),
            output_tokens: trimmed.split_whitespace().count() as u64,
            cached_tokens: 0,
        })
    }
}

#[derive(Clone, Debug, Default)]
struct SlowResults {
    model: String,
    n_gpu_layers: i32,
    first_token: Vec<f64>,
    full_action: Vec<f64>,
    actions: Vec<String>,
    error: Option<String>,
}

impl SlowResults {
    fn detail_first(&self) -> DetailTable {
        let stats = stats_of(&self.first_token);
        let row = if self.first_token.is_empty() {
            vec![
                "0".into(),
                self.model.clone(),
                self.n_gpu_layers.to_string(),
                "1".into(),
                "-".into(),
                "-".into(),
                "-".into(),
            ]
        } else {
            vec![
                self.first_token.len().to_string(),
                self.model.clone(),
                self.n_gpu_layers.to_string(),
                "1".into(),
                format!("{:.3}", stats.p50),
                format!("{:.3}", stats.p99),
                format!("{:.3}", stats.max),
            ]
        };
        DetailTable {
            title: "Gemma slow-path prompt -> first token (Q4_0, GPU)".into(),
            headers: vec![
                "samples".into(),
                "model".into(),
                "gpu layers".into(),
                "max_new".into(),
                "p50 ms".into(),
                "p99 ms".into(),
                "max ms".into(),
            ],
            rows: vec![row],
            note: format!(
                "{SLOW_SAMPLES} samples after {SLOW_WARMUP} warmups; one-token ask through LlamaOmni with lupa_mind::build_request question and action grammar; {}",
                self.error.clone().unwrap_or_else(|| "ok".into())
            ),
        }
    }

    fn detail_action(&self) -> DetailTable {
        let stats = stats_of(&self.full_action);
        let last = self.actions.last().cloned().unwrap_or_else(|| "-".into());
        DetailTable {
            title: "Gemma slow-path full action (Q4_0, GPU)".into(),
            headers: vec![
                "samples".into(),
                "model".into(),
                "parsed".into(),
                "last action".into(),
                "p50 ms".into(),
                "p99 ms".into(),
                "max ms".into(),
            ],
            rows: vec![vec![
                self.full_action.len().to_string(),
                self.model.clone(),
                self.actions.len().to_string(),
                last,
                if self.full_action.is_empty() { "-".into() } else { format!("{:.3}", stats.p50) },
                if self.full_action.is_empty() { "-".into() } else { format!("{:.3}", stats.p99) },
                if self.full_action.is_empty() { "-".into() } else { format!("{:.3}", stats.max) },
            ]],
            note: format!(
                "{SLOW_SAMPLES} samples after {SLOW_WARMUP} warmups; lupa_agent::think with EngineBackend question format + action grammar; {}",
                self.error.clone().unwrap_or_else(|| "ok".into())
            ),
        }
    }
}

fn measure_slow() -> SlowResults {
    let config = Config::default();
    let mut results = SlowResults {
        model: model_label(&config),
        n_gpu_layers: config.n_gpu_layers,
        ..Default::default()
    };
    if let Err(error) = GpuLock::hold() {
        eprintln!("lupa-bench: {error}");
        results.error = Some(error);
        return results;
    }
    let omni = match LlamaOmni::new(config) {
        Ok(omni) => omni,
        Err(error) => {
            let error = format!("load gemma: {error}");
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
    };
    let scene = Scene {
        screen_text: SCENE_TEXT.to_owned(),
        elements: vec![
            ElementMark { id: 1, text: "Save".into() },
            ElementMark { id: 2, text: "Cancel".into() },
        ],
    };
    let observation = Observation {
        window: 1,
        window_title: String::new(),
        window_app: String::new(),
        scene: scene.clone(),
        elements: Vec::new(),
        changed: Vec::new(),
        image: None,
        focused_composer: false,
        frame_revision: None,
    };
    let request = build_request(&scene, ACTION_REQUEST);
    let question = engine_question(&request, None);
    let grammar = request_grammar(&request);
    let backend = GemmaBackend { omni: &omni };
    for _ in 0..SLOW_WARMUP {
        if let Err(error) =
            omni.ask_with(
                &question,
                AskOptions {
                    grammar: grammar.clone(),
                    max_new: 1,
                    lora_scale: 0.0,
                    grounding: false,
                },
            )
        {
            let error = format!("first-token warmup: {error}");
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
        if let Err(error) = think(&backend, &observation, ACTION_REQUEST, CancelToken::new()) {
            let error = format!("action warmup: {error}");
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
    }
    for _ in 0..SLOW_SAMPLES {
        let started = Instant::now();
        match omni.ask_with(
            &question,
            AskOptions {
                grammar: grammar.clone(),
                max_new: 1,
                lora_scale: 0.0,
                grounding: false,
            },
        ) {
            Ok(_) => results
                .first_token
                .push(started.elapsed().as_secs_f64() * 1e3),
            Err(error) => {
                let error = format!("first token: {error}");
                eprintln!("lupa-bench: {error}");
                results.error = Some(error);
                break;
            }
        }
    }
    if results.error.is_none() {
        for _ in 0..SLOW_SAMPLES {
            let started = Instant::now();
            match think(&backend, &observation, ACTION_REQUEST, CancelToken::new()) {
                Ok((action, _usage)) => {
                    results
                        .full_action
                        .push(started.elapsed().as_secs_f64() * 1e3);
                    results.actions.push(format!("{action:?}"));
                }
                Err(error) => {
                    let error = format!("full action: {error}");
                    eprintln!("lupa-bench: {error}");
                    results.error = Some(error);
                    break;
                }
            }
        }
    }
    results
}

fn font_path() -> Option<&'static str> {
    FONT_PATHS
        .into_iter()
        .find(|path| Path::new(path).is_file())
}

fn load_font() -> Result<FontVec, String> {
    let path = font_path().ok_or_else(|| "missing UI font (DejaVuSans, LiberationSans, NotoSans)".to_owned())?;
    let data = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    FontVec::try_from_vec(data).map_err(|error| format!("{path}: {error}"))
}

fn draw_text(
    img: &mut Rgba,
    x: f32,
    baseline: f32,
    text: &str,
    font: &FontVec,
    px: f32,
    color: [u8; 4],
) {
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let mut cursor = x;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let glyph = id.with_scale_and_position(scale, point(cursor, baseline));
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                let px_x = bounds.min.x as i32 + gx as i32;
                let px_y = bounds.min.y as i32 + gy as i32;
                if px_x < 0
                    || px_y < 0
                    || px_x >= img.width as i32
                    || px_y >= img.height as i32
                {
                    return;
                }
                let idx = (px_y as usize * img.width as usize + px_x as usize) * 4;
                let alpha = (cov * color[3] as f32).round().clamp(0.0, 255.0) as u8;
                for channel in 0..3 {
                    let background = img.data[idx + channel] as f32;
                    let foreground = color[channel] as f32;
                    img.data[idx + channel] =
                        (background + (foreground - background) * (alpha as f32 / 255.0))
                            .round() as u8;
                }
                img.data[idx + 3] = 255;
            });
        }
        cursor += scaled.h_advance(id);
    }
}

fn fill_rect(img: &mut Rgba, x: i32, y: i32, width: i32, height: i32, color: [u8; 4]) {
    let left = x.max(0) as usize;
    let top = y.max(0) as usize;
    let right = ((x + width).max(0) as usize).min(img.width as usize);
    let bottom = ((y + height).max(0) as usize).min(img.height as usize);
    for row in top..bottom {
        for column in left..right {
            let idx = (row * img.width as usize + column) * 4;
            img.data[idx..idx + 4].copy_from_slice(&color);
        }
    }
}

fn render_frame(font: &FontVec) -> Rgba {
    let mut img = Rgba::filled(SCREEN_W, SCREEN_H, [242, 244, 248, 255]);
    fill_rect(&mut img, 0, 0, SCREEN_W as i32, 56, [225, 230, 240, 255]);
    draw_text(&mut img, 20.0, 36.0, "Notes - Project Phoenix", font, 20.0, [20, 20, 20, 255]);
    fill_rect(&mut img, 0, 56, 210, SCREEN_H as i32 - 56, [232, 235, 242, 255]);
    for (index, label) in ["All notes", "Shared", "Archive", "Trash"].iter().enumerate() {
        draw_text(&mut img, 24.0, 110.0 + index as f32 * 44.0, label, font, 15.0, [55, 60, 70, 255]);
    }
    draw_text(&mut img, 250.0, 120.0, "Draft saved to cloud.", font, 18.0, [60, 60, 60, 255]);
    draw_text(&mut img, 250.0, 160.0, "Review figures before noon.", font, 18.0, [60, 60, 60, 255]);
    fill_rect(&mut img, BUTTON.0, BUTTON.1, BUTTON.2, BUTTON.3, [30, 100, 220, 255]);
    draw_text(&mut img, BUTTON.0 as f32 + 49.0, BUTTON.1 as f32 + 36.0, "Save", font, 22.0, [255, 255, 255, 255]);
    fill_rect(&mut img, BUTTON.0 - 180, BUTTON.1, BUTTON.2, BUTTON.3, [200, 205, 215, 255]);
    draw_text(&mut img, BUTTON.0 as f32 - 126.0, BUTTON.1 as f32 + 36.0, "Cancel", font, 22.0, [30, 30, 30, 255]);
    img
}

#[derive(Clone, Debug)]
struct GroundRow {
    reply: String,
    point: Option<(i32, i32)>,
    hit: bool,
    ms: f64,
}

#[derive(Clone, Debug, Default)]
struct GroundResults {
    model: String,
    placement: String,
    samples: Vec<f64>,
    rows: Vec<GroundRow>,
    error: Option<String>,
}

impl GroundResults {
    fn detail(&self) -> DetailTable {
        let rows = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                vec![
                    (index + 1).to_string(),
                    row.reply.trim().to_owned(),
                    row.point
                        .map(|(x, y)| format!("{x},{y}"))
                        .unwrap_or_else(|| "-".into()),
                    row.hit.to_string(),
                    format!("{:.3}", row.ms),
                ]
            })
            .collect();
        DetailTable {
            title: "Gemma grounding: screenshot -> point".into(),
            headers: vec![
                "#".into(),
                "reply".into(),
                "point".into(),
                "hit".into(),
                "ms".into(),
            ],
            rows,
            note: format!(
                "{GROUND_SAMPLES} samples after 1 warmup; model {}; {SCREEN_W}x{SCREEN_H} rendered UI with Save button at {}x{}+{}+{}; query {GROUND_QUERY:?}; placement {}; {}",
                self.model,
                BUTTON.0,
                BUTTON.1,
                BUTTON.2,
                BUTTON.3,
                self.placement,
                self.error.clone().unwrap_or_else(|| "ok".into())
            ),
        }
    }
}

fn ground_once(
    client: &EngineClient,
    events: &Events,
    frame: &Rgba,
    id: u64,
    prompt: &str,
) -> Result<(f64, String), String> {
    let started = Instant::now();
    client
        .send_omni_frame(lupa_core::clock::now_ns(), frame)
        .map_err(|error| error.to_string())?;
    client
        .omni_ask_with(id, prompt, Some(lupa_mind::grounding::GRAMMAR), 1.0, true)
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + GROUND_TIMEOUT;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err("grounding timeout".into());
        };
        match events.recv_timeout(remaining) {
            Some(EngineEvent::OmniAnswer { id: got, text, .. }) if got == id => {
                return Ok((started.elapsed().as_secs_f64() * 1e3, text));
            }
            Some(_) => {}
            None => return Err("grounding timeout".into()),
        }
    }
}

fn measure_grounding() -> GroundResults {
    let config = Config::default();
    let mut results = GroundResults {
        model: model_label(&config),
        ..Default::default()
    };
    let font = match load_font() {
        Ok(font) => font,
        Err(error) => {
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
    };
    let binary = match engine_binary() {
        Ok(binary) => binary,
        Err(error) => {
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
    };
    let frame = render_frame(&font);
    if let Err(error) = GpuLock::hold() {
        eprintln!("lupa-bench: {error}");
        results.error = Some(error);
        return results;
    }
    let socket = std::env::temp_dir().join(format!(
        "lupa-bench-grounding-{}.sock",
        std::process::id()
    ));
    let _ = fs::remove_file(&socket);
    let _cleanup = SocketCleanup(socket.clone());
    let mut command = crate::benches::idle::engine_command(&binary, &socket);
    if std::env::var_os("LUPA_OMNI_GPU_LAYERS").is_none() {
        command.env("LUPA_OMNI_GPU_LAYERS", "999");
    }
    let child = match command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => ChildGuard(child),
        Err(error) => {
            let error = format!("spawn engine: {error}");
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
    };
    let client = {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if socket.exists()
                && let Ok(client) = EngineClient::connect_to(&socket)
            {
                break client;
            }
            if Instant::now() >= deadline {
                let error = format!("engine socket not ready: {}", socket.display());
                eprintln!("lupa-bench: {error}");
                results.error = Some(error);
                return results;
            }
            thread::sleep(Duration::from_millis(20));
        }
    };
    let events = client.events();
    let residency = match client.warm_with(false, false, true) {
        Ok(residency) => residency,
        Err(error) => {
            let error = format!("warm omni: {error}");
            eprintln!("lupa-bench: {error}");
            results.error = Some(error);
            return results;
        }
    };
    results.placement = format!("{:?}", residency.placements.omni);
    let prompt = lupa_mind::grounding::prompt(GROUND_QUERY);
    if let Err(error) = ground_once(&client, &events, &frame, 1, &prompt) {
        let error = format!("grounding warmup: {error}");
        eprintln!("lupa-bench: {error}");
        results.error = Some(error);
        return results;
    }
    for sample in 0..GROUND_SAMPLES {
        let id = sample as u64 + 2;
        match ground_once(&client, &events, &frame, id, &prompt) {
            Ok((ms, reply)) => {
                let (point, hit) = match lupa_mind::grounding::parse(&reply) {
                    Some(point) => match lupa_mind::grounding::point_to_window(
                        point,
                        frame.width,
                        frame.height,
                        1.0,
                    ) {
                        Some((x, y)) => {
                            let px = x.round() as i32;
                            let py = y.round() as i32;
                            let hit = px >= BUTTON.0
                                && px <= BUTTON.0 + BUTTON.2
                                && py >= BUTTON.1
                                && py <= BUTTON.1 + BUTTON.3;
                            (Some((px, py)), hit)
                        }
                        None => (None, false),
                    },
                    None => (None, false),
                };
                results.samples.push(ms);
                results.rows.push(GroundRow {
                    reply,
                    point,
                    hit,
                    ms,
                });
            }
            Err(error) => {
                let error = format!("grounding sample {}: {error}", sample + 1);
                eprintln!("lupa-bench: {error}");
                results.error = Some(error);
                break;
            }
        }
    }
    let _ = client.unload();
    drop(client);
    drop(child);
    results
}

static SLOW_RESULTS: OnceLock<SlowResults> = OnceLock::new();
static GROUND_RESULTS: OnceLock<GroundResults> = OnceLock::new();

fn slow_results() -> &'static SlowResults {
    SLOW_RESULTS.get_or_init(measure_slow)
}

fn ground_results() -> &'static GroundResults {
    GROUND_RESULTS.get_or_init(measure_grounding)
}

fn missing_model() -> Option<String> {
    let config = Config::default();
    for (label, path) in [
        ("model", &config.model_path),
        ("mmproj", &config.mmproj_path),
    ] {
        if !path.is_file() {
            return Some(format!("missing Gemma {label}: {}", path.display()));
        }
    }
    None
}

fn slow_skip_reason() -> Option<String> {
    missing_model()
}

fn ground_skip_reason() -> Option<String> {
    if let Some(reason) = missing_model() {
        return Some(reason);
    }
    if let Err(error) = engine_binary() {
        return Some(error);
    }
    if font_path().is_none() {
        return Some("missing UI font (DejaVuSans, LiberationSans, NotoSans)".into());
    }
    None
}

pub struct MindFirstMotion;

impl Bench for MindFirstMotion {
    fn id(&self) -> &'static str {
        "mind.first_motion"
    }

    fn skip_reason(&self) -> Option<String> {
        slow_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &slow_results().first_token {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(slow_results().detail_first())
    }
}

pub struct MindAction;

impl Bench for MindAction {
    fn id(&self) -> &'static str {
        "mind.action"
    }

    fn skip_reason(&self) -> Option<String> {
        slow_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &slow_results().full_action {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(slow_results().detail_action())
    }
}

pub struct MindGrounding;

impl Bench for MindGrounding {
    fn id(&self) -> &'static str {
        "mind.grounding"
    }

    fn skip_reason(&self) -> Option<String> {
        ground_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &ground_results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(ground_results().detail())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_matches_engine_backend_format() {
        let scene = Scene {
            screen_text: "Save changes before closing?".into(),
            elements: vec![ElementMark { id: 1, text: "Save".into() }],
        };
        let request = build_request(&scene, "Click Save");
        let question = engine_question(&request, None);
        assert!(question.starts_with(lupa_mind::system_prompt()));
        assert!(question.contains("#1 \"Save\""));
        assert!(question.ends_with("Reply with only the required output."));
        let grammar = request_grammar(&request).unwrap();
        assert_eq!(grammar, lupa_mind::action_grammar().as_str());
    }

    #[test]
    fn grounding_button_and_parse_roundtrip() {
        let font = load_font().expect("font");
        let frame = render_frame(&font);
        assert_eq!(frame.data.len(), (SCREEN_W * SCREEN_H * 4) as usize);
        let answer = r#"{"x": 844, "y": 874}"#;
        let point = lupa_mind::grounding::parse(answer).unwrap();
        let (x, y) =
            lupa_mind::grounding::point_to_window(point, frame.width, frame.height, 1.0).unwrap();
        assert!(x >= BUTTON.0 as f32 && x <= (BUTTON.0 + BUTTON.2) as f32);
        assert!(y >= BUTTON.1 as f32 && y <= (BUTTON.1 + BUTTON.3) as f32);
    }
}
