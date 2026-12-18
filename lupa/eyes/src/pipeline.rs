use std::sync::Arc;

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
    frame: Arc<Rgba>,
    tiles: Vec<Rect>,
    reply: std::sync::mpsc::SyncSender<Result<Vec<Detected>>>,
}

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
                            let result = detect_tiles(&mut detector, &job.frame, &job.tiles);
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
        frame: Arc<Rgba>,
        tiles: Vec<Rect>,
    ) -> Result<std::sync::mpsc::Receiver<Result<Vec<Detected>>>> {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        self.tx
            .send(DetectorMsg::Run(DetectorJob {
                frame,
                tiles,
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
    highlight: Option<(u64, Vec<Rect>, Arc<Rgba>)>,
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

    pub fn process_tiles(
        &mut self,
        frame: Arc<Rgba>,
        changed_tiles: &[Rect],
    ) -> Result<Vec<Detected>> {
        self.process_tiles_for(self.window, frame, changed_tiles)
    }

    pub fn process_tiles_for(
        &mut self,
        window: u64,
        frame: Arc<Rgba>,
        changed_tiles: &[Rect],
    ) -> Result<Vec<Detected>> {
        let full = changed_tiles == [Rect::new(0, 0, frame.width as i32, frame.height as i32)];
        let mut highlights = None;
        if let Some((id, old, previous)) = self.highlight.take()
            && id == window
            && full
        {
            let mut regions = highlight_regions(&frame);
            if regions.is_empty() {
                regions.extend(isolated_highlight(&frame));
            }
            if !regions.is_empty() && moved_regions_only(&previous, &old, &frame, &regions) {
                highlights = Some(regions);
            }
        }
        let (base, ocr_boxes) = if highlights.is_some() {
            (Vec::new(), Vec::new())
        } else if self.detector.is_some() {
            let detector = self
                .detector
                .as_ref()
                .ok_or_else(|| EyesError::Model("detector missing".into()))?;
            let ocr = &mut self.ocr;
            let detect = detector.start(Arc::clone(&frame), changed_tiles.to_vec())?;
            let ocr_result = recognize_tiles(ocr, &frame, changed_tiles);
            let detect_result = detect
                .recv()
                .map_err(|_| EyesError::Model("detector worker panicked".into()))?;
            (detect_result?, ocr_result?)
        } else {
            (
                Vec::new(),
                recognize_tiles(&mut self.ocr, &frame, changed_tiles)?,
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
        let mut visual_highlight = false;
        if full && let Some(regions) = highlights {
            self.highlight = Some((window, regions.clone(), frame.clone()));
            visual_highlight = true;
            for rect in regions {
                paired.push((Detected {
                    rect,
                    kind: ElementKind::Icon,
                    score: 0.8,
                    text: Some("highlighted".to_owned()),
                    icon_label: None,
                }, Source::Detector));
            }
        }
        let mut scan_highlight = full && !visual_highlight;
        if scan_highlight {
            let (mut max_x0, mut min_x1, mut max_y0, mut min_y1) =
                (i64::MIN, i64::MAX, i64::MIN, i64::MAX);
            let mut blockers = false;
            for (d, _) in &paired {
                let alnum = d
                    .text
                    .as_deref()
                    .is_some_and(|text| text.chars().any(char::is_alphanumeric));
                let p = !alnum && (d.kind == ElementKind::Text || d.score < 0.5);
                if p {
                    continue;
                }
                blockers = true;
                max_x0 = max_x0.max(d.rect.x as i64);
                min_x1 = min_x1.min(d.rect.right() as i64);
                max_y0 = max_y0.max(d.rect.y as i64);
                min_y1 = min_y1.min(d.rect.bottom() as i64);
            }
            if blockers {
                let wx = (max_x0 - min_x1).max(0);
                let wy = (max_y0 - min_y1).max(0);
                if (wx as u128) * (wy as u128) * 8
                    >= (frame.width as u128) * (frame.height as u128)
                {
                    scan_highlight = false;
                }
            }
        }
        if scan_highlight
            && let Some(rect) = isolated_highlight(&frame)
            && paired
                .iter()
                .filter(|(detected, _)| !detected.rect.intersects(&rect))
                .all(|(d, _)| {
                    d.text
                        .as_deref()
                        .is_none_or(|text| !text.chars().any(char::is_alphanumeric))
                        && (d.kind == ElementKind::Text || d.score < 0.5)
                })
        {
            paired.retain(|(detected, _)| !detected.rect.intersects(&rect));
            self.highlight = Some((window, vec![rect], frame.clone()));
            visual_highlight = true;
            paired.push((Detected {
                rect,
                kind: ElementKind::Icon,
                score: 0.8,
                text: Some("highlighted".to_owned()),
                icon_label: None,
            }, Source::Detector));
        }
        let has_word = paired.iter().any(|(det, _)| {
            det.text
                .as_deref()
                .is_some_and(|text| text.chars().filter(|ch| ch.is_alphabetic()).nth(2).is_some())
        });
        if full && !has_word && !visual_highlight {
            let regions = highlight_regions(&frame);
            if !regions.is_empty() {
                self.highlight = Some((window, regions.clone(), frame.clone()));
            }
            for rect in regions {
                paired.push((Detected {
                    rect,
                    kind: ElementKind::Icon,
                    score: 0.8,
                    text: Some("highlighted".to_owned()),
                    icon_label: None,
                }, Source::Detector));
            }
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

    pub fn warmup_tile(&mut self) -> Result<()> {
        let frame = Arc::new(Rgba::filled(512, 512, [255, 255, 255, 255]));
        self.process_tiles(frame, &[Rect::new(0, 0, 256, 256)])?;
        self.ocr.warmup_rec_shapes(&[(128, 2), (256, 2)])
    }

    pub fn rescan(&mut self, frame: Arc<Rgba>) -> Result<Vec<Detected>> {
        let full = Rect::new(0, 0, frame.width as i32, frame.height as i32);
        self.process_tiles(frame, &[full])
    }
}

#[cfg(test)]
fn moved_only(previous: &Rgba, old: Rect, frame: &Rgba, new: Rect) -> bool {
    moved_regions_only(previous, &[old], frame, &[new])
}

fn moved_regions_only(previous: &Rgba, old: &[Rect], frame: &Rgba, new: &[Rect]) -> bool {
    if (previous.width, previous.height) != (frame.width, frame.height)
        || previous.data.len() != frame.data.len()
    {
        return false;
    }
    if previous.data == frame.data {
        return !new.is_empty();
    }
    let Some(reference) = old.first() else {
        return false;
    };
    if new.is_empty() || new.len() > 8 {
        return false;
    }
    for rect in new {
        if (rect.w - reference.w).abs() > 8 || (rect.h - reference.h).abs() > 8 {
            return false;
        }
    }
    let pad = |r: Rect| Rect::new(r.x - 3, r.y - 3, r.w + 6, r.h + 6);
    let regions: Vec<Rect> = old.iter().chain(new.iter()).map(|rect| pad(*rect)).collect();
    for rect in &regions {
        if rect.x < 0
            || rect.y < 0
            || rect.right() > frame.width as i32
            || rect.bottom() > frame.height as i32
        {
            return false;
        }
    }
    for y in 0..frame.height as i32 {
        for x in 0..frame.width as i32 {
            if regions
                .iter()
                .any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
            {
                continue;
            }
            let i = (y as usize * frame.width as usize + x as usize) * 4;
            for k in 0..4 {
                if (previous.data[i + k] as i32 - frame.data[i + k] as i32).abs() > 32 {
                    return false;
                }
            }
        }
    }
    true
}

fn isolated_highlight(frame: &Rgba) -> Option<Rect> {
    let width = frame.width as usize;
    let height = frame.height as usize;
    let data = &frame.data;
    let (mut left, mut top, mut right, mut bottom) = (frame.width, frame.height, 0, 0);
    let mut count = 0u64;
    let mut y = 0;
    while y < height {
        let row = y * width * 4;
        let mut x = 0;
        while x < width {
            let i = row + x * 4;
            let r = data[i];
            let g = data[i + 1];
            let b = data[i + 2];
            let a = data[i + 3];
            let peak = r.max(g).max(b);
            if a >= 192 && peak >= 192 && peak - r.min(g).min(b) >= 96 {
                let xu = x as u32;
                let yu = y as u32;
                left = left.min(xu);
                right = right.max(xu);
                top = top.min(yu);
                bottom = bottom.max(yu);
                count += 1;
            }
            x += 2;
        }
        y += 2;
    }
    if count < 16 {
        return None;
    }
    let rect = Rect::new(left as i32, top as i32, (right - left + 2) as i32, (bottom - top + 2) as i32);
    let area = rect.area() as u64;
    (count * 16 >= area * 3 && area * 8 < u64::from(frame.width) * u64::from(frame.height)).then_some(rect)
}

fn highlight_regions(frame: &Rgba) -> Vec<Rect> {
    let width = frame.width as usize;
    let height = frame.height as usize;
    let sw = width.div_ceil(2);
    let sh = height.div_ceil(2);
    if sw == 0 || sh == 0 {
        return Vec::new();
    }
    let mut bright = vec![false; sw * sh];
    for sy in 0..sh {
        let y = (sy * 2) as i32;
        for sx in 0..sw {
            let x = (sx * 2) as i32;
            let [r, g, b, a] = frame.pixel(x, y);
            let peak = r.max(g).max(b);
            if a >= 192 && peak >= 160 && peak - r.min(g).min(b) >= 80 {
                bright[sy * sw + sx] = true;
            }
        }
    }
    let frame_area = (width as u64).saturating_mul(height as u64);
    let mut seen = vec![false; sw * sh];
    let mut stack = Vec::new();
    let mut regions = Vec::new();
    for sy in 0..sh {
        for sx in 0..sw {
            let start = sy * sw + sx;
            if !bright[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            stack.push(start);
            let (mut left, mut right, mut top, mut bottom, mut count) = (sx, sx, sy, sy, 0u64);
            while let Some(index) = stack.pop() {
                let cx = index % sw;
                let cy = index / sw;
                count += 1;
                left = left.min(cx);
                right = right.max(cx);
                top = top.min(cy);
                bottom = bottom.max(cy);
                let x0 = cx.saturating_sub(1);
                let x1 = (cx + 1).min(sw - 1);
                let y0 = cy.saturating_sub(1);
                let y1 = (cy + 1).min(sh - 1);
                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        let next = ny * sw + nx;
                        if bright[next] && !seen[next] {
                            seen[next] = true;
                            stack.push(next);
                        }
                    }
                }
            }
            if count < 16 {
                continue;
            }
            let rect = Rect::new(
                (left * 2) as i32,
                (top * 2) as i32,
                ((right - left) * 2 + 2) as i32,
                ((bottom - top) * 2 + 2) as i32,
            );
            let area = rect.area() as u64;
            if area == 0 || area.saturating_mul(8) >= frame_area {
                continue;
            }
            if count.saturating_mul(8) < area {
                continue;
            }
            regions.push(rect);
        }
    }
    regions.sort_unstable_by_key(|rect| (rect.y, rect.x));
    regions.truncate(8);
    regions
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
    fn highlight_regions_finds_each_compact_accent() {
        let mut frame = Rgba::filled(100, 80, [30, 40, 50, 255]);
        for (x0, y0) in [(12, 20), (60, 44)] {
            for y in y0..y0 + 12 {
                for x in x0..x0 + 12 {
                    let offset = (y * 100 + x) * 4;
                    frame.data[offset] = 240;
                    frame.data[offset + 1] = 80;
                }
            }
        }
        assert_eq!(
            highlight_regions(&frame),
            vec![Rect::new(12, 20, 12, 12), Rect::new(60, 44, 12, 12)]
        );
        let flat = Rgba::filled(100, 80, [30, 40, 50, 255]);
        assert!(highlight_regions(&flat).is_empty());
        let mut single = flat.clone();
        single.data[0] = 240;
        assert!(highlight_regions(&single).is_empty());
    }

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
        assert!(moved_only(&frame, old, &moved, new));
        assert!(moved_only(&moved, new, &moved, new));
        let mut adjacent = Rgba::filled(100, 80, [30, 40, 50, 255]);
        for y in 20..32 {
            for x in 26..38 {
                adjacent.data[(y * 100 + x) * 4] = 240;
            }
        }
        assert!(moved_only(&frame, old, &adjacent, Rect::new(26, 20, 12, 12)));
        moved.data[0] += 1;
        assert!(moved_only(&frame, old, &moved, new));
        moved.data[0] += 32;
        assert!(!moved_only(&frame, old, &moved, new));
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

    struct GatedDetector {
        entered: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
        release: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    }

    impl Detector for GatedDetector {
        fn detect(&mut self, frame: &Rgba) -> Result<Vec<Detected>> {
            *self.entered.0.lock().unwrap() = true;
            self.entered.1.notify_all();
            let mut released = self.release.0.lock().unwrap();
            while !*released {
                released = self.release.1.wait(released).unwrap();
            }
            Ok(vec![Detected {
                rect: Rect::new(0, 0, frame.width as i32, frame.height as i32),
                kind: ElementKind::Icon,
                score: 0.9,
                text: None,
                icon_label: Some(frame.data[0].to_string()),
            }])
        }
    }

    #[test]
    fn detector_owns_frame_when_ocr_panics() {
        let entered = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let release = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let worker = DetectorWorker::new(Box::new(GatedDetector {
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        }));
        let frame = Arc::new(Rgba::filled(4, 4, [7, 8, 9, 255]));
        let rx = worker
            .start(Arc::clone(&frame), vec![Rect::new(0, 0, 4, 4)])
            .unwrap();
        {
            let mut ready = entered.0.lock().unwrap();
            while !*ready {
                ready = entered.1.wait(ready).unwrap();
            }
        }
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| panic!("ocr")));
        assert!(panicked.is_err());
        drop(frame);
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        let detected = rx.recv().unwrap().unwrap();
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].icon_label.as_deref(), Some("7"));
    }
}
