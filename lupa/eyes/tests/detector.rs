mod common;

use std::sync::Arc;

use lupa_eyes::{DfineDetector, Embedder, Ep, Ocr, Pipeline, Rect};

fn fixture_labels(path: &std::path::Path, file_name: &str) -> Vec<([f32; 4], u8)> {
    let data: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let image_id = data["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|image| image["file_name"].as_str() == Some(file_name))
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    data["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|annotation| annotation["image_id"].as_i64() == Some(image_id))
        .map(|annotation| {
            let bbox = annotation["bbox"].as_array().unwrap();
            let box_xywh = [
                bbox[0].as_f64().unwrap() as f32,
                bbox[1].as_f64().unwrap() as f32,
                bbox[2].as_f64().unwrap() as f32,
                bbox[3].as_f64().unwrap() as f32,
            ];
            (box_xywh, annotation["category_id"].as_u64().unwrap() as u8)
        })
        .collect()
}

fn iou(rect: Rect, gt: [f32; 4]) -> f32 {
    let px0 = rect.x as f32;
    let py0 = rect.y as f32;
    let px1 = rect.right() as f32;
    let py1 = rect.bottom() as f32;
    let gx0 = gt[0];
    let gy0 = gt[1];
    let gx1 = gt[0] + gt[2];
    let gy1 = gt[1] + gt[3];
    let ix0 = px0.max(gx0);
    let iy0 = py0.max(gy0);
    let ix1 = px1.min(gx1);
    let iy1 = py1.min(gy1);
    let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
    let union = rect.w as f32 * rect.h as f32 + gt[2] * gt[3] - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

fn assert_send<T: Send>() {}

#[test]
fn types_are_send() {
    assert_send::<DfineDetector>();
    assert_send::<Ocr>();
    assert_send::<Embedder>();
    assert_send::<Pipeline>();
    assert_send::<Box<dyn lupa_eyes::Detector + Send>>();
    let _ = Arc::new(());
}

#[test]
fn detector_detects_ui_screenshot() {
    let ep = Ep::from_env();
    let img_path = lupa_core::paths::train()
        .join(
            "detector/data/dataset/test/images/pub_test_ai_platforms_colab.research.google.com_1729629950.png",
        );
    let labels_path = img_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("annotations/instances_test.json");
    let image_name = img_path.file_name().unwrap().to_string_lossy().into_owned();
    let img_path = img_path.to_string_lossy();
    let frame = common::load_png_full(&img_path);
    assert_eq!((frame.width, frame.height), (640, 640));
    let labels = fixture_labels(&labels_path, &image_name);
    assert_eq!(labels.len(), 53);
    let mut det = DfineDetector::new(ep).unwrap();
    let found = det.detect_frame(&frame).unwrap();
    let matched = labels
        .iter()
        .filter(|(gt, _)| found.iter().any(|d| iou(d.rect, *gt) >= 0.5))
        .count();
    let class_matched = labels
        .iter()
        .filter(|(gt, kind)| {
            found
                .iter()
                .any(|d| d.kind.index() == *kind && iou(d.rect, *gt) >= 0.5)
        })
        .count();
    println!(
        "detector ep={} count={} top={:.3} gt={} matched={} class_matched={}",
        det.ep(),
        found.len(),
        found.first().map_or(0.0, |d| d.score),
        labels.len(),
        matched,
        class_matched
    );
    assert!(
        matched * 10 >= labels.len() * 7,
        "matched {matched}/{} labelled UI elements at IoU >= 0.5",
        labels.len()
    );
    assert!(
        class_matched * 10 >= labels.len() * 7,
        "matched {class_matched}/{} labelled UI elements with kind at IoU >= 0.5",
        labels.len()
    );
    for d in &found {
        assert!(d.rect.x >= 0 && d.rect.y >= 0);
        assert!(d.rect.right() <= frame.width as i32);
        assert!(d.rect.bottom() <= frame.height as i32);
        assert!(d.rect.w > 0 && d.rect.h > 0);
    }
    assert!(found.iter().any(|d| d.kind.index() != 3));
}

#[test]
fn pipeline_detector_fuses_ocr() {
    let ep = Ep::from_env();
    let img_path = lupa_core::paths::train()
        .join(
            "detector/data/dataset/test/images/pub_test_ai_platforms_colab.research.google.com_1729629950.png",
        );
    let img_path = img_path.to_string_lossy();
    let frame = Arc::new(common::load_png_full(&img_path));
    let ocr = Ocr::for_model("v6-tiny", ep).unwrap();
    let mut pipe = Pipeline::try_new(ocr).unwrap();
    assert!(pipe.has_detector());
    pipe.set_window(1);
    let found = pipe.rescan(Arc::clone(&frame)).unwrap();
    let labeled = found.iter().filter(|d| d.text.is_some()).count();
    let partial_rect = Rect::new(10, 10, 300, 200);
    let tile = pipe.process_tiles(Arc::clone(&frame), &[partial_rect]).unwrap();
    println!(
        "pipeline count={} labeled={} tile={} elements={}",
        found.len(),
        labeled,
        tile.len(),
        pipe.index().elements(1).len()
    );
    assert!(found.len() >= 60);
    assert!(labeled >= 5);
}
