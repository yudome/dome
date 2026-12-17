#![allow(dead_code)]

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use lupa_eyes::Rgba;

pub fn font_paths() -> Vec<&'static str> {
    let candidates = [
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    ];
    candidates
        .into_iter()
        .filter(|p| std::path::Path::new(p).exists())
        .collect()
}

pub fn load_fonts() -> Vec<FontVec> {
    font_paths()
        .into_iter()
        .map(|p| FontVec::try_from_vec(std::fs::read(p).unwrap()).unwrap())
        .collect()
}

pub fn draw_text(
    img: &mut Rgba,
    x: f32,
    baseline: f32,
    text: &str,
    font: &FontVec,
    px: f32,
    color: [u8; 4],
) -> f32 {
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let mut cursor = x;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let glyph = id.with_scale_and_position(scale, point(cursor, baseline));
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                let px_x = bounds.min.x as i32 + gx as i32;
                let px_y = bounds.min.y as i32 + gy as i32;
                if px_x < 0
                    || px_y < 0
                    || px_x >= img.width as i32
                    || px_y >= img.height as i32
                {
                    return;
                }
                let idx = (px_y as usize * img.width as usize + px_x as usize) * 4;
                let a = (cov * color[3] as f32).round().clamp(0.0, 255.0) as u8;
                for c in 0..3 {
                    let bg = img.data[idx + c] as f32;
                    let fg = color[c] as f32;
                    img.data[idx + c] = (bg + (fg - bg) * (a as f32 / 255.0)).round() as u8;
                }
                img.data[idx + 3] = 255;
            });
        }
        cursor += scaled.h_advance(id);
    }
    cursor - x
}

pub fn text_width(text: &str, font: &FontVec, px: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(px));
    text.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum()
}

pub fn render_line(font: &FontVec, text: &str, px: f32, light: bool) -> Rgba {
    let width = text_width(text, font, px);
    let h = (px * 1.6).ceil() as u32 + 12;
    let w = width.ceil() as u32 + 16;
    let (bg, fg) = if light {
        ([246u8, 245u8, 244u8, 255], [30u8, 30u8, 32u8, 255])
    } else {
        ([24u8, 24u8, 27u8, 255], [238u8, 238u8, 238u8, 255])
    };
    let mut img = Rgba::filled(w, h, bg);
    let scaled = font.as_scaled(PxScale::from(px));
    let baseline = 6.0 + scaled.ascent();
    draw_text(&mut img, 8.0, baseline, text, font, px, fg);
    img
}


pub fn load_png_composited(path: &str, bg: [u8; 4]) -> Rgba {
    let file = std::fs::File::open(path).unwrap();
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf).unwrap();
    let w = info.width;
    let h = info.height;
    let data = &buf[..info.buffer_size()];
    let channels = info.color_type.samples();
    let mut out = Rgba::filled(w, h, bg);
    for y in 0..h {
        for x in 0..w {
            let i = (y as usize * w as usize + x as usize) * channels;
            let (r, g, b, a) = match info.color_type {
                png::ColorType::Rgba => (data[i], data[i + 1], data[i + 2], data[i + 3]),
                png::ColorType::Rgb => (data[i], data[i + 1], data[i + 2], 255),
                png::ColorType::GrayscaleAlpha => (data[i], data[i], data[i], data[i + 1]),
                png::ColorType::Grayscale => (data[i], data[i], data[i], 255),
                _ => (0, 0, 0, 0),
            };
            let o = (y as usize * w as usize + x as usize) * 4;
            let af = a as f32 / 255.0;
            for (c, v) in [r, g, b].into_iter().enumerate() {
                out.data[o + c] = (bg[c] as f32 * (1.0 - af) + v as f32 * af).round() as u8;
            }
            out.data[o + 3] = 255;
        }
    }
    out
}

pub fn ocr_from_env(ep: lupa_eyes::Ep) -> lupa_eyes::Ocr {
    let name = lupa_eyes::Ocr::model_from_env();
    lupa_eyes::Ocr::for_model(&name, ep).unwrap()
}

pub fn embedder_from_env(ep: lupa_eyes::Ep) -> lupa_eyes::Embedder {
    let model = lupa_eyes::EmbedModel::from_env();
    lupa_eyes::Embedder::new(&lupa_eyes::EmbedPaths::for_model(model), ep).unwrap()
}

pub fn load_png_full(path: &str) -> Rgba {
    let file = std::fs::File::open(path).unwrap();
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf).unwrap();
    let w = info.width;
    let h = info.height;
    let data = &buf[..info.buffer_size()];
    let channels = info.color_type.samples();
    let mut out = Rgba::filled(w, h, [0, 0, 0, 255]);
    for y in 0..h {
        for x in 0..w {
            let i = (y as usize * w as usize + x as usize) * channels;
            let (r, g, b, a) = match info.color_type {
                png::ColorType::Rgba => (data[i], data[i + 1], data[i + 2], data[i + 3]),
                png::ColorType::Rgb => (data[i], data[i + 1], data[i + 2], 255),
                png::ColorType::GrayscaleAlpha => (data[i], data[i], data[i], data[i + 1]),
                png::ColorType::Grayscale => (data[i], data[i], data[i], 255),
                _ => (0, 0, 0, 0),
            };
            let o = (y as usize * w as usize + x as usize) * 4;
            out.data[o] = r;
            out.data[o + 1] = g;
            out.data[o + 2] = b;
            out.data[o + 3] = a;
        }
    }
    out
}
