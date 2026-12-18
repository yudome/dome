mod common;

use lupa_eyes::{Ep, Pipeline, Rect};
use std::sync::Arc;
use std::time::Instant;

fn pct(sorted: &[f64], p: f64) -> f64 {
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx]
}

fn full_frame(font: &ab_glyph::FontVec) -> lupa_eyes::Rgba {
    let mut img = lupa_eyes::Rgba::filled(1920, 1080, [26, 27, 31, 255]);
    let labels = [
        "File", "Edit", "View", "Save", "Open Folder", "Downloads", "Documents", "Pictures",
        "Settings", "Network", "Display", "Sound", "Power", "Battery 87%", "Volume", "Search",
        "New File", "Rename", "Delete", "Copy", "Cut", "Paste", "Properties", "Apply",
        "Cancel", "OK", "Are you sure?", "No results found", "Loading...", "Connected",
        "Wi-Fi: office-5G", "CPU: 23%  RAM: 4.1 GB", "Updated 2 minutes ago", "3 items selected",
        "Upload failed (Error 42)", "Downloading update 12%", "Last modified 2026-12-16",
        "user@host: ~/Documents", "System Information", "Disk Usage 64%", "Warnings",
        "Notifications", "Recent Files", "Home", "Trash", "Archive", "Export as PDF",
        "Share", "Print Preview", "Reset Zoom", "Full Screen", "Take Screenshot",
        "Record Video", "Lock Screen", "Log Out", "Restart", "Suspend", "Switch User",
        "Sign In", "Create Account", "Forgot Password?", "Email Address", "Username",
    ];
    for (i, text) in labels.iter().enumerate() {
        let col = i % 4;
        let row = i / 4;
        let x = 20 + col as i32 * 470;
        let y = 18 + row as i32 * 62;
        let px = 12.0 + (i % 5) as f32;
        let color = if row % 3 == 0 {
            [232, 232, 236, 255]
        } else {
            [170, 178, 190, 255]
        };
        common::draw_text(&mut img, x as f32, y as f32 + px, text, font, px, color);
    }
    img
}

#[test]
fn latency() {
    let ep = Ep::from_env();
    let fonts = common::load_fonts();
    let frame = Arc::new(full_frame(&fonts[0]));
    let tile = Rect::new(8, 8, 256, 256);
    let tile_frame = Arc::new(frame.crop(tile));
    let mut pipe = if std::env::var("LUPA_EYES_DETECTOR").ok().as_deref() == Some("0") {
        Pipeline::ocr_only(common::ocr_from_env(ep))
    } else {
        Pipeline::new(common::ocr_from_env(ep))
    };
    pipe.ocr_mut().warmup().unwrap();
    for _ in 0..4 {
        pipe.process_tiles(Arc::clone(&frame), &[tile]).unwrap();
    }
    let tile_full = Rect::new(0, 0, 256, 256);
    for _ in 0..3 {
        pipe.process_tiles(Arc::clone(&tile_frame), &[tile_full]).unwrap();
    }
    let mut tile_times = Vec::new();
    for _ in 0..40 {
        let t0 = Instant::now();
        pipe.process_tiles(Arc::clone(&tile_frame), &[tile_full]).unwrap();
        tile_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let mut ocr_tile_times = Vec::new();
    for _ in 0..40 {
        let t0 = Instant::now();
        pipe.ocr_mut().recognize(&tile_frame, tile_full).unwrap();
        ocr_tile_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let full_rect = Rect::new(0, 0, frame.width as i32, frame.height as i32);
    for _ in 0..2 {
        pipe.rescan(Arc::clone(&frame)).unwrap();
    }
    let mut rescan_times = Vec::new();
    for _ in 0..12 {
        let t0 = Instant::now();
        pipe.rescan(Arc::clone(&frame)).unwrap();
        rescan_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    for _ in 0..2 {
        pipe.ocr_mut().recognize(&frame, full_rect).unwrap();
    }
    let mut ocr_rescan_times = Vec::new();
    for _ in 0..12 {
        let t0 = Instant::now();
        pipe.ocr_mut().recognize(&frame, full_rect).unwrap();
        ocr_rescan_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let mut emb = common::embedder_from_env(ep);
    emb.warmup().unwrap();
    let icon = common::load_png_composited(
        "/usr/share/icons/AdwaitaLegacy/48x48/legacy/edit-delete.png",
        [26, 27, 31, 255],
    );
    for _ in 0..5 {
        emb.image(std::slice::from_ref(&icon)).unwrap();
    }
    let mut embed_times = Vec::new();
    for _ in 0..40 {
        let t0 = Instant::now();
        emb.image(std::slice::from_ref(&icon)).unwrap();
        embed_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    tile_times.sort_by(|a, b| a.total_cmp(b));
    ocr_tile_times.sort_by(|a, b| a.total_cmp(b));
    rescan_times.sort_by(|a, b| a.total_cmp(b));
    ocr_rescan_times.sort_by(|a, b| a.total_cmp(b));
    embed_times.sort_by(|a, b| a.total_cmp(b));
    let ocr_model = lupa_eyes::Ocr::model_from_env();
    println!(
        "model={} ocr={} det={} ep={} ocr_tile_p50={:.2}ms ocr_tile_p99={:.2}ms pipe_tile_p50={:.2}ms pipe_tile_p99={:.2}ms ocr_rescan_p50={:.2}ms ocr_rescan_p99={:.2}ms rescan_p50={:.2}ms rescan_p99={:.2}ms embed_p50={:.2}ms embed_p99={:.2}ms",
        emb.model(),
        ocr_model,
        u8::from(pipe.has_detector()),
        pipe.ocr().ep(),
        pct(&ocr_tile_times, 0.50),
        pct(&ocr_tile_times, 0.99),
        pct(&tile_times, 0.50),
        pct(&tile_times, 0.99),
        pct(&ocr_rescan_times, 0.50),
        pct(&ocr_rescan_times, 0.99),
        pct(&rescan_times, 0.50),
        pct(&rescan_times, 0.99),
        pct(&embed_times, 0.50),
        pct(&embed_times, 0.99),
    );
}
