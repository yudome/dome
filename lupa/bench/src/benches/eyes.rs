use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use lupa_eyes::{
    DfineDetector, EmbedModel, EmbedPaths, Embedder, Ep, Ocr, OcrPaths, Pipeline, Rect, Rgba,
};

use crate::gpu::GpuLock;
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const TILE: Rect = Rect::new(8, 8, 256, 256);
const WARMUP: usize = 4;
const WARMUP_MS: u64 = 1000;
const TILE_SAMPLES: usize = 300;
const RESCAN_SAMPLES: usize = 300;
const MODEL_SAMPLES: usize = 20;
const REC_BATCH: usize = 8;

const FONT_PATHS: [&str; 3] = [
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
];

const LABELS: [&str; 63] = [
    "File", "Edit", "View", "Save", "Open Folder", "Downloads", "Documents", "Pictures",
    "Settings", "Network", "Display", "Sound", "Power", "Battery 87%", "Volume", "Search",
    "New File", "Rename", "Delete", "Copy", "Cut", "Paste", "Properties", "Apply",
    "Cancel", "OK", "Are you sure?", "No results found", "Loading...", "Connected",
    "Wi-Fi: office-5G", "CPU: 23%  RAM: 4.1 GB", "Updated 2 minutes ago", "3 items selected",
    "Upload failed (Error 42)", "Downloading update 12%", "Last modified 2026-12-16",
    "user@host: ~/Documents", "System Information", "Disk Usage 64%", "Warnings",
    "Notifications", "Recent Files", "Home", "Trash", "Archive", "Export as PDF",
    "Share", "Print Preview", "Reset Zoom", "Full Screen", "Take Screenshot",
    "Record Video", "Lock Screen", "Log Out", "Restart", "Suspend", "Switch User",
    "Sign In", "Create Account", "Forgot Password?", "Email Address", "Username",
];

fn env_ep() -> Ep {
    Ep::from_env()
}

fn font_path() -> Option<&'static str> {
    FONT_PATHS.into_iter().find(|path| std::path::Path::new(path).is_file())
}

fn load_font() -> Option<FontVec> {
    let path = font_path()?;
    FontVec::try_from_vec(std::fs::read(path).ok()?).ok()
}

pub(crate) fn missing_models() -> Option<String> {
    if font_path().is_none() {
        return Some("missing UI font (DejaVuSans, LiberationSans, NotoSans)".into());
    }
    let name = Ocr::model_from_env();
    let paths = OcrPaths::for_model(&name);
    for (label, path) in [
        ("ocr det", &paths.det),
        ("ocr rec", &paths.rec),
        ("ocr dict", &paths.rec_dict),
    ] {
        if !path.is_file() {
            return Some(format!("missing model {label}: {}", path.display()));
        }
    }
    let detector = lupa_eyes::detector::default_model_path();
    if !detector.is_file() {
        return Some(format!("missing model detector: {}", detector.display()));
    }
    None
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

fn render_frame(font: &FontVec, variant: bool) -> Rgba {
    let mut img = Rgba::filled(WIDTH, HEIGHT, [26, 27, 31, 255]);
    for (index, label) in LABELS.iter().enumerate() {
        let text = if variant && index == 4 { "Open Files" } else { label };
        let column = index % 4;
        let row = index / 4;
        let x = 20 + column as i32 * 470;
        let y = 18 + row as i32 * 62;
        let px = 12.0 + (index % 5) as f32;
        let color = if row % 3 == 0 {
            [232u8, 232, 236, 255]
        } else {
            [170u8, 178, 190, 255]
        };
        draw_text(&mut img, x as f32, y as f32 + px, text, font, px, color);
    }
    img
}

fn prepare() -> Option<(Pipeline, Arc<Rgba>, Arc<Rgba>)> {
    let font = load_font()?;
    let base = Arc::new(render_frame(&font, false));
    let variant = Arc::new(render_frame(&font, true));
    let ocr = Ocr::for_model(&Ocr::model_from_env(), env_ep()).ok()?;
    let mut pipeline = Pipeline::try_new(ocr).ok()?;
    if pipeline.ocr_mut().warmup().is_err() {
        return None;
    }
    let warm_started = Instant::now();
    let mut iteration = 0usize;
    while iteration < WARMUP || warm_started.elapsed() < Duration::from_millis(WARMUP_MS) {
        let frame = if iteration.is_multiple_of(2) {
            Arc::clone(&base)
        } else {
            Arc::clone(&variant)
        };
        if pipeline.process_tiles(frame, &[TILE]).is_err() {
            return None;
        }
        iteration += 1;
    }
    Some((pipeline, base, variant))
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn model_detail(title: &str, samples: &[f64], ep: &str, model: &str) -> DetailTable {
    let stats = stats_of(samples);
    DetailTable {
        title: title.to_owned(),
        headers: vec![
            "samples".into(),
            "p50 ms".into(),
            "p99 ms".into(),
            "max ms".into(),
            "ep".into(),
            "model".into(),
        ],
        rows: vec![vec![
            samples.len().to_string(),
            format!("{:.3}", stats.p50),
            format!("{:.3}", stats.p99),
            format!("{:.3}", stats.max),
            ep.to_owned(),
            model.to_owned(),
        ]],
        note: format!("{samples_count} samples on runtime EP {ep}; model {model}", samples_count = samples.len()),
    }
}

#[derive(Default)]
struct ModelEyeResults {
    samples: Vec<f64>,
    ep: String,
    model: String,
}

static OCR_DET_RESULTS: OnceLock<ModelEyeResults> = OnceLock::new();
static OCR_REC_RESULTS: OnceLock<ModelEyeResults> = OnceLock::new();
static DETECTOR_RESULTS: OnceLock<ModelEyeResults> = OnceLock::new();
static ICON_EMBED_RESULTS: OnceLock<ModelEyeResults> = OnceLock::new();

pub struct EyesTile;

impl Bench for EyesTile {
    fn id(&self) -> &'static str {
        "eyes.tile_to_index"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_models()
    }

    fn run(&self, recorder: &mut Recorder) {
        if GpuLock::hold().is_err() {
            return;
        }
        let Some((mut pipeline, base, variant)) = prepare() else {
            return;
        };
        for iteration in 0..TILE_SAMPLES {
            let frame = if iteration.is_multiple_of(2) {
                Arc::clone(&base)
            } else {
                Arc::clone(&variant)
            };
            let started = Instant::now();
            if pipeline.process_tiles(frame, &[TILE]).is_err() {
                return;
            }
            recorder.record(started.elapsed().as_secs_f64() * 1e3);
        }
    }
}

pub struct EyesRescan;

impl Bench for EyesRescan {
    fn id(&self) -> &'static str {
        "eyes.full_rescan"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_models()
    }

    fn run(&self, recorder: &mut Recorder) {
        if GpuLock::hold().is_err() {
            return;
        }
        let Some((mut pipeline, base, variant)) = prepare() else {
            return;
        };
        for _ in 0..3 {
            if pipeline.rescan(Arc::clone(&base)).is_err() {
                return;
            }
        }
        for iteration in 0..RESCAN_SAMPLES {
            let frame = if iteration.is_multiple_of(2) {
                Arc::clone(&base)
            } else {
                Arc::clone(&variant)
            };
            let started = Instant::now();
            if pipeline.rescan(frame).is_err() {
                return;
            }
            recorder.record(started.elapsed().as_secs_f64() * 1e3);
        }
    }
}

fn missing_ocr() -> Option<String> {
    if font_path().is_none() {
        return Some("missing UI font (DejaVuSans, LiberationSans, NotoSans)".into());
    }
    let paths = OcrPaths::for_model(&Ocr::model_from_env());
    for (label, path) in [
        ("ocr det", &paths.det),
        ("ocr rec", &paths.rec),
        ("ocr dict", &paths.rec_dict),
    ] {
        if !path.is_file() {
            return Some(format!("missing model {label}: {}", path.display()));
        }
    }
    None
}

fn missing_detector() -> Option<String> {
    if font_path().is_none() {
        return Some("missing UI font (DejaVuSans, LiberationSans, NotoSans)".into());
    }
    let path = lupa_eyes::detector::default_model_path();
    if !path.is_file() {
        return Some(format!("missing model detector: {}", path.display()));
    }
    None
}

pub(crate) fn missing_embedder() -> Option<String> {
    if font_path().is_none() {
        return Some("missing UI font (DejaVuSans, LiberationSans, NotoSans)".into());
    }
    let paths = EmbedPaths::for_model(EmbedModel::from_env());
    for (label, path) in [
        ("embed vision", &paths.vision),
        ("embed text", &paths.text),
        ("embed tokenizer", &paths.tokenizer),
    ] {
        if !path.is_file() {
            return Some(format!("missing model {label}: {}", path.display()));
        }
    }
    None
}

pub(crate) fn missing_engine_models() -> Option<String> {
    missing_models().or_else(missing_embedder)
}

fn rec_crops() -> Vec<Rect> {
    (0..REC_BATCH)
        .map(|index| {
            let column = index % 4;
            let row = index / 4;
            Rect::new(20 + column as i32 * 470, 14 + row as i32 * 62, 120, 34)
        })
        .collect()
}

fn measure_ocr_det() -> ModelEyeResults {
    let mut result = ModelEyeResults::default();
    if GpuLock::hold().is_err() {
        return result;
    }
    let Some(font) = load_font() else {
        return result;
    };
    let frame = render_frame(&font, false);
    let name = Ocr::model_from_env();
    let Ok(mut ocr) = Ocr::for_model(&name, env_ep()) else {
        return result;
    };
    if ocr.warmup().is_err() {
        return result;
    }
    result.ep = ocr.ep().to_string();
    result.model = name;
    let region = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
    for _ in 0..2 {
        if ocr.detect(&frame, region).is_err() {
            return result;
        }
    }
    for _ in 0..MODEL_SAMPLES {
        let started = Instant::now();
        if ocr.detect(&frame, region).is_err() {
            break;
        }
        result
            .samples
            .push(started.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn measure_ocr_rec() -> ModelEyeResults {
    let mut result = ModelEyeResults::default();
    if GpuLock::hold().is_err() {
        return result;
    }
    let Some(font) = load_font() else {
        return result;
    };
    let frame = render_frame(&font, false);
    let name = Ocr::model_from_env();
    let Ok(mut ocr) = Ocr::for_model(&name, env_ep()) else {
        return result;
    };
    if ocr.warmup().is_err() {
        return result;
    }
    result.ep = ocr.ep().to_string();
    result.model = name;
    let crops = rec_crops();
    for _ in 0..2 {
        if ocr.recognize_boxes(&frame, &crops).is_err() {
            return result;
        }
    }
    for _ in 0..MODEL_SAMPLES {
        let started = Instant::now();
        if ocr.recognize_boxes(&frame, &crops).is_err() {
            break;
        }
        result
            .samples
            .push(started.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn measure_detector() -> ModelEyeResults {
    let mut result = ModelEyeResults::default();
    if GpuLock::hold().is_err() {
        return result;
    }
    let Some(font) = load_font() else {
        return result;
    };
    let frame = render_frame(&font, false);
    let Ok(Some(mut detector)) = DfineDetector::from_default(env_ep()) else {
        return result;
    };
    result.ep = detector.ep().to_string();
    result.model = "dfine_n_ui".into();
    for _ in 0..2 {
        if detector.detect_frame(&frame).is_err() {
            return result;
        }
    }
    for _ in 0..MODEL_SAMPLES {
        let started = Instant::now();
        if detector.detect_frame(&frame).is_err() {
            break;
        }
        result
            .samples
            .push(started.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn measure_icon_embed() -> ModelEyeResults {
    let mut result = ModelEyeResults::default();
    if GpuLock::hold().is_err() {
        return result;
    }
    let Some(font) = load_font() else {
        return result;
    };
    let frame = render_frame(&font, false);
    let paths = EmbedPaths::for_model(EmbedModel::from_env());
    let Ok(mut embedder) = Embedder::new(&paths, env_ep()) else {
        return result;
    };
    if embedder.warmup().is_err() {
        return result;
    }
    result.ep = embedder.ep().to_string();
    result.model = embedder.model().to_string();
    let crop = Rect::new(20, 18, 64, 64);
    for _ in 0..2 {
        if embedder.image_frame(&frame, &[crop]).is_err() {
            return result;
        }
    }
    for _ in 0..MODEL_SAMPLES {
        let started = Instant::now();
        if embedder.image_frame(&frame, &[crop]).is_err() {
            break;
        }
        result
            .samples
            .push(started.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn ocr_det_results() -> &'static ModelEyeResults {
    OCR_DET_RESULTS.get_or_init(measure_ocr_det)
}

fn ocr_rec_results() -> &'static ModelEyeResults {
    OCR_REC_RESULTS.get_or_init(measure_ocr_rec)
}

fn detector_results() -> &'static ModelEyeResults {
    DETECTOR_RESULTS.get_or_init(measure_detector)
}

fn icon_embed_results() -> &'static ModelEyeResults {
    ICON_EMBED_RESULTS.get_or_init(measure_icon_embed)
}

pub struct EyesOcrDet;

impl Bench for EyesOcrDet {
    fn id(&self) -> &'static str {
        "eyes.ocr_det"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_ocr()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &ocr_det_results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let result = ocr_det_results();
        Some(model_detail(
            "OCR detector step latency",
            &result.samples,
            &result.ep,
            &result.model,
        ))
    }
}

pub struct EyesOcrRec;

impl Bench for EyesOcrRec {
    fn id(&self) -> &'static str {
        "eyes.ocr_rec"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_ocr()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &ocr_rec_results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let result = ocr_rec_results();
        Some(model_detail(
            "OCR recognizer 8-crop batch latency",
            &result.samples,
            &result.ep,
            &result.model,
        ))
    }
}

const IDLE_SAMPLES: usize = 30;
const IDLE_SECS: u64 = 10;

#[derive(Default)]
struct IdleResults {
    tile: Vec<f64>,
    rescan: Vec<f64>,
}

static IDLE_RESULTS: OnceLock<IdleResults> = OnceLock::new();

fn measure_first_after_idle() -> IdleResults {
    let mut result = IdleResults::default();
    if GpuLock::hold().is_err() {
        return result;
    }
    let Some((mut pipeline, base, variant)) = prepare() else {
        return result;
    };
    for _ in 0..3 {
        if pipeline.rescan(Arc::clone(&base)).is_err() {
            return result;
        }
    }
    for iteration in 0..IDLE_SAMPLES {
        std::thread::sleep(Duration::from_secs(IDLE_SECS));
        let frame = if iteration.is_multiple_of(2) {
            Arc::clone(&base)
        } else {
            Arc::clone(&variant)
        };
        let started = Instant::now();
        if pipeline.process_tiles(Arc::clone(&frame), &[TILE]).is_err() {
            return result;
        }
        result.tile.push(started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        if pipeline.rescan(frame).is_err() {
            return result;
        }
        result.rescan.push(started.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn idle_results() -> &'static IdleResults {
    IDLE_RESULTS.get_or_init(measure_first_after_idle)
}

pub struct EyesFirstAfterIdle;

impl Bench for EyesFirstAfterIdle {
    fn id(&self) -> &'static str {
        "eyes.first_after_idle"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_models()
    }

    fn run(&self, recorder: &mut Recorder) {
        let result = idle_results();
        for sample in &result.tile {
            recorder.record(*sample);
        }
        for sample in &result.rescan {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let result = idle_results();
        let tile = stats_of(&result.tile);
        let rescan = stats_of(&result.rescan);
        Some(DetailTable {
            title: format!("First tile/rescan after {IDLE_SECS}s idle latency"),
            headers: vec![
                "op".into(),
                "samples".into(),
                "p50 ms".into(),
                "p99 ms".into(),
                "max ms".into(),
            ],
            rows: vec![
                vec![
                    "tile_to_index".into(),
                    result.tile.len().to_string(),
                    format!("{:.3}", tile.p50),
                    format!("{:.3}", tile.p99),
                    format!("{:.3}", tile.max),
                ],
                vec![
                    "full_rescan".into(),
                    result.rescan.len().to_string(),
                    format!("{:.3}", rescan.p50),
                    format!("{:.3}", rescan.p99),
                    format!("{:.3}", rescan.max),
                ],
            ],
            note: format!(
                "{IDLE_SAMPLES} cycles: {IDLE_SECS}s idle, then first tile then first rescan"
            ),
        })
    }
}

pub struct EyesDetector;

impl Bench for EyesDetector {
    fn id(&self) -> &'static str {
        "eyes.detector"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_detector()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &detector_results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let result = detector_results();
        Some(model_detail(
            "D-FINE detector step latency",
            &result.samples,
            &result.ep,
            &result.model,
        ))
    }
}

pub struct EyesIconEmbed;

impl Bench for EyesIconEmbed {
    fn id(&self) -> &'static str {
        "eyes.icon_embed"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_embedder()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &icon_embed_results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        let result = icon_embed_results();
        Some(model_detail(
            "Icon embedder step latency",
            &result.samples,
            &result.ep,
            &result.model,
        ))
    }
}
