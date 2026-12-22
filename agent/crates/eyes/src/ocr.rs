use crate::{Ocr, Text};
use dome_core::{Rect, Result};
use image::RgbImage;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};

pub struct Ocrs(OcrEngine);

impl Ocrs {
    pub fn load(det: &str, rec: &str) -> Result<Self> {
        Ok(Ocrs(OcrEngine::new(OcrEngineParams {
            detection_model: Some(rten::Model::load_file(det)?), recognition_model: Some(rten::Model::load_file(rec)?), ..Default::default()
        })?))
    }
}

impl Ocr for Ocrs {
    fn read(&self, img: &RgbImage) -> Result<Vec<Text>> {
        let src = ImageSource::from_bytes(img.as_raw(), img.dimensions())?;
        let input = self.0.prepare_input(src)?;
        let words = self.0.detect_words(&input)?;
        let lines = self.0.find_text_lines(&input, &words);
        Ok(self.0.recognize_text(&input, &lines)?.into_iter().flatten().map(|l| {
            let b = l.bounding_rect();
            Text { at: Rect { x: b.left() as i32, y: b.top() as i32, w: b.width() as i32, h: b.height() as i32 }, text: l.to_string(), sure: 0.8 }
        }).collect())
    }
}
