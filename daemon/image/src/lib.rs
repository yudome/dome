use std::ptr;
use std::slice;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::{DecoderOptions, JpegScale};
use zune_jpeg::JpegDecoder;
use zune_png::PngDecoder;

const MAX_DIM: usize = 16384;

unsafe fn allocate(size: usize) -> *mut u8 {
    unsafe { libc::malloc(size) as *mut u8 }
}

unsafe fn release(ptr: *mut u8) {
    unsafe { libc::free(ptr as *mut libc::c_void) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_image_free(ptr: *mut u8) {
    if !ptr.is_null() {
        unsafe { release(ptr) };
    }
}

fn channels(space: ColorSpace) -> Option<usize> {
    match space {
        ColorSpace::RGBA => Some(4),
        ColorSpace::RGB => Some(3),
        ColorSpace::LumaA => Some(2),
        ColorSpace::Luma => Some(1),
        _ => None,
    }
}

unsafe fn expand(raw: &[u8], space: ColorSpace, pixels: usize, dst: *mut u8) -> bool {
    match space {
        ColorSpace::RGBA => {
            unsafe { ptr::copy_nonoverlapping(raw.as_ptr(), dst, pixels * 4) };
            true
        }
        ColorSpace::RGB => {
            let out = unsafe { slice::from_raw_parts_mut(dst, pixels * 4) };
            for (src, dst) in raw.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
                dst[0] = src[0];
                dst[1] = src[1];
                dst[2] = src[2];
                dst[3] = 255;
            }
            true
        }
        ColorSpace::LumaA => {
            let out = unsafe { slice::from_raw_parts_mut(dst, pixels * 4) };
            for (src, dst) in raw.chunks_exact(2).zip(out.chunks_exact_mut(4)) {
                dst[0] = src[0];
                dst[1] = src[0];
                dst[2] = src[0];
                dst[3] = src[1];
            }
            true
        }
        ColorSpace::Luma => {
            let out = unsafe { slice::from_raw_parts_mut(dst, pixels * 4) };
            for (src, dst) in raw.iter().zip(out.chunks_exact_mut(4)) {
                dst[0] = *src;
                dst[1] = *src;
                dst[2] = *src;
                dst[3] = 255;
            }
            true
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_png_decode(data: *const u8, len: usize, out: *mut *mut u8, out_w: *mut i32, out_h: *mut i32) -> i32 {
    if data.is_null() || out.is_null() || out_w.is_null() || out_h.is_null() {
        return -1;
    }
    unsafe {
        *out = ptr::null_mut();
        *out_w = 0;
        *out_h = 0;
    }
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let options = DecoderOptions::default()
        .png_set_strip_to_8bit(true)
        .png_set_add_alpha_channel(true)
        .png_set_confirm_crc(false)
        .set_max_width(MAX_DIM)
        .set_max_height(MAX_DIM);
    let mut decoder = PngDecoder::new_with_options(ZCursor::new(bytes), options);
    if decoder.decode_headers().is_err() {
        return -1;
    }
    let Some((w, h)) = decoder.dimensions() else { return -1 };
    let Some(space) = decoder.colorspace() else { return -1 };
    let Some(c) = channels(space) else { return -1 };
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        return -1;
    }
    let Some(pixels) = w.checked_mul(h) else { return -1 };
    let Some(size) = pixels.checked_mul(4) else { return -1 };
    let dst = unsafe { allocate(size) };
    if dst.is_null() {
        return -1;
    }
    let ok = if space == ColorSpace::RGBA && decoder.output_buffer_size() == Some(size) {
        let out_slice = unsafe { slice::from_raw_parts_mut(dst, size) };
        decoder.decode_into(out_slice).is_ok()
    } else {
        decoder.decode_raw().is_ok_and(|raw| raw.len() >= pixels * c && unsafe { expand(&raw, space, pixels, dst) })
    };
    if !ok {
        unsafe { release(dst) };
        return -1;
    }
    unsafe {
        *out = dst;
        *out_w = w as i32;
        *out_h = h as i32;
    }
    0
}

fn jpeg_scale(w: usize, h: usize, want_w: usize, want_h: usize) -> usize {
    let mut best = 1;
    for d in [2usize, 4, 8] {
        if w.div_ceil(d) >= want_w && h.div_ceil(d) >= want_h {
            best = d;
        }
    }
    best
}

#[unsafe(no_mangle)]
pub extern "C" fn dome_jpeg_scale(w: i32, h: i32, want_w: i32, want_h: i32) -> i32 {
    if w <= 0 || h <= 0 || want_w <= 0 || want_h <= 0 {
        return 1;
    }
    jpeg_scale(w as usize, h as usize, want_w as usize, want_h as usize) as i32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_jpeg_decode(data: *const u8, len: usize, want_w: i32, want_h: i32, out: *mut *mut u8, out_w: *mut i32, out_h: *mut i32) -> i32 {
    if data.is_null() || out.is_null() || out_w.is_null() || out_h.is_null() {
        return -1;
    }
    unsafe {
        *out = ptr::null_mut();
        *out_w = 0;
        *out_h = 0;
    }
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let mut decoder = JpegDecoder::new(ZCursor::new(bytes));
    if decoder.decode_headers().is_err() {
        return -1;
    }
    let Some((w, h)) = decoder.dimensions() else { return -1 };
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        return -1;
    }
    let d = if want_w > 0 && want_h > 0 { jpeg_scale(w, h, want_w as usize, want_h as usize) } else { 1 };
    let mut options = DecoderOptions::default()
        .set_max_width(MAX_DIM)
        .set_max_height(MAX_DIM)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    if let Some(scale) = match d {
        2 => Some(JpegScale::Half),
        4 => Some(JpegScale::Quarter),
        8 => Some(JpegScale::Eighth),
        _ => None,
    } {
        options = options.jpeg_set_scale(scale);
    }
    decoder.set_options(options);
    let Some((ow, oh)) = decoder.output_dimensions() else { return -1 };
    if ow == 0 || oh == 0 || ow > MAX_DIM || oh > MAX_DIM {
        return -1;
    }
    let Some(pixels) = ow.checked_mul(oh) else { return -1 };
    let Some(size) = pixels.checked_mul(4) else { return -1 };
    let dst = unsafe { allocate(size) };
    if dst.is_null() {
        return -1;
    }
    let out_slice = unsafe { slice::from_raw_parts_mut(dst, size) };
    if decoder.decode_into(out_slice).is_err() {
        unsafe { release(dst) };
        return -1;
    }
    unsafe {
        *out = dst;
        *out_w = ow as i32;
        *out_h = oh as i32;
    }
    0
}

fn resize_rgba(src: &[u8], sw: usize, sh: usize, dst: &mut [u8], dw: usize, dh: usize, crop: Option<(usize, usize, usize, usize)>) -> bool {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return false;
    }
    let Some(src_len) = sw.checked_mul(sh).and_then(|p| p.checked_mul(4)) else { return false };
    let Some(dst_len) = dw.checked_mul(dh).and_then(|p| p.checked_mul(4)) else { return false };
    if src.len() < src_len || dst.len() < dst_len {
        return false;
    }
    let (left, top, cw, ch) = crop.unwrap_or((0, 0, sw, sh));
    if cw == 0 || ch == 0 || left.checked_add(cw).is_none_or(|x| x > sw) || top.checked_add(ch).is_none_or(|x| x > sh) {
        return false;
    }
    if cw == dw && ch == dh {
        let row_bytes = dw * 4;
        for y in 0..dh {
            let si = ((top + y) * sw + left) * 4;
            let di = y * row_bytes;
            dst[di..di + row_bytes].copy_from_slice(&src[si..si + row_bytes]);
        }
        return true;
    }
    let Ok(src_img) = ImageRef::new(sw as u32, sh as u32, &src[..src_len], PixelType::U8x4) else { return false };
    let Ok(mut dst_img) = Image::from_slice_u8(dw as u32, dh as u32, &mut dst[..dst_len], PixelType::U8x4) else { return false };
    let filter = if cw > dw || ch > dh { FilterType::Hamming } else { FilterType::Bilinear };
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(filter))
        .use_alpha(false)
        .crop(left as f64, top as f64, cw as f64, ch as f64);
    let mut resizer = Resizer::new();
    resizer.resize(&src_img, &mut dst_img, &options).is_ok()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_cover_scale(src: *const u8, sw: i32, sh: i32, dw: i32, dh: i32, dst: *mut u8) -> i32 {
    if src.is_null() || dst.is_null() || sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
        return -1;
    }
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    let Some(src_len) = sw.checked_mul(sh).and_then(|p| p.checked_mul(4)) else { return -1 };
    let Some(dst_len) = dw.checked_mul(dh).and_then(|p| p.checked_mul(4)) else { return -1 };
    let s = (dw as f64 / sw as f64).max(dh as f64 / sh as f64);
    let cw = ((dw as f64 / s) + 0.5).min(sw as f64).max(1.0).floor() as usize;
    let ch = ((dh as f64 / s) + 0.5).min(sh as f64).max(1.0).floor() as usize;
    if cw == 0 || ch == 0 || cw > sw || ch > sh {
        return -1;
    }
    let left = (sw - cw) / 2;
    let top = (sh - ch) / 2;
    let src = unsafe { slice::from_raw_parts(src, src_len) };
    let dst = unsafe { slice::from_raw_parts_mut(dst, dst_len) };
    if resize_rgba(src, sw, sh, dst, dw, dh, Some((left, top, cw, ch))) { 0 } else { -1 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_resize_rgba(src: *const u8, sw: i32, sh: i32, dst: *mut u8, dw: i32, dh: i32) -> i32 {
    if src.is_null() || dst.is_null() || sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
        return -1;
    }
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    let Some(src_len) = sw.checked_mul(sh).and_then(|p| p.checked_mul(4)) else { return -1 };
    let Some(dst_len) = dw.checked_mul(dh).and_then(|p| p.checked_mul(4)) else { return -1 };
    let src = unsafe { slice::from_raw_parts(src, src_len) };
    let dst = unsafe { slice::from_raw_parts_mut(dst, dst_len) };
    if resize_rgba(src, sw, sh, dst, dw, dh, None) { 0 } else { -1 }
}

#[repr(C)]
pub struct DomeTag {
    key: *const u8,
    key_len: usize,
    value: *const u8,
    value_len: usize,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_png_encode(
    data: *const u8,
    data_len: usize,
    width: usize,
    height: usize,
    stride: usize,
    channels: usize,
    tags: *const DomeTag,
    tag_count: usize,
    out: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if out.is_null() || out_len.is_null() {
        return -1;
    }
    unsafe {
        *out = ptr::null_mut();
        *out_len = 0;
    }
    if data.is_null() || width == 0 || height == 0 || channels < 3 || channels > 4 || width > u32::MAX as usize || height > u32::MAX as usize {
        return -1;
    }
    if tag_count > 0 && tags.is_null() {
        return -1;
    }
    let Some(row) = width.checked_mul(channels) else { return -1 };
    if stride < row {
        return -1;
    }
    let Some(last) = stride.checked_mul(height - 1).and_then(|v| v.checked_add(row)) else { return -1 };
    if data_len < last {
        return -1;
    }
    let Some(pixel_len) = row.checked_mul(height) else { return -1 };
    let bytes = unsafe { slice::from_raw_parts(data, data_len) };
    let packed = if stride == row {
        None
    } else {
        let mut v = Vec::with_capacity(pixel_len);
        for y in 0..height {
            let start = y * stride;
            v.extend_from_slice(&bytes[start..start + row]);
        }
        Some(v)
    };
    let pixels = match &packed {
        Some(v) => v.as_slice(),
        None => &bytes[..pixel_len],
    };
    let mut encoded = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut encoded, width as u32, height as u32);
        encoder.set_color(if channels == 4 { png::ColorType::Rgba } else { png::ColorType::Rgb });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        for index in 0..tag_count {
            let tag = unsafe { &*tags.add(index) };
            if tag.key.is_null() || tag.value.is_null() {
                return -1;
            }
            let key_bytes = unsafe { slice::from_raw_parts(tag.key, tag.key_len) };
            let value_bytes = unsafe { slice::from_raw_parts(tag.value, tag.value_len) };
            let Ok(key) = std::str::from_utf8(key_bytes) else { return -1 };
            let Ok(value) = std::str::from_utf8(value_bytes) else { return -1 };
            if encoder.add_text_chunk(key.to_owned(), value.to_owned()).is_err() {
                return -1;
            }
        }
        let Ok(mut writer) = encoder.write_header() else { return -1 };
        if writer.write_image_data(pixels).is_err() {
            return -1;
        }
        if writer.finish().is_err() {
            return -1;
        }
    }
    let len = encoded.len();
    if len == 0 {
        return -1;
    }
    let dst = unsafe { allocate(len) };
    if dst.is_null() {
        return -1;
    }
    unsafe {
        ptr::copy_nonoverlapping(encoded.as_ptr(), dst, len);
        *out = dst;
        *out_len = len;
    }
    0
}

#[cfg(test)]
mod tests;
