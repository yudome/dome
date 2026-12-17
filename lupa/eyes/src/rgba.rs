use crate::Rect;

#[derive(Clone, Debug)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Rgba {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data,
        }
    }

    pub fn filled(width: u32, height: u32, color: [u8; 4]) -> Self {
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..width as usize * height as usize {
            data.extend_from_slice(&color);
        }
        Self {
            width,
            height,
            data,
        }
    }

    pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return [0, 0, 0, 0];
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ]
    }

    pub fn crop(&self, rect: Rect) -> Self {
        let x0 = rect.x.clamp(0, self.width as i32);
        let y0 = rect.y.clamp(0, self.height as i32);
        let x1 = rect.right().clamp(0, self.width as i32);
        let y1 = rect.bottom().clamp(0, self.height as i32);
        let w = (x1 - x0).max(0) as usize;
        let h = (y1 - y0).max(0) as usize;
        let mut data = Vec::with_capacity(w * h * 4);
        for y in y0..y1 {
            let start = (y as usize * self.width as usize + x0 as usize) * 4;
            data.extend_from_slice(&self.data[start..start + w * 4]);
        }
        Self {
            width: w as u32,
            height: h as u32,
            data,
        }
    }
}

pub(crate) struct Norm {
    pub order: [usize; 3],
    pub mean: [f32; 3],
    pub std: [f32; 3],
}

pub(crate) const BGR_IMAGENET: Norm = Norm {
    order: [2, 1, 0],
    mean: [0.485, 0.456, 0.406],
    std: [0.229, 0.224, 0.225],
};

pub(crate) const BGR_HALF: Norm = Norm {
    order: [2, 1, 0],
    mean: [0.5, 0.5, 0.5],
    std: [0.5, 0.5, 0.5],
};

pub(crate) const RGB_HALF: Norm = Norm {
    order: [0, 1, 2],
    mean: [0.5, 0.5, 0.5],
    std: [0.5, 0.5, 0.5],
};

pub(crate) const RGB_UNIT: Norm = Norm {
    order: [0, 1, 2],
    mean: [0.0, 0.0, 0.0],
    std: [1.0, 1.0, 1.0],
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_resized(
    frame: &Rgba,
    rect: Rect,
    dw: usize,
    dh: usize,
    dst_stride: usize,
    dst_plane: usize,
    dst_base: usize,
    norm: &Norm,
    out: &mut [f32],
) {
    let x0 = rect.x.clamp(0, frame.width as i32);
    let y0 = rect.y.clamp(0, frame.height as i32);
    let x1 = rect.right().clamp(0, frame.width as i32);
    let y1 = rect.bottom().clamp(0, frame.height as i32);
    let sw = (x1 - x0).max(1) as usize;
    let sh = (y1 - y0).max(1) as usize;
    let fw = frame.width as usize;
    let fh = frame.height as usize;
    let data = &frame.data;
    let inv = [1.0 / norm.std[0], 1.0 / norm.std[1], 1.0 / norm.std[2]];
    let sc = [inv[0] / 255.0, inv[1] / 255.0, inv[2] / 255.0];
    let off = [
        -norm.mean[0] * inv[0],
        -norm.mean[1] * inv[1],
        -norm.mean[2] * inv[2],
    ];
    let gx0 = x0 as usize;
    let gy0 = y0 as usize;
    if sw == dw && sh == dh && gx0 + dw <= fw && gy0 + dh <= fh {
        for dy in 0..dh {
            let src_row = (gy0 + dy) * fw + gx0;
            let dst_row = dst_base + dy * dst_stride;
            for dx in 0..dw {
                let i = (src_row + dx) * 4;
                for c in 0..3 {
                    out[dst_row + c * dst_plane + dx] =
                        data[i + norm.order[c]] as f32 * sc[c] + off[c];
                }
            }
        }
        return;
    }
    const MAX_W: usize = 2048;
    let mut xs0 = [0usize; MAX_W];
    let mut xs1 = [0usize; MAX_W];
    let mut xw = [0.0f32; MAX_W];
    let dwc = dw.min(MAX_W);
    let sxf = sw as f32 / dw as f32;
    for dx in 0..dwc {
        let fx = ((dx as f32 + 0.5) * sxf - 0.5).clamp(0.0, (sw - 1) as f32);
        let ix0 = fx.floor() as usize;
        xs0[dx] = (gx0 + ix0).min(fw - 1);
        xs1[dx] = (gx0 + (ix0 + 1).min(sw - 1)).min(fw - 1);
        xw[dx] = fx - ix0 as f32;
    }
    let syf = sh as f32 / dh as f32;
    for dy in 0..dh {
        let fy = ((dy as f32 + 0.5) * syf - 0.5).clamp(0.0, (sh - 1) as f32);
        let iy0 = fy.floor() as usize;
        let wy = fy - iy0 as f32;
        let row0 = (gy0 + iy0).min(fh - 1) * fw;
        let row1 = (gy0 + (iy0 + 1).min(sh - 1)).min(fh - 1) * fw;
        let dst_row = dst_base + dy * dst_stride;
        let wy0 = 1.0 - wy;
        for dx in 0..dwc {
            let gxa = xs0[dx];
            let gxb = xs1[dx];
            let wx = xw[dx];
            let i00 = (row0 + gxa) * 4;
            let i01 = (row0 + gxb) * 4;
            let i10 = (row1 + gxa) * 4;
            let i11 = (row1 + gxb) * 4;
            let w00 = wy0 * (1.0 - wx);
            let w01 = wy0 * wx;
            let w10 = wy * (1.0 - wx);
            let w11 = wy * wx;
            for c in 0..3 {
                let o = norm.order[c];
                let v = data[i00 + o] as f32 * w00
                    + data[i01 + o] as f32 * w01
                    + data[i10 + o] as f32 * w10
                    + data[i11 + o] as f32 * w11;
                out[dst_row + c * dst_plane + dx] = v * sc[c] + off[c];
            }
        }
    }
}

pub(crate) fn draw_shortest_center_crop(
    frame: &Rgba,
    rect: Rect,
    size: usize,
    norm: &Norm,
    out: &mut [f32],
    offset: usize,
) {
    let x0 = rect.x.clamp(0, frame.width as i32);
    let y0 = rect.y.clamp(0, frame.height as i32);
    let x1 = rect.right().clamp(0, frame.width as i32);
    let y1 = rect.bottom().clamp(0, frame.height as i32);
    let sw = (x1 - x0).max(1) as f32;
    let sh = (y1 - y0).max(1) as f32;
    let scale = size as f32 / sw.min(sh);
    let scaled_w = (sw * scale).round().max(size as f32);
    let scaled_h = (sh * scale).round().max(size as f32);
    let crop_x = ((scaled_w - size as f32) * 0.5).floor();
    let crop_y = ((scaled_h - size as f32) * 0.5).floor();
    let fw = frame.width as usize;
    let fh = frame.height as usize;
    let data = &frame.data;
    let inv = [1.0 / norm.std[0], 1.0 / norm.std[1], 1.0 / norm.std[2]];
    let sc = [inv[0] / 255.0, inv[1] / 255.0, inv[2] / 255.0];
    let off = [
        -norm.mean[0] * inv[0],
        -norm.mean[1] * inv[1],
        -norm.mean[2] * inv[2],
    ];
    let plane = size * size;
    let sx_scale = sw / scaled_w;
    let sy_scale = sh / scaled_h;
    let gx0 = x0 as usize;
    let gy0 = y0 as usize;
    let mut xs0 = [0usize; 512];
    let mut xs1 = [0usize; 512];
    let mut xw = [0.0f32; 512];
    for dx in 0..size {
        let fx = ((dx as f32 + 0.5 + crop_x) * sx_scale - 0.5).clamp(0.0, sw - 1.0);
        let ix0 = fx.floor() as usize;
        let ix1 = (ix0 + 1).min(sw as usize - 1);
        xs0[dx] = (gx0 + ix0).min(fw - 1);
        xs1[dx] = (gx0 + ix1).min(fw - 1);
        xw[dx] = fx - ix0 as f32;
    }
    for dy in 0..size {
        let fy = ((dy as f32 + 0.5 + crop_y) * sy_scale - 0.5).clamp(0.0, sh - 1.0);
        let iy0 = fy.floor() as usize;
        let iy1 = (iy0 + 1).min(sh as usize - 1);
        let wy = fy - iy0 as f32;
        let row0 = (gy0 + iy0).min(fh - 1) * fw;
        let row1 = (gy0 + iy1).min(fh - 1) * fw;
        let dst_row = offset + dy * size;
        let wy0 = 1.0 - wy;
        for dx in 0..size {
            let i00 = (row0 + xs0[dx]) * 4;
            let i01 = (row0 + xs1[dx]) * 4;
            let i10 = (row1 + xs0[dx]) * 4;
            let i11 = (row1 + xs1[dx]) * 4;
            let wx = xw[dx];
            let w00 = wy0 * (1.0 - wx);
            let w01 = wy0 * wx;
            let w10 = wy * (1.0 - wx);
            let w11 = wy * wx;
            for c in 0..3 {
                let o = norm.order[c];
                let v = data[i00 + o] as f32 * w00
                    + data[i01 + o] as f32 * w01
                    + data[i10 + o] as f32 * w10
                    + data[i11 + o] as f32 * w11;
                out[dst_row + c * plane + dx] = v * sc[c] + off[c];
            }
        }
    }
}
