mod common;

use std::collections::BTreeSet;

use lupa_eyes::{Ep, Ocr, Rect, Rgba};

fn bucket(rect: &Rect) -> usize {
    let aspect = rect.w as f32 / rect.h.max(1) as f32;
    let tw = ((48.0 * aspect).round() as usize).clamp(16, 1920);
    [128, 256, 512, 1024, 1920]
        .iter()
        .position(|&width| tw <= width)
        .unwrap_or(4)
}

fn multi_bucket_frame(font: &ab_glyph::FontVec) -> Rgba {
    let labels = [
        ["OK", "Save", "File", "Edit"],
        ["Cancel", "Delete", "Copy", "Paste"],
        ["Open Folder", "Apply", "Rename", "Search"],
    ];
    let mut img = Rgba::filled(640, 140, [246, 245, 244, 255]);
    for (row, labels) in labels.iter().enumerate() {
        for (col, label) in labels.iter().enumerate() {
            let x = 16.0 + col as f32 * 150.0;
            let baseline = 28.0 + row as f32 * 38.0;
            common::draw_text(
                &mut img,
                x,
                baseline,
                label,
                font,
                13.0,
                [25, 25, 28, 255],
            );
        }
    }
    img
}

fn long_line_frame(font: &ab_glyph::FontVec) -> Rgba {
    common::render_line(
        font,
        "Upload failed (Error 42) downloading update 12% last modified 2026-12-16",
        16.0,
        true,
    )
}

#[test]
fn ocr_reuses_untouched_width_bucket_across_calls() {
    let fonts = common::load_fonts();
    assert!(!fonts.is_empty(), "missing UI font");
    let font = &fonts[0];
    let mixed = multi_bucket_frame(font);
    let wide = long_line_frame(font);
    let mixed_rect = Rect::new(0, 0, mixed.width as i32, mixed.height as i32);
    let wide_rect = Rect::new(0, 0, wide.width as i32, wide.height as i32);

    let mut reused = Ocr::for_model(&Ocr::model_from_env(), Ep::Cpu).unwrap();
    let mut first_ref = Ocr::for_model(&Ocr::model_from_env(), Ep::Cpu).unwrap();
    let mut second_ref = Ocr::for_model(&Ocr::model_from_env(), Ep::Cpu).unwrap();

    let first = reused.recognize(&mixed, mixed_rect).unwrap();
    let expected_first = first_ref.recognize(&mixed, mixed_rect).unwrap();
    println!(
        "first boxes={} buckets={:?}",
        first.len(),
        first.iter().map(|b| bucket(&b.rect)).collect::<BTreeSet<_>>()
    );
    assert_eq!(first, expected_first);
    assert!(first.len() >= 8, "first call must hit concurrent rec path");
    let first_buckets: BTreeSet<usize> = first.iter().map(|b| bucket(&b.rect)).collect();
    assert!(first_buckets.len() >= 2, "first call must use multiple buckets");

    let second = reused.recognize(&wide, wide_rect).unwrap();
    let expected_second = second_ref.recognize(&wide, wide_rect).unwrap();
    println!(
        "second boxes={} buckets={:?}",
        second.len(),
        second.iter().map(|b| bucket(&b.rect)).collect::<BTreeSet<_>>()
    );
    assert_eq!(second, expected_second);
    let second_buckets: BTreeSet<usize> = second.iter().map(|b| bucket(&b.rect)).collect();
    assert!(
        second_buckets
            .iter()
            .any(|bucket| !first_buckets.contains(bucket)),
        "second call must use an untouched bucket"
    );
}
