pub use png::EncodingError;

use crate::stroke::Stroke;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

pub struct Canvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    pub fn draw(&mut self, strokes: &[Stroke], color: Rgba, width: f32) {
        if width <= 0.0 || color.a == 0 || self.rgba.is_empty() {
            return;
        }
        for s in strokes {
            match s.points.as_slice() {
                [] => {}
                [p] => {
                    let r = radius(p.pressure, width);
                    self.stamp((p.x, p.y), r, (p.x, p.y), r, color);
                }
                points => {
                    for pair in points.windows(2) {
                        let a = &pair[0];
                        let b = &pair[1];
                        self.stamp(
                            (a.x, a.y),
                            radius(a.pressure, width),
                            (b.x, b.y),
                            radius(b.pressure, width),
                            color,
                        );
                    }
                }
            }
        }
    }

    fn stamp(&mut self, a: (f32, f32), ra: f32, b: (f32, f32), rb: f32, color: Rgba) {
        let (ax, ay) = a;
        let (bx, by) = b;
        if !ax.is_finite() || !ay.is_finite() || !bx.is_finite() || !by.is_finite() {
            return;
        }
        let grow = ra.max(rb) + 1.0;
        let x0 = ((ax.min(bx) - grow).floor().max(0.0) as i64).clamp(0, self.width as i64) as u32;
        let y0 = ((ay.min(by) - grow).floor().max(0.0) as i64).clamp(0, self.height as i64) as u32;
        let x1 = ((ax.max(bx) + grow).ceil().max(0.0) as i64).clamp(0, self.width as i64) as u32;
        let y1 = ((ay.max(by) + grow).ceil().max(0.0) as i64).clamp(0, self.height as i64) as u32;
        let dx = bx - ax;
        let dy = by - ay;
        let len2 = dx * dx + dy * dy;
        for y in y0..y1 {
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let t = if len2 <= f32::EPSILON {
                    0.0
                } else {
                    (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
                };
                let cx = ax + t * dx;
                let cy = ay + t * dy;
                let r = ra + (rb - ra) * t;
                let cov = (r + 0.5 - (px - cx).hypot(py - cy)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(x, y, color, cov);
                }
            }
        }
    }

    fn blend(&mut self, x: u32, y: u32, color: Rgba, cov: f32) {
        let sa = cov * (color.a as f32 / 255.0);
        if sa <= 0.0 {
            return;
        }
        let idx = (y as usize * self.width as usize + x as usize) * 4;
        let dst = &mut self.rgba[idx..idx + 4];
        if sa >= 1.0 {
            dst[0] = color.r;
            dst[1] = color.g;
            dst[2] = color.b;
            dst[3] = 255;
            return;
        }
        let da = dst[3] as f32 / 255.0;
        let oa = sa + da * (1.0 - sa);
        let inv = da * (1.0 - sa);
        dst[0] = ((color.r as f32 * sa + dst[0] as f32 * inv) / oa).round() as u8;
        dst[1] = ((color.g as f32 * sa + dst[1] as f32 * inv) / oa).round() as u8;
        dst[2] = ((color.b as f32 * sa + dst[2] as f32 * inv) / oa).round() as u8;
        dst[3] = (oa * 255.0).round() as u8;
    }

    pub fn composite_onto(&self, frame: &mut [u8]) -> bool {
        if frame.len() != self.rgba.len() {
            return false;
        }
        for (dst, src) in frame
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.rgba.as_chunks::<4>().0)
        {
            let sa = src[3] as f32 / 255.0;
            if sa <= 0.0 {
                continue;
            }
            if sa >= 1.0 {
                dst.copy_from_slice(src);
                continue;
            }
            let da = dst[3] as f32 / 255.0;
            let oa = sa + da * (1.0 - sa);
            let inv = da * (1.0 - sa);
            dst[0] = ((src[0] as f32 * sa + dst[0] as f32 * inv) / oa).round() as u8;
            dst[1] = ((src[1] as f32 * sa + dst[1] as f32 * inv) / oa).round() as u8;
            dst[2] = ((src[2] as f32 * sa + dst[2] as f32 * inv) / oa).round() as u8;
            dst[3] = (oa * 255.0).round() as u8;
        }
        true
    }

    pub fn encode_png(&self, out: &mut Vec<u8>) -> Result<(), EncodingError> {
        let mut encoder = png::Encoder::new(out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.rgba)?;
        writer.finish()
    }
}

pub fn rasterize(
    strokes: &[Stroke],
    width: u32,
    height: u32,
    color: Rgba,
    stroke_width: f32,
) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    canvas.draw(strokes, color, stroke_width);
    canvas
}

fn radius(pressure: f32, width: f32) -> f32 {
    let pressure = if pressure.is_finite() {
        pressure.clamp(0.0, 1.0)
    } else {
        0.0
    };
    width * (0.4 + 0.6 * pressure) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stroke::Point;

    const RED: Rgba = Rgba {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };

    fn stroke(points: &[(f32, f32)]) -> Stroke {
        Stroke {
            id: 1,
            agent: None,
            points: points
                .iter()
                .enumerate()
                .map(|(i, &(x, y))| Point {
                    x,
                    y,
                    t_ns: i as u64,
                    pressure: 1.0,
                })
                .collect(),
        }
    }

    fn px(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * canvas.width() as usize + x as usize) * 4;
        let b = canvas.rgba();
        [b[i], b[i + 1], b[i + 2], b[i + 3]]
    }

    #[test]
    fn horizontal_line_is_drawn_and_aa() {
        let s = stroke(&[(10.0, 20.0), (50.0, 20.0)]);
        let canvas = rasterize(&[s], 64, 40, RED, 4.5);
        let center = px(&canvas, 30, 20);
        assert_eq!(center, [255, 0, 0, 255]);
        let edge = px(&canvas, 30, 22);
        assert!(edge[3] > 0 && edge[3] < 255, "edge alpha {}", edge[3]);
        assert_eq!(px(&canvas, 30, 30), [0, 0, 0, 0]);
        assert_eq!(px(&canvas, 2, 2), [0, 0, 0, 0]);
        assert_eq!(px(&canvas, 62, 20)[3], 0);
    }

    #[test]
    fn single_point_dot_and_clipping() {
        let s = stroke(&[(0.0, 0.0)]);
        let canvas = rasterize(&[s], 16, 16, RED, 6.0);
        assert_eq!(px(&canvas, 0, 0)[3], 255);
        assert_eq!(px(&canvas, 8, 8)[3], 0);
        let off = stroke(&[(-20.0, 5.0), (0.0, 5.0)]);
        let canvas = rasterize(&[off], 16, 16, RED, 4.0);
        assert_eq!(px(&canvas, 0, 5)[3], 255);
    }

    #[test]
    fn pressure_scales_width() {
        let mut s = stroke(&[(10.0, 20.0), (50.0, 20.0)]);
        for p in &mut s.points {
            p.pressure = 0.0;
        }
        let thin = rasterize(&[s.clone()], 64, 40, RED, 8.0);
        for p in &mut s.points {
            p.pressure = 1.0;
        }
        let thick = rasterize(&[s], 64, 40, RED, 8.0);
        let count = |c: &Canvas| (0..40).filter(|&y| px(c, 30, y)[3] > 0).count();
        assert!(count(&thin) < count(&thick));
        assert!(count(&thin) >= 3);
    }

    #[test]
    fn composite_overlays_opaque_and_translucent() {
        let s = stroke(&[(20.0, 10.0), (40.0, 10.0)]);
        let canvas = rasterize(&[s], 64, 20, RED, 4.0);
        let mut frame = vec![30u8; 64 * 20 * 4];
        for p in frame.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        assert!(canvas.composite_onto(&mut frame));
        let at = |x: usize, y: usize| {
            let i = (y * 64 + x) * 4;
            [frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]
        };
        assert_eq!(at(30, 20 / 2), [255, 0, 0, 255]);
        assert_eq!(at(0, 0), [30, 30, 30, 255]);
        let mut short = vec![0u8; 8];
        assert!(!canvas.composite_onto(&mut short));
        let mut clear: Vec<u8> = vec![0; 64 * 20 * 4];
        assert!(canvas.composite_onto(&mut clear));
        let i = (10 * 64 + 30) * 4;
        assert_eq!(&clear[i..i + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn png_encodes_roundtrip_and_signature() {
        let s = stroke(&[(10.0, 10.0), (40.0, 10.0)]);
        let canvas = rasterize(&[s], 64, 32, RED, 3.0);
        let mut out = Vec::new();
        canvas.encode_png(&mut out).unwrap();
        assert_eq!(&out[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let w = u32::from_be_bytes(out[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(out[20..24].try_into().unwrap());
        assert_eq!((w, h), (64, 32));
        assert_eq!(out[25], 6);

        let decoder = png::Decoder::new(std::io::Cursor::new(&out));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (64, 32));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(&buf[..info.buffer_size()], canvas.rgba());
    }

    #[test]
    fn rejects_bad_inputs() {
        let s = stroke(&[(f32::NAN, 10.0), (30.0, 10.0)]);
        let canvas = rasterize(&[s], 32, 32, RED, 4.0);
        assert!(canvas.rgba().iter().all(|&b| b == 0));
        let ok = stroke(&[(10.0, 10.0), (20.0, 10.0)]);
        let zero = rasterize(std::slice::from_ref(&ok), 32, 32, RED, 0.0);
        assert!(zero.rgba().iter().all(|&b| b == 0));
        let alpha0 = rasterize(&[ok], 32, 32, Rgba { a: 0, ..RED }, 4.0);
        assert!(alpha0.rgba().iter().all(|&b| b == 0));
        let empty = rasterize(&[], 32, 32, RED, 4.0);
        assert!(empty.rgba().iter().all(|&b| b == 0));
    }
}
