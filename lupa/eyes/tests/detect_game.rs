mod common;
use lupa_eyes::{DfineDetector, Ep};
#[test]
#[ignore]
fn detect_game_screenshots() {
    let models = lupa_core::paths::models().join("detector");
    for (label, path) in [
        ("r1", models.join("dfine_n_ui.onnx")),
        ("r2", models.join("r2/deim_n_ui_r2.onnx")),
    ] {
        let mut detector = match DfineDetector::from_path(&path, Ep::Cpu, 0.15) {
            Ok(d) => d,
            Err(e) => { println!("{label}: load err {e}"); continue; }
        };
        for name in ["aim-pixels-half", "balloons-pixels-half"] {
            let path = format!("/tmp/opencode/{name}.png");
            let frame = common::load_png_full(&path);
            let found = detector.detect_frame(&frame).unwrap();
            println!("{label} {name}: {} detections", found.len());
            for det in found.iter().take(8) {
                println!("  {:?} {:?} {:.3} {:?}", det.kind, det.rect, det.score, det.text);
            }
        }
    }
}
