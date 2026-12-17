use std::time::Instant;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use lupa_eyes::{Ep, Ocr, OcrPaths, Pipeline, Rect, Rgba};

use crate::recorder::Recorder;
use crate::runner::Bench;

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const TILE: Rect = Rect::new(8, 8, 256, 256);
const WARMUP: usize = 4;
const TILE_SAMPLES: usize = 30;
const RESCAN_SAMPLES: usize = 30;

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
    match std::env::var("LUPA_EYES_EP") {
        Ok(value) if !value.trim().is_empty() => Ep::from_env(),
        _ => Ep::Cpu,
    }
}

fn font_path() -> Option<&'static str> {
    FONT_PATHS.into_iter().find(|path| std::path::Path::new(path).is_file())
}

fn load_font() -> Option<FontVec> {
    let path = font_path()?;
    FontVec::try_from_vec(std::fs::read(path).ok()?).ok()
}

fn missing_models() -> Option<String> {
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

fn prepare() -> Option<(Pipeline, Rgba, Rgba)> {
    let font = load_font()?;
    let base = render_frame(&font, false);
    let variant = render_frame(&font, true);
    let ocr = Ocr::for_model(&Ocr::model_from_env(), env_ep()).ok()?;
    let mut pipeline = Pipeline::try_new(ocr).ok()?;
    if pipeline.ocr_mut().warmup().is_err() {
        return None;
    }
    for iteration in 0..WARMUP {
        let frame = if iteration % 2 == 0 { &base } else { &variant };
        if pipeline.process_tiles(frame, &[TILE]).is_err() {
            return None;
        }
    }
    Some((pipeline, base, variant))
}

pub struct EyesTile;

impl Bench for EyesTile {
    fn id(&self) -> &'static str {
        "eyes.tile_to_index"
    }

    fn skip_reason(&self) -> Option<String> {
        missing_models()
    }

    fn run(&self, recorder: &mut Recorder) {
        let Some((mut pipeline, base, variant)) = prepare() else {
            return;
        };
        for iteration in 0..TILE_SAMPLES {
            let frame = if iteration % 2 == 0 { &base } else { &variant };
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
        let Some((mut pipeline, base, variant)) = prepare() else {
            return;
        };
        for _ in 0..3 {
            if pipeline.rescan(&base).is_err() {
                return;
            }
        }
        for iteration in 0..RESCAN_SAMPLES {
            let frame = if iteration % 2 == 0 { &base } else { &variant };
            let started = Instant::now();
            if pipeline.rescan(frame).is_err() {
                return;
            }
            recorder.record(started.elapsed().as_secs_f64() * 1e3);
        }
    }
}
