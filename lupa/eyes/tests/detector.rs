mod common;

use std::sync::Arc;

use lupa_eyes::{DfineDetector, Embedder, Ep, Ocr, Pipeline, Rect};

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
    let img_path = std::env::var("HOME").unwrap()
        + "/.local/share/lupa/train/detector/data/dataset/test/images/pub_test_ai_platforms_colab.research.google.com_1729629950.png";
    let frame = common::load_png_full(&img_path);
    assert_eq!((frame.width, frame.height), (640, 640));
    let mut det = DfineDetector::new(ep).unwrap();
    let found = det.detect_frame(&frame).unwrap();
    println!(
        "detector ep={} count={} top={:.3}",
        det.ep(),
        found.len(),
        found.first().map_or(0.0, |d| d.score)
    );
    assert!(found.len() >= 150, "detections {}", found.len());
    for d in &found {
        assert!(d.rect.x >= 0 && d.rect.y >= 0);
        assert!(d.rect.right() <= frame.width as i32);
        assert!(d.rect.bottom() <= frame.height as i32);
        assert!(d.rect.w > 0 && d.rect.h > 0);
    }
    let non_text = found.iter().filter(|d| d.kind.index() != 3).count();
    assert!(non_text > 20);
}

#[test]
fn pipeline_detector_fuses_ocr() {
    let ep = Ep::from_env();
    let img_path = std::env::var("HOME").unwrap()
        + "/.local/share/lupa/train/detector/data/dataset/test/images/pub_test_ai_platforms_colab.research.google.com_1729629950.png";
    let frame = common::load_png_full(&img_path);
    let ocr = Ocr::for_model("v6-tiny", ep).unwrap();
    let mut pipe = Pipeline::try_new(ocr).unwrap();
    assert!(pipe.has_detector());
    pipe.set_window(1);
    let found = pipe.rescan(&frame).unwrap();
    let labeled = found.iter().filter(|d| d.text.is_some()).count();
    let partial_rect = Rect::new(10, 10, 300, 200);
    let tile = pipe.process_tiles(&frame, &[partial_rect]).unwrap();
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
