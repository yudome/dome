use crate::detector::DfineDetector;
use crate::error::{EyesError, Result};
use crate::ocr::{Ocr, TextBox};
use crate::rgba::Rgba;
use crate::{Detection, ElementIndex, ElementKind, Rect, Source};

#[derive(Clone, Debug, PartialEq)]
pub struct Detected {
    pub rect: Rect,
    pub kind: ElementKind,
    pub score: f32,
    pub text: Option<String>,
    pub icon_label: Option<String>,
}

pub trait Detector {
    fn detect(&mut self, frame: &Rgba) -> Result<Vec<Detected>>;
}

pub struct Pipeline {
    ocr: Ocr,
    detector: Option<Box<dyn Detector + Send>>,
    index: ElementIndex,
    window: u64,
}

impl Pipeline {
    pub fn new(ocr: Ocr) -> Self {
        let detector = DfineDetector::from_default(ocr.ep())
            .ok()
            .flatten()
            .map(|d| Box::new(d) as Box<dyn Detector + Send>);
        Self {
            ocr,
            detector,
            index: ElementIndex::new(),
            window: 0,
        }
    }

    pub fn try_new(ocr: Ocr) -> Result<Self> {
        let detector =
            DfineDetector::from_default(ocr.ep())?.map(|d| Box::new(d) as Box<dyn Detector + Send>);
        Ok(Self {
            ocr,
            detector,
            index: ElementIndex::new(),
            window: 0,
        })
    }

    pub fn ocr_only(ocr: Ocr) -> Self {
        Self {
            ocr,
            detector: None,
            index: ElementIndex::new(),
            window: 0,
        }
    }

    pub fn with_detector(ocr: Ocr, detector: Box<dyn Detector + Send>) -> Self {
        Self {
            ocr,
            detector: Some(detector),
            index: ElementIndex::new(),
            window: 0,
        }
    }

    pub fn set_window(&mut self, window: u64) {
        self.window = window;
    }

    pub fn has_detector(&self) -> bool {
        self.detector.is_some()
    }

    pub fn ocr(&self) -> &Ocr {
        &self.ocr
    }

    pub fn ocr_mut(&mut self) -> &mut Ocr {
        &mut self.ocr
    }

    pub fn index(&self) -> &ElementIndex {
        &self.index
    }

    pub fn index_mut(&mut self) -> &mut ElementIndex {
        &mut self.index
    }

    pub fn process_tiles(&mut self, frame: &Rgba, changed_tiles: &[Rect]) -> Result<Vec<Detected>> {
        self.process_tiles_for(self.window, frame, changed_tiles)
    }

    pub fn process_tiles_for(
        &mut self,
        window: u64,
        frame: &Rgba,
        changed_tiles: &[Rect],
    ) -> Result<Vec<Detected>> {
        let (base, ocr_boxes) = if self.detector.is_some() {
            let detector = self
                .detector
                .as_mut()
                .ok_or_else(|| EyesError::Model("detector missing".into()))?;
            let ocr = &mut self.ocr;
            std::thread::scope(|scope| {
                let detect = scope.spawn(move || detect_tiles(detector, frame, changed_tiles));
                let ocr_result = recognize_tiles(ocr, frame, changed_tiles);
                let detect_result = detect
                    .join()
                    .map_err(|_| EyesError::Model("detector thread panicked".into()))?;
                Ok::<_, EyesError>((detect_result?, ocr_result?))
            })?
        } else {
            (
                Vec::new(),
                recognize_tiles(&mut self.ocr, frame, changed_tiles)?,
            )
        };
        let (mut detected, sources) = if self.detector.is_some() {
            let detector_sources = vec![Source::Detector; base.len()];
            fuse(base, detector_sources, ocr_boxes)
        } else {
            let mut detected = Vec::with_capacity(ocr_boxes.len());
            let mut sources = Vec::with_capacity(ocr_boxes.len());
            for b in ocr_boxes {
                detected.push(Detected {
                    rect: b.rect,
                    kind: ElementKind::Text,
                    score: b.score,
                    text: Some(b.text),
                    icon_label: None,
                });
                sources.push(Source::Ocr);
            }
            (detected, sources)
        };
        let mut paired: Vec<(Detected, Source)> = detected.drain(..).zip(sources).collect();
        paired.sort_unstable_by_key(|(d, _)| (d.rect.y, d.rect.x));
        let (detected, sources): (Vec<Detected>, Vec<Source>) = paired.into_iter().unzip();
        let borrowed: Vec<Detection<'_>> = detected
            .iter()
            .map(|d| Detection {
                rect: d.rect,
                kind: d.kind,
                score: d.score,
                text: d.text.as_deref(),
                icon_label: d.icon_label.as_deref(),
            })
            .collect();
        self.index
            .update_sourced(window, changed_tiles, &borrowed, &sources);
        Ok(detected)
    }

    pub fn rescan(&mut self, frame: &Rgba) -> Result<Vec<Detected>> {
        let full = Rect::new(0, 0, frame.width as i32, frame.height as i32);
        self.process_tiles(frame, &[full])
    }
}

fn detect_tiles(
    detector: &mut Box<dyn Detector + Send>,
    frame: &Rgba,
    changed_tiles: &[Rect],
) -> Result<Vec<Detected>> {
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let mut base: Vec<Detected> = Vec::new();
    for &tile in changed_tiles {
        let x0 = tile.x.clamp(0, fw);
        let y0 = tile.y.clamp(0, fh);
        let x1 = tile.right().clamp(0, fw);
        let y1 = tile.bottom().clamp(0, fh);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        if x0 == 0 && y0 == 0 && x1 == fw && y1 == fh {
            base.extend(detector.detect(frame)?);
        } else {
            let clip = Rect::new(x0, y0, x1 - x0, y1 - y0);
            let crop = frame.crop(clip);
            let mut found = detector.detect(&crop)?;
            for d in &mut found {
                d.rect.x += x0;
                d.rect.y += y0;
            }
            base.extend(found);
        }
    }
    base.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let mut deduped: Vec<Detected> = Vec::with_capacity(base.len());
    for d in base {
        if deduped.iter().any(|k| k.rect.iou(&d.rect) >= 0.5) {
            continue;
        }
        deduped.push(d);
    }
    Ok(deduped)
}

fn recognize_tiles(ocr: &mut Ocr, frame: &Rgba, changed_tiles: &[Rect]) -> Result<Vec<TextBox>> {
    let mut boxes = Vec::new();
    for &tile in changed_tiles {
        boxes.extend(ocr.recognize(frame, tile)?);
    }
    Ok(boxes)
}

fn contains_center(rect: &Rect, inner: &Rect) -> bool {
    if inner.w <= 0 || inner.h <= 0 {
        return false;
    }
    let cx = inner.x * 2 + inner.w;
    let cy = inner.y * 2 + inner.h;
    cx >= rect.x * 2
        && cx <= (rect.x + rect.w) * 2
        && cy >= rect.y * 2
        && cy <= (rect.y + rect.h) * 2
}

fn fuse(
    mut base: Vec<Detected>,
    mut sources: Vec<Source>,
    ocr_boxes: Vec<TextBox>,
) -> (Vec<Detected>, Vec<Source>) {
    let mut attached: Vec<Vec<TextBox>> = vec![Vec::new(); base.len()];
    let mut leftover: Vec<Detected> = Vec::new();
    for tb in ocr_boxes {
        let mut best: Option<(usize, i64)> = None;
        for (i, el) in base.iter().enumerate() {
            if contains_center(&el.rect, &tb.rect) {
                let area = el.rect.area();
                if best.is_none_or(|(_, ba)| area < ba) {
                    best = Some((i, area));
                }
            }
        }
        match best {
            Some((i, _)) => attached[i].push(tb),
            None => {
                leftover.push(Detected {
                    rect: tb.rect,
                    kind: ElementKind::Text,
                    score: tb.score,
                    text: Some(tb.text),
                    icon_label: None,
                });
                sources.push(Source::Ocr);
            }
        }
    }
    for (el, mut boxes) in base.iter_mut().zip(attached) {
        if boxes.is_empty() {
            continue;
        }
        boxes.sort_unstable_by_key(|b| (b.rect.y / 8, b.rect.x));
        let text = boxes
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            el.text = Some(text);
        }
    }
    base.extend(leftover);
    (base, sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(rect: Rect, kind: ElementKind, text: Option<&str>) -> Detected {
        Detected {
            rect,
            kind,
            score: 0.9,
            text: text.map(str::to_owned),
            icon_label: None,
        }
    }

    fn text_box(rect: Rect, text: &str) -> TextBox {
        TextBox {
            rect,
            text: text.to_owned(),
            score: 0.8,
        }
    }

    #[test]
    fn fuse_keeps_sources_and_attaches_text() {
        let base = vec![detected(
            Rect::new(0, 0, 100, 40),
            ElementKind::Button,
            None,
        )];
        let ocr = vec![text_box(Rect::new(10, 10, 30, 12), "Apply")];
        let (found, sources) = fuse(base, vec![Source::Detector], ocr);
        assert_eq!(sources, vec![Source::Detector]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text.as_deref(), Some("Apply"));
    }

    #[test]
    fn fuse_tags_leftover_ocr_as_ocr() {
        let ocr = vec![text_box(Rect::new(5, 5, 20, 10), "Other")];
        let (found, sources) = fuse(Vec::new(), Vec::new(), ocr);
        assert_eq!(sources, vec![Source::Ocr]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ElementKind::Text);
        assert_eq!(found[0].text.as_deref(), Some("Other"));
    }
}
