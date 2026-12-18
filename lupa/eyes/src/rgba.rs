use std::sync::mpsc;

use crate::Rect;

thread_local! {
    static PLANE_POOL: std::cell::RefCell<Option<crate::pool::JobPool>> =
        const { std::cell::RefCell::new(None) };
}

struct PlaneJob {
    data: usize,
    data_len: usize,
    fw: usize,
    fh: usize,
    gy0: usize,
    sh: usize,
    dwc: usize,
    syf: f32,
    xs0: usize,
    xs1: usize,
    xw: usize,
    dst_stride: usize,
    dh: usize,
    plane: usize,
    plane_len: usize,
    o: usize,
    sc: f32,
    off: f32,
    half: bool,
}

impl PlaneJob {
    fn run(self) {
        let data = unsafe { std::slice::from_raw_parts(self.data as *const u8, self.data_len) };
        let xs0 = unsafe { std::slice::from_raw_parts(self.xs0 as *const i32, self.dwc) };
        let xs1 = unsafe { std::slice::from_raw_parts(self.xs1 as *const i32, self.dwc) };
        let xw = unsafe { std::slice::from_raw_parts(self.xw as *const f32, self.dwc) };
        let plane =
            unsafe { std::slice::from_raw_parts_mut(self.plane as *mut f32, self.plane_len) };
        draw_resized_plane(
            data,
            self.fw,
            self.fh,
            self.gy0,
            self.sh,
            self.dwc,
            self.syf,
            xs0,
            xs1,
            xw,
            self.dst_stride,
            self.dh,
            plane,
            self.o,
            self.sc,
            self.off,
            self.half,
        );
    }
}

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

const MAX_RESIZE_W: usize = 2048;

pub(crate) struct ResizeScratch {
    xs0: [i32; MAX_RESIZE_W],
    xs1: [i32; MAX_RESIZE_W],
    xw: [f32; MAX_RESIZE_W],
}

impl ResizeScratch {
    pub(crate) fn new() -> Self {
        Self {
            xs0: [0; MAX_RESIZE_W],
            xs1: [0; MAX_RESIZE_W],
            xw: [0.0; MAX_RESIZE_W],
        }
    }
}

impl Default for ResizeScratch {
    fn default() -> Self {
        Self::new()
    }
}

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
    scratch: &mut ResizeScratch,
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
        if dw == 0 || dh == 0 {
            return;
        }
        let written = (dh - 1) * dst_stride + dw;
        let start1 = dst_base + dst_plane;
        let start2 = start1 + dst_plane;
        let (head, rest) = out.split_at_mut(start1);
        let p0 = &mut head[dst_base..dst_base + written];
        let (mid, tail) = rest.split_at_mut(start2 - start1);
        let p1 = &mut mid[..written];
        let p2 = &mut tail[..written];
        let run = |plane: &mut [f32], channel: usize| {
            draw_copy_plane(
                data,
                fw,
                gx0,
                gy0,
                dw,
                dh,
                dst_stride,
                plane,
                norm.order[channel],
                sc[channel],
                off[channel],
            );
        };
        run(p0, 0);
        run(p1, 1);
        run(p2, 2);
        return;
    }
    let dwc = dw.min(MAX_RESIZE_W);
    if dwc == 0 || dh == 0 {
        return;
    }
    let sxf = sw as f32 / dw as f32;
    for dx in 0..dwc {
        let fx = ((dx as f32 + 0.5) * sxf - 0.5).clamp(0.0, (sw - 1) as f32);
        let ix0 = fx.floor() as usize;
        scratch.xs0[dx] = (gx0 + ix0).min(fw - 1) as i32;
        scratch.xs1[dx] = (gx0 + (ix0 + 1).min(sw - 1)).min(fw - 1) as i32;
        scratch.xw[dx] = fx - ix0 as f32;
    }
    let syf = sh as f32 / dh as f32;
    let written = (dh - 1) * dst_stride + dwc;
    let start1 = dst_base + dst_plane;
    let start2 = start1 + dst_plane;
    let (head, rest) = out.split_at_mut(start1);
    let p0 = &mut head[dst_base..dst_base + written];
    let (mid, tail) = rest.split_at_mut(start2 - start1);
    let p1 = &mut mid[..written];
    let p2 = &mut tail[..written];
    let xs0 = &scratch.xs0[..dwc];
    let xs1 = &scratch.xs1[..dwc];
    let xw = &scratch.xw[..dwc];
    let half = dw == dwc && sw == dw * 2 && sh == dh * 2 && gx0 + sw <= fw && gy0 + sh <= fh;
    let run = |plane: &mut [f32], channel: usize| {
        draw_resized_plane(
            data,
            fw,
            fh,
            gy0,
            sh,
            dwc,
            syf,
            xs0,
            xs1,
            xw,
            dst_stride,
            dh,
            plane,
            norm.order[channel],
            sc[channel],
            off[channel],
            half,
        );
    };
    if dwc * dh >= 100_000 {
        let make_job = |plane: &mut [f32], channel: usize, done: mpsc::Sender<()>| {
            let job = PlaneJob {
                data: data.as_ptr() as usize,
                data_len: data.len(),
                fw,
                fh,
                gy0,
                sh,
                dwc,
                syf,
                xs0: xs0.as_ptr() as usize,
                xs1: xs1.as_ptr() as usize,
                xw: xw.as_ptr() as usize,
                dst_stride,
                dh,
                plane: plane.as_mut_ptr() as usize,
                plane_len: plane.len(),
                o: norm.order[channel],
                sc: sc[channel],
                off: off[channel],
                half,
            };
            Box::new(move || {
                job.run();
                let _ = done.send(());
            }) as crate::pool::Job
        };
        let (tx1, rx1) = mpsc::channel();
        let (tx2, rx2) = mpsc::channel();
        let job1 = make_job(p1, 1, tx1);
        let job2 = make_job(p2, 2, tx2);
        let mut inline = Vec::new();
        crate::pool::with_thread_local(&PLANE_POOL, 2, "eyes-resize", |pool| {
            if let Err(job) = pool.submit(job1) {
                inline.push(job);
            }
            if let Err(job) = pool.submit(job2) {
                inline.push(job);
            }
        });
        run(p0, 0);
        for job in inline {
            job();
        }
        let _ = rx1.recv();
        let _ = rx2.recv();
    } else {
        run(p0, 0);
        run(p1, 1);
        run(p2, 2);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_copy_plane(
    data: &[u8],
    fw: usize,
    gx0: usize,
    gy0: usize,
    dw: usize,
    dh: usize,
    dst_stride: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        unsafe {
            draw_copy_plane_avx2(data, fw, gx0, gy0, dw, dh, dst_stride, plane, o, sc, off);
        }
        return;
    }
    draw_copy_plane_scalar(data, fw, gx0, gy0, dw, dh, dst_stride, plane, o, sc, off);
}

#[allow(clippy::too_many_arguments)]
fn draw_copy_plane_scalar(
    data: &[u8],
    fw: usize,
    gx0: usize,
    gy0: usize,
    dw: usize,
    dh: usize,
    dst_stride: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
) {
    for dy in 0..dh {
        let src_row = (gy0 + dy) * fw + gx0;
        let dst_row = dy * dst_stride;
        for dx in 0..dw {
            let i = (src_row + dx) * 4;
            plane[dst_row + dx] = data[i + o] as f32 * sc + off;
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn draw_copy_plane_avx2(
    data: &[u8],
    fw: usize,
    gx0: usize,
    gy0: usize,
    dw: usize,
    dh: usize,
    dst_stride: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
) {
    use std::arch::x86_64::*;
    unsafe {
        let base = data.as_ptr() as *const i32;
        let mask = _mm256_set1_epi32(255);
        let shift = _mm256_set1_epi32((o * 8) as i32);
        let scv = _mm256_set1_ps(sc);
        let offv = _mm256_set1_ps(off);
        for dy in 0..dh {
            let src_row = (gy0 + dy) * fw + gx0;
            let dst_row = dy * dst_stride;
            let mut dx = 0;
            while dx + 8 <= dw {
                let base_byte = (src_row + dx) * 4;
                let mut idx = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
                idx = _mm256_slli_epi32::<2>(idx);
                idx = _mm256_add_epi32(idx, _mm256_set1_epi32(base_byte as i32));
                let raw = _mm256_i32gather_epi32::<1>(base, idx);
                let shifted = _mm256_srlv_epi32(raw, shift);
                let bytes = _mm256_and_si256(shifted, mask);
                let vals = _mm256_cvtepi32_ps(bytes);
                let v = _mm256_add_ps(_mm256_mul_ps(vals, scv), offv);
                _mm256_storeu_ps(plane.as_mut_ptr().add(dst_row + dx), v);
                dx += 8;
            }
            while dx < dw {
                let i = (src_row + dx) * 4;
                plane[dst_row + dx] = data[i + o] as f32 * sc + off;
                dx += 1;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_resized_plane(
    data: &[u8],
    fw: usize,
    fh: usize,
    gy0: usize,
    sh: usize,
    dwc: usize,
    syf: f32,
    xs0: &[i32],
    xs1: &[i32],
    xw: &[f32],
    dst_stride: usize,
    dh: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
    half: bool,
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        unsafe {
            if half {
                draw_resized_plane_avx2_half(
                    data, fw, gy0, dwc, dst_stride, dh, plane, o, sc, off, xs0, xs1, xw,
                );
            } else {
                draw_resized_plane_avx2(
                    data, fw, fh, gy0, sh, dwc, syf, xs0, xs1, xw, dst_stride, dh, plane, o, sc,
                    off,
                );
            }
        }
        return;
    }
    let _ = half;
    draw_resized_plane_scalar(
        data, fw, fh, gy0, sh, dwc, syf, xs0, xs1, xw, dst_stride, dh, plane, o, sc, off,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_resized_plane_scalar(
    data: &[u8],
    fw: usize,
    fh: usize,
    gy0: usize,
    sh: usize,
    dwc: usize,
    syf: f32,
    xs0: &[i32],
    xs1: &[i32],
    xw: &[f32],
    dst_stride: usize,
    dh: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
) {
    for dy in 0..dh {
        let fy = ((dy as f32 + 0.5) * syf - 0.5).clamp(0.0, (sh - 1) as f32);
        let iy0 = fy.floor() as usize;
        let wy = fy - iy0 as f32;
        let row0 = (gy0 + iy0).min(fh - 1) * fw;
        let row1 = (gy0 + (iy0 + 1).min(sh - 1)).min(fh - 1) * fw;
        let dst_row = dy * dst_stride;
        let wy0 = 1.0 - wy;
        for dx in 0..dwc {
            let gxa = xs0[dx] as usize;
            let gxb = xs1[dx] as usize;
            let wx = xw[dx];
            let i00 = (row0 + gxa) * 4;
            let i01 = (row0 + gxb) * 4;
            let i10 = (row1 + gxa) * 4;
            let i11 = (row1 + gxb) * 4;
            let w00 = wy0 * (1.0 - wx);
            let w01 = wy0 * wx;
            let w10 = wy * (1.0 - wx);
            let w11 = wy * wx;
            let v = data[i00 + o] as f32 * w00
                + data[i01 + o] as f32 * w01
                + data[i10 + o] as f32 * w10
                + data[i11 + o] as f32 * w11;
            plane[dst_row + dx] = v * sc + off;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
#[target_feature(enable = "avx2")]
unsafe fn draw_resized_plane_avx2(
    data: &[u8],
    fw: usize,
    fh: usize,
    gy0: usize,
    sh: usize,
    dwc: usize,
    syf: f32,
    xs0: &[i32],
    xs1: &[i32],
    xw: &[f32],
    dst_stride: usize,
    dh: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
) {
    use std::arch::x86_64::*;
    unsafe {
        let base = data.as_ptr() as *const i32;
        let mask = _mm256_set1_epi32(255);
        let shift = _mm256_set1_epi32((o * 8) as i32);
        let one = _mm256_set1_ps(1.0);
        let scv = _mm256_set1_ps(sc);
        let offv = _mm256_set1_ps(off);
        for dy in 0..dh {
            let fy = ((dy as f32 + 0.5) * syf - 0.5).clamp(0.0, (sh - 1) as f32);
            let iy0 = fy.floor() as usize;
            let wy = fy - iy0 as f32;
            let row0 = (gy0 + iy0).min(fh - 1) * fw;
            let row1 = (gy0 + (iy0 + 1).min(sh - 1)).min(fh - 1) * fw;
            let dst_row = dy * dst_stride;
            let wy0 = 1.0 - wy;
            let wyv = _mm256_set1_ps(wy);
            let wy0v = _mm256_set1_ps(wy0);
            let row0_byte = row0 as i32 * 4;
            let row1_byte = row1 as i32 * 4;
            let mut dx = 0;
            while dx + 8 <= dwc {
                let x0 = _mm256_loadu_si256(xs0.as_ptr().add(dx) as *const __m256i);
                let x1 = _mm256_loadu_si256(xs1.as_ptr().add(dx) as *const __m256i);
                let x0b = _mm256_slli_epi32::<2>(x0);
                let x1b = _mm256_slli_epi32::<2>(x1);
                let i00 = _mm256_add_epi32(x0b, _mm256_set1_epi32(row0_byte));
                let i01 = _mm256_add_epi32(x1b, _mm256_set1_epi32(row0_byte));
                let i10 = _mm256_add_epi32(x0b, _mm256_set1_epi32(row1_byte));
                let i11 = _mm256_add_epi32(x1b, _mm256_set1_epi32(row1_byte));
                let a00 = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(_mm256_i32gather_epi32::<1>(base, i00), shift),
                    mask,
                ));
                let a01 = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(_mm256_i32gather_epi32::<1>(base, i01), shift),
                    mask,
                ));
                let a10 = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(_mm256_i32gather_epi32::<1>(base, i10), shift),
                    mask,
                ));
                let a11 = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(_mm256_i32gather_epi32::<1>(base, i11), shift),
                    mask,
                ));
                let wx = _mm256_loadu_ps(xw.as_ptr().add(dx));
                let owx = _mm256_sub_ps(one, wx);
                let w00 = _mm256_mul_ps(wy0v, owx);
                let w01 = _mm256_mul_ps(wy0v, wx);
                let w10 = _mm256_mul_ps(wyv, owx);
                let w11 = _mm256_mul_ps(wyv, wx);
                let v = _mm256_add_ps(
                    _mm256_add_ps(
                        _mm256_add_ps(
                            _mm256_mul_ps(a00, w00),
                            _mm256_mul_ps(a01, w01),
                        ),
                        _mm256_mul_ps(a10, w10),
                    ),
                    _mm256_mul_ps(a11, w11),
                );
                let out = _mm256_add_ps(_mm256_mul_ps(v, scv), offv);
                _mm256_storeu_ps(plane.as_mut_ptr().add(dst_row + dx), out);
                dx += 8;
            }
            while dx < dwc {
                let gxa = xs0[dx] as usize;
                let gxb = xs1[dx] as usize;
                let wx = xw[dx];
                let i00 = (row0 + gxa) * 4;
                let i01 = (row0 + gxb) * 4;
                let i10 = (row1 + gxa) * 4;
                let i11 = (row1 + gxb) * 4;
                let w00 = wy0 * (1.0 - wx);
                let w01 = wy0 * wx;
                let w10 = wy * (1.0 - wx);
                let w11 = wy * wx;
                let v = data[i00 + o] as f32 * w00
                    + data[i01 + o] as f32 * w01
                    + data[i10 + o] as f32 * w10
                    + data[i11 + o] as f32 * w11;
                plane[dst_row + dx] = v * sc + off;
                dx += 1;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
#[target_feature(enable = "avx2")]
unsafe fn draw_resized_plane_avx2_half(
    data: &[u8],
    fw: usize,
    gy0: usize,
    dwc: usize,
    dst_stride: usize,
    dh: usize,
    plane: &mut [f32],
    o: usize,
    sc: f32,
    off: f32,
    xs0: &[i32],
    xs1: &[i32],
    xw: &[f32],
) {
    use std::arch::x86_64::*;
    unsafe {
        let base = data.as_ptr() as *const i32;
        let mask = _mm256_set1_epi32(255);
        let shift = _mm256_set1_epi32((o * 8) as i32);
        let scv = _mm256_set1_ps(sc);
        let offv = _mm256_set1_ps(off);
        let quarter = _mm256_set1_ps(0.25);
        let even_idx = _mm256_setr_epi32(0, 2, 4, 6, 0, 2, 4, 6);
        let odd_idx = _mm256_setr_epi32(1, 3, 5, 7, 1, 3, 5, 7);
        for dy in 0..dh {
            let row0 = (gy0 + dy * 2) * fw;
            let row1 = row0 + fw;
            let dst_row = dy * dst_stride;
            let mut dx = 0;
            while dx + 8 <= dwc {
                let src_x = *xs0.get_unchecked(dx) as usize;
                let r0a = _mm256_loadu_si256(base.add(row0 + src_x) as *const __m256i);
                let r0b = _mm256_loadu_si256(base.add(row0 + src_x + 8) as *const __m256i);
                let r1a = _mm256_loadu_si256(base.add(row1 + src_x) as *const __m256i);
                let r1b = _mm256_loadu_si256(base.add(row1 + src_x + 8) as *const __m256i);
                let c0a = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(r0a, shift),
                    mask,
                ));
                let c0b = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(r0b, shift),
                    mask,
                ));
                let c1a = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(r1a, shift),
                    mask,
                ));
                let c1b = _mm256_cvtepi32_ps(_mm256_and_si256(
                    _mm256_srlv_epi32(r1b, shift),
                    mask,
                ));
                let a00 = _mm256_blend_ps::<0xF0>(
                    _mm256_permutevar8x32_ps(c0a, even_idx),
                    _mm256_permutevar8x32_ps(c0b, even_idx),
                );
                let a01 = _mm256_blend_ps::<0xF0>(
                    _mm256_permutevar8x32_ps(c0a, odd_idx),
                    _mm256_permutevar8x32_ps(c0b, odd_idx),
                );
                let a10 = _mm256_blend_ps::<0xF0>(
                    _mm256_permutevar8x32_ps(c1a, even_idx),
                    _mm256_permutevar8x32_ps(c1b, even_idx),
                );
                let a11 = _mm256_blend_ps::<0xF0>(
                    _mm256_permutevar8x32_ps(c1a, odd_idx),
                    _mm256_permutevar8x32_ps(c1b, odd_idx),
                );
                let v = _mm256_add_ps(
                    _mm256_add_ps(
                        _mm256_add_ps(
                            _mm256_mul_ps(a00, quarter),
                            _mm256_mul_ps(a01, quarter),
                        ),
                        _mm256_mul_ps(a10, quarter),
                    ),
                    _mm256_mul_ps(a11, quarter),
                );
                let out = _mm256_add_ps(_mm256_mul_ps(v, scv), offv);
                _mm256_storeu_ps(plane.as_mut_ptr().add(dst_row + dx), out);
                dx += 8;
            }
            while dx < dwc {
                let gxa = *xs0.get_unchecked(dx) as usize;
                let gxb = *xs1.get_unchecked(dx) as usize;
                let wx = *xw.get_unchecked(dx);
                let i00 = (row0 + gxa) * 4;
                let i01 = (row0 + gxb) * 4;
                let i10 = (row1 + gxa) * 4;
                let i11 = (row1 + gxb) * 4;
                let w00 = 0.5 * (1.0 - wx);
                let w01 = 0.5 * wx;
                let w10 = 0.5 * (1.0 - wx);
                let w11 = 0.5 * wx;
                let v = data[i00 + o] as f32 * w00
                    + data[i01 + o] as f32 * w01
                    + data[i10 + o] as f32 * w10
                    + data[i11 + o] as f32 * w11;
                plane[dst_row + dx] = v * sc + off;
                dx += 1;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: usize, h: usize) -> Rgba {
        let mut state = 123456789u32;
        let mut data = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h * 4 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            data.push((state >> 24) as u8);
        }
        Rgba::new(w as u32, h as u32, data)
    }

    #[allow(clippy::too_many_arguments)]
    fn reference(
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
        let mut xs0 = [0usize; 2048];
        let mut xs1 = [0usize; 2048];
        let mut xw = [0.0f32; 2048];
        let dwc = dw.min(2048);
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

    #[allow(clippy::too_many_arguments)]
    fn assert_bitwise_same(
        frame: &Rgba,
        rect: Rect,
        dw: usize,
        dh: usize,
        dst_stride: usize,
        dst_plane: usize,
        dst_base: usize,
        norm: &Norm,
    ) {
        let mut actual = vec![f32::NAN; dst_plane * 3];
        let mut expected = vec![f32::NAN; dst_plane * 3];
        let mut scratch = ResizeScratch::new();
        draw_resized(
            frame,
            rect,
            dw,
            dh,
            dst_stride,
            dst_plane,
            dst_base,
            norm,
            &mut actual,
            &mut scratch,
        );
        reference(
            frame,
            rect,
            dw,
            dh,
            dst_stride,
            dst_plane,
            dst_base,
            norm,
            &mut expected,
        );
        for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(a.to_bits(), e.to_bits(), "offset {i}: {a} != {e}");
        }
    }

    #[test]
    fn half_resize_matches_scalar_bitwise() {
        let img = frame(96, 64);
        assert_bitwise_same(
            &img,
            Rect::new(0, 0, 96, 64),
            48,
            32,
            50,
            50 * 32,
            0,
            &BGR_IMAGENET,
        );
        let img = frame(91, 65);
        assert_bitwise_same(
            &img,
            Rect::new(1, 2, 90, 60),
            45,
            30,
            47,
            47 * 30,
            0,
            &BGR_IMAGENET,
        );
        let img = frame(80, 40);
        assert_bitwise_same(
            &img,
            Rect::new(0, 0, 80, 40),
            40,
            20,
            40,
            40 * 20,
            0,
            &RGB_UNIT,
        );
    }

    #[test]
    fn resize_matches_scalar_bitwise() {
        let img = frame(47, 29);
        assert_bitwise_same(
            &img,
            Rect::new(5, 3, 23, 13),
            31,
            17,
            37,
            37 * 20,
            37 * 2,
            &BGR_IMAGENET,
        );
        assert_bitwise_same(
            &img,
            Rect::new(2, 1, 30, 12),
            30,
            12,
            30,
            30 * 12,
            0,
            &RGB_UNIT,
        );
        assert_bitwise_same(
            &img,
            Rect::new(0, 0, 47, 29),
            16,
            48,
            24,
            24 * 48,
            0,
            &BGR_HALF,
        );
        assert_bitwise_same(
            &img,
            Rect::new(1, 1, 9, 7),
            64,
            48,
            72,
            72 * 48,
            0,
            &BGR_HALF,
        );
    }
}
