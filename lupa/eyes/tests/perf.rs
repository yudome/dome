use std::time::{Duration, Instant};

use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect};

const W: u64 = 7;

fn dets(jitter: i32) -> Vec<Detection<'static>> {
    (0..300)
        .map(|i: i32| Detection {
            rect: Rect::new(
                (i % 20) * 90 + 10 + jitter,
                (i / 20) * 40 + 10 + (jitter & 1),
                64,
                28,
            ),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Item"),
            icon_label: None,
        })
        .collect()
}

#[test]
fn update_300_elements_p99_under_half_ms() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    ix.update(W, &[full], &dets(0));
    let mut d = dets(0);
    for _ in 0..3 {
        ix.update(W, &[full], &d);
    }
    let mut samples = Vec::with_capacity(1000);
    for k in 0..1000 {
        let j = k % 3;
        for (i, det) in d.iter_mut().enumerate() {
            det.rect = Rect::new(
                (i as i32 % 20) * 90 + 10 + j,
                (i as i32 / 20) * 40 + 10 + (j & 1),
                64,
                28,
            );
        }
        let t = Instant::now();
        ix.update(W, &[full], &d);
        samples.push(t.elapsed());
    }
    assert_eq!(ix.elements(W).len(), 300);
    let ids: Vec<u32> = ix.elements(W).iter().map(|e| e.id.0).collect();
    assert_eq!(ids, (1..=300).collect::<Vec<u32>>());
    samples.sort_unstable();
    let p50 = samples[500];
    let p99 = samples[989];
    eprintln!("update 300 elements: p50 {p50:?} p99 {p99:?}");
    if cfg!(debug_assertions) {
        return;
    }
    assert!(p99 < Duration::from_micros(500), "p99 {p99:?}");
}
