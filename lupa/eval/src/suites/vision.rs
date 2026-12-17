use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use lupa_eyes::{
    DfineDetector, ElementKind, Embedder, Ep, Ocr, Rect, Rgba,
};

use crate::dataset::{coco, ocr};
use crate::metrics::{self, BBox, Detection, GroundTruth};

use super::{Skip, SuiteOutput, SuiteResult};

const ICONS: &[(&str, &str)] = &[
    ("edit-delete", "delete"),
    ("edit-cut", "cut"),
    ("edit-paste", "paste"),
    ("system-search", "search"),
    ("document-print", "print"),
    ("list-add", "add"),
    ("dialog-warning", "warning"),
    ("emblem-important", "important"),
    ("media-playback-start", "play"),
    ("media-playback-pause", "pause"),
    ("media-playback-stop", "stop"),
    ("emblem-downloads", "downloads"),
    ("emblem-photos", "photos"),
    ("insert-link", "link"),
    ("insert-text", "text"),
    ("mail-reply-sender", "reply"),
    ("mail-unread", "unread"),
    ("network-vpn", "vpn"),
    ("network-wired", "wired"),
    ("network-wireless", "wireless"),
    ("audio-volume-high", "volume"),
    ("battery-full", "battery"),
    ("camera-photo", "camera"),
    ("go-up", "up"),
    ("go-down", "down"),
    ("go-home", "home"),
    ("format-text-italic", "italic"),
    ("help-faq", "faq"),
    ("dialog-password", "password"),
    ("help-contents", "help"),
    ("emblem-favorite", "favorite"),
    ("edit-copy", "copy"),
];

fn load_png(path: &Path, background: Option<[u8; 4]>) -> Result<Rgba, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let width = info.width;
    let height = info.height;
    let data = &buf[..info.buffer_size()];
    let channels = info.color_type.samples();
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in data.chunks_exact(channels) {
        let (r, g, b, a) = match info.color_type {
            png::ColorType::Rgba => (pixel[0], pixel[1], pixel[2], pixel[3]),
            png::ColorType::Rgb => (pixel[0], pixel[1], pixel[2], 255),
            png::ColorType::GrayscaleAlpha => (pixel[0], pixel[0], pixel[0], pixel[1]),
            png::ColorType::Grayscale => (pixel[0], pixel[0], pixel[0], 255),
            _ => (0, 0, 0, 0),
        };
        if let Some(bg) = background {
            let alpha = a as f32 / 255.0;
            for (c, channel) in [r, g, b].into_iter().enumerate() {
                out.push((bg[c] as f32 * (1.0 - alpha) + channel as f32 * alpha).round() as u8);
            }
            out.push(255);
        } else {
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    Ok(Rgba::new(width, height, out))
}

fn load_png_composited(path: &Path, bg: [u8; 4]) -> Result<Rgba, String> {
    load_png(path, Some(bg))
}

fn load_png_full(path: &Path) -> Result<Rgba, String> {
    load_png(path, None)
}

fn model_root() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/lupa/models")
}

fn detector_test_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join(".local/share/lupa/train/detector/data/dataset_r2/test")
}

fn category_class(categories: &[coco::CocoCategory], category_id: u64) -> Option<usize> {
    let name = categories
        .iter()
        .find(|category| category.id == category_id)?
        .name
        .as_str();
    let kind = match name {
        "button" => ElementKind::Button,
        "icon" => ElementKind::Icon,
        "field" => ElementKind::Field,
        "text" => ElementKind::Text,
        "checkbox" => ElementKind::Checkbox,
        "slider" => ElementKind::Slider,
        "link" => ElementKind::Link,
        _ => ElementKind::Other,
    };
    Some(kind.index() as usize)
}

pub fn run_ocr() -> SuiteResult {
    let items = ocr::ensure().map_err(|e| Skip::new(format!("ocr dataset: {e}")))?;
    let ep = Ep::from_env();
    let model = Ocr::model_from_env();
    let mut engine = Ocr::for_model(&model, ep)
        .map_err(|e| Skip::new(format!("load OCR model {model}: {e}")))?;
    let dir = ocr::dir();
    let mut pairs = Vec::with_capacity(items.len());
    for item in &items {
        let path = dir.join(&item.image);
        let image = load_png_full(&path).map_err(Skip::new)?;
        let rect = Rect::new(0, 0, image.width as i32, image.height as i32);
        let mut boxes = engine
            .recognize(&image, rect)
            .map_err(|e| Skip::new(format!("ocr {}: {e}", item.image)))?;
        boxes.sort_by_key(|b| (b.rect.y, b.rect.x));
        let hypothesis = boxes
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        pairs.push((item.text.clone(), hypothesis));
    }
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(reference, hypothesis)| (reference.as_str(), hypothesis.as_str()))
        .collect();
    let cer = metrics::corpus_cer(&refs) * 100.0;
    let mut out = SuiteOutput::new(items.len());
    out.push(
        "ocr.cer",
        cer,
        items.len(),
        Some(format!("model={model} ep={ep}")),
    );
    Ok(out)
}

pub fn run_detector() -> SuiteResult {
    let test_dir = detector_test_dir();
    let annotations_path = test_dir.join("annotations/instances_test.json");
    let images_dir = test_dir.join("images");
    if !annotations_path.is_file() {
        return Err(Skip::new(format!(
            "missing detector test annotations at {}",
            annotations_path.display()
        )));
    }
    let dataset = coco::load(&annotations_path)
        .map_err(|e| Skip::new(format!("detector dataset: {e}")))?;
    let ep = Ep::from_env();
    let Some(mut detector) = DfineDetector::from_default(ep)
        .map_err(|e| Skip::new(format!("load detector: {e}")))?
    else {
        return Err(Skip {
            reason: format!(
                "no detector model at {}",
                model_root().join("detector/dfine_n_ui.onnx").display()
            ),
            dataset_size: dataset.images.len(),
        });
    };
    let mut detections = Vec::new();
    let mut ground_truths = Vec::new();
    for image in &dataset.images {
        let path = images_dir.join(&image.file_name);
        let frame = load_png_full(&path).map_err(Skip::new)?;
        for annotation in dataset.annotations.iter().filter(|a| a.image_id == image.id) {
            if let Some(class_id) = category_class(&dataset.categories, annotation.category_id) {
                ground_truths.push(GroundTruth {
                    bbox: BBox::new(
                        annotation.bbox[0],
                        annotation.bbox[1],
                        annotation.bbox[2],
                        annotation.bbox[3],
                    ),
                    class_id,
                });
            }
        }
        let found = detector
            .detect_frame(&frame)
            .map_err(|e| Skip::new(format!("detect {}: {e}", image.file_name)))?;
        for item in found {
            detections.push(Detection {
                bbox: BBox::new(
                    item.rect.x as f64,
                    item.rect.y as f64,
                    item.rect.w as f64,
                    item.rect.h as f64,
                ),
                class_id: item.kind.index() as usize,
                score: item.score as f64,
            });
        }
    }
    let map50 = metrics::map_at(&detections, &ground_truths, 0.5);
    let map_coco = metrics::map_coco(&detections, &ground_truths);
    let mut out = SuiteOutput::new(dataset.images.len());
    out.push(
        "detector.map50",
        map50,
        dataset.images.len(),
        Some(format!(
            "map50_95={map_coco:.4} annotations={} detections={} ep={ep}",
            ground_truths.len(),
            detections.len()
        )),
    );
    out.push(
        "detector.map50_95",
        map_coco,
        dataset.images.len(),
        Some("COCO-style IoU average".to_string()),
    );
    Ok(out)
}

pub fn run_icon() -> SuiteResult {
    let dir = PathBuf::from("/usr/share/icons/AdwaitaLegacy/48x48/legacy");
    let mut names = Vec::new();
    let mut words = Vec::new();
    let mut crops = Vec::new();
    for &(name, word) in ICONS {
        let path = dir.join(format!("{name}.png"));
        if !path.is_file() {
            continue;
        }
        let crop = load_png_composited(&path, [246, 245, 244, 255])
            .map_err(Skip::new)?;
        names.push(name);
        words.push(word);
        crops.push(crop);
    }
    if crops.is_empty() {
        return Err(Skip::new(format!(
            "no icons found in {}",
            dir.display()
        )));
    }
    let ep = Ep::from_env();
    let mut embedder =
        Embedder::default_paths(ep).map_err(|e| Skip::new(format!("load embedder: {e}")))?;
    let model = embedder.model();
    let mut hit = 0usize;
    let mut hit5 = 0usize;
    for (index, word) in words.iter().enumerate() {
        let ranked = embedder
            .icon_for_word(*word, &crops)
            .map_err(|e| Skip::new(format!("icon_for_word {word}: {e}")))?;
        if ranked.first().is_some_and(|(candidate, _)| *candidate == index) {
            hit += 1;
        }
        if ranked.iter().take(5).any(|(candidate, _)| *candidate == index) {
            hit5 += 1;
        }
    }
    let top1 = hit as f64 / words.len() as f64;
    let top5 = hit5 as f64 / words.len() as f64;
    let mut out = SuiteOutput::new(words.len());
    out.push(
        "icon.top1",
        top1,
        words.len(),
        Some(format!(
            "model={model} ep={ep} top5={top5:.3} hit={hit}/{} icons={}",
            words.len(),
            names.len()
        )),
    );
    Ok(out)
}
