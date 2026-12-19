#![cfg(feature = "onnx")]

#[test]
fn yolo_runs_on_onnx_runtime() {
    let Ok(model) = std::env::var("DOME_TEST_ONNX") else { return };
    let y = dome_eyes::onnx::Yolo::load(&model).unwrap();
    let img = image::RgbImage::new(1280, 640);
    let boxes = dome_eyes::Detector::detect(&y, &img).unwrap();
    assert_eq!(boxes, vec![dome_core::Rect { x: 100, y: 100, w: 200, h: 50 }]);
}
