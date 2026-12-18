use lupa_ears::models::ModelPaths;
use lupa_ears::wake::WakeWord;
use lupa_eyes::{Ep, Ocr, Rect, Rgba};

#[test]
fn eyes_and_ears_sessions_share_ort_environment() {
    let mut ocr = Ocr::for_model("v6-tiny", Ep::Cpu).unwrap();
    let img = Rgba::filled(64, 64, [255, 255, 255, 255]);
    let boxes = ocr.recognize(&img, Rect::new(0, 0, 64, 64)).unwrap();
    assert!(boxes.len() < 100);

    let paths = ModelPaths::default();
    let mut wake = WakeWord::new_with_ep(&paths.wake, 0.5, Ep::Cpu).unwrap();
    let score = wake.score(&[0.0f32; 1280]).unwrap();
    assert!(score.is_finite());
    assert!((0.0..=1.0).contains(&score));
}
