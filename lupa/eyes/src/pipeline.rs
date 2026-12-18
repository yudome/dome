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

struct DetectorJob {
    frame: *const Rgba,
    tiles: *const Rect,
    tiles_len: usize,
    reply: std::sync::mpsc::SyncSender<Result<Vec<Detected>>>,
}

unsafe impl Send for DetectorJob {}

enum DetectorMsg {
    Run(DetectorJob),
    Shutdown,
}

struct DetectorWorker {
    tx: std::sync::mpsc::Sender<DetectorMsg>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl DetectorWorker {
    fn new(mut detector: Box<dyn Detector + Send>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<DetectorMsg>();
        let join = std::thread::Builder::new()
            .name("eyes-detector".into())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    match msg {
                        DetectorMsg::Shutdown => break,
                        DetectorMsg::Run(job) => {
                            let frame = unsafe { &*job.frame };
                            let tiles =
                                unsafe { std::slice::from_raw_parts(job.tiles, job.tiles_len) };
                            let result = detect_tiles(&mut detector, frame, tiles);
                            let _ = job.reply.send(result);
                        }
                    }
                }
            })
            .expect("spawn eyes detector");
        Self {
            tx,
            join: Some(join),
        }
    }

    fn start(
        &self,
        frame: &Rgba,
        tiles: &[Rect],
    ) -> Result<std::sync::mpsc::Receiver<Result<Vec<Detected>>>> {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        self.tx
            .send(DetectorMsg::Run(DetectorJob {
                frame: frame as *const Rgba,
                tiles: tiles.as_ptr(),
                tiles_len: tiles.len(),
                reply,
            }))
            .map_err(|_| EyesError::Model("detector worker closed".into()))?;
        Ok(rx)
    }
}

impl Drop for DetectorWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(DetectorMsg::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub struct Pipeline {
    ocr: Ocr,
    detector: Option<DetectorWorker>,
    index: ElementIndex,
    window: u64,
    highlight: Option<(u64, Rect, Rgba)>,
}

impl Pipeline {
    pub fn new(ocr: Ocr) -> Self {
        let detector = DfineDetector::from_default(ocr.ep())
            .ok()
            .flatten()
            .map(|d| DetectorWorker::new(Box::new(d) as Box<dyn Detector + Send>));
        Self {
            ocr,
            detector,
            index: ElementIndex::new(),
            window: 0,
            highlight: None,
        }
    }

    pub fn try_new(ocr: Ocr) -> Result<Self> {
        let detector = DfineDetector::from_default(ocr.ep())?
            .map(|d| DetectorWorker::new(Box::new(d) as Box<dyn Detector + Send>));
        Ok(Self {
            ocr,
            detector,
            index: ElementIndex::new(),
            window: 0,
            highlight: None,
        })
    }

    pub fn ocr_only(ocr: Ocr) -> Self {
        Self {
            ocr,
            detector: None,
            index: ElementIndex::new(),
            window: 0,
            highlight: None,
        }
    }

    pub fn with_detector(ocr: Ocr, detector: Box<dyn Detector + Send>) -> Self {
        Self {
            ocr,
            detector: Some(DetectorWorker::new(detector)),
            index: ElementIndex::new(),
            window: 0,
            highlight: None,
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
        let full = changed_tiles == [Rect::new(0, 0, frame.width as i32, frame.height as i32)];
        let mut highlight = None;
        if let Some((id, old, mut previous)) = self.highlight.take()
            && id == window && full
            && let Some(rect) = isolated_highlight(frame)
            && moved_only(&mut previous, old, frame, rect)
        {
            highlight = Some(rect);
        }
        let (base, ocr_boxes) = if highlight.is_some() {
            (Vec::new(), Vec::new())
        } else if self.detector.is_some() {
            let detector = self
                .detector
                .as_ref()
                .ok_or_else(|| EyesError::Model("detector missing".into()))?;
            let ocr = &mut self.ocr;
            let detect = detector.start(frame, changed_tiles)?;
            let ocr_result = recognize_tiles(ocr, frame, changed_tiles);
            let detect_result = detect
                .recv()
                .map_err(|_| EyesError::Model("detector worker panicked".into()))?;
            (detect_result?, ocr_result?)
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
        if paired.iter().all(|(d, _)| {
            d.text.as_deref().is_none_or(|text| !text.chars().any(char::is_alphanumeric))
                && (d.kind == ElementKind::Text || d.score < 0.5)
        })
            && full
            && let Some(rect) = highlight.or_else(|| isolated_highlight(frame))
        {
            self.highlight = Some((window, rect, frame.clone()));
            paired.push((Detected {
                rect,
                kind: ElementKind::Icon,
                score: 0.8,
                text: Some("highlighted".to_owned()),
                icon_label: None,
            }, Source::Detector));
        }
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

fn moved_only(previous: &mut Rgba, old: Rect, frame: &Rgba, new: Rect) -> bool {
    if (previous.width, previous.height, old.w, old.h) != (frame.width, frame.height, new.w, new.h) {
        return false;
    }
    let stride = frame.width as usize * 4;
    let pad = |r: Rect| Rect::new(r.x - 2, r.y - 2, r.w + 4, r.h + 4);
    let (a, b) = (pad(old), pad(new));
    let inside = |r: Rect| r.x >= 0 && r.y >= 0 && r.right() <= frame.width as i32 && r.bottom() <= frame.height as i32;
    if !inside(a) || !inside(b) || a.intersects(&b) {
        return false;
    }
    for row in 0..a.h {
        let start = |r: Rect| (r.y + row) as usize * stride + r.x as usize * 4;
        for byte in 0..a.w as usize * 4 {
            previous.data.swap(start(a) + byte, start(b) + byte);
        }
    }
    previous.data == frame.data
}

fn isolated_highlight(frame: &Rgba) -> Option<Rect> {
    let (mut left, mut top, mut right, mut bottom) = (frame.width, frame.height, 0, 0);
    let mut count = 0u64;
    for y in (0..frame.height).step_by(2) {
        for x in (0..frame.width).step_by(2) {
            let [r, g, b, a] = frame.pixel(x as i32, y as i32);
            let peak = r.max(g).max(b);
            if a < 192 || peak < 192 || peak - r.min(g).min(b) < 96 {
                continue;
            }
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            count += 1;
        }
    }
    if count < 16 {
        return None;
    }
    let rect = Rect::new(left as i32, top as i32, (right - left + 2) as i32, (bottom - top + 2) as i32);
    let area = rect.area() as u64;
    (count * 16 >= area * 3 && area * 8 < u64::from(frame.width) * u64::from(frame.height)).then_some(rect)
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

    #[test]
    fn highlight_requires_one_compact_accent() {
        let mut frame = Rgba::filled(100, 80, [30, 40, 50, 255]);
        assert_eq!(isolated_highlight(&frame), None);
        for y in 20..32 {
            for x in 12..24 {
                frame.data[(y * 100 + x) * 4] = 240;
            }
        }
        assert_eq!(isolated_highlight(&frame), Some(Rect::new(12, 20, 12, 12)));
        let mut moved = Rgba::filled(100, 80, [30, 40, 50, 255]);
        for y in 30..42 {
            for x in 54..66 {
                moved.data[(y * 100 + x) * 4] = 240;
            }
        }
        let old = isolated_highlight(&frame).unwrap();
        let new = isolated_highlight(&moved).unwrap();
        assert!(moved_only(&mut frame.clone(), old, &moved, new));
        moved.data[0] += 1;
        assert!(!moved_only(&mut frame.clone(), old, &moved, new));
        frame.data[0] = 240;
        assert_eq!(isolated_highlight(&frame), None);
    }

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
