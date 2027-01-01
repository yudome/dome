use std::{ptr, slice};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_png::PngDecoder;

const MAX_DIM: usize = 16384;

unsafe fn allocate(size: usize) -> *mut u8 {
    unsafe { libc::malloc(size) as *mut u8 }
}

unsafe fn release(ptr: *mut u8) {
    unsafe { libc::free(ptr as *mut libc::c_void) };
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

#[cfg(test)]
mod tests {
    use super::*;
    use zune_core::bit_depth::BitDepth;
    use zune_core::options::EncoderOptions;
    use zune_png::PngEncoder;

    fn decode(png: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
        let (mut out, mut w, mut h) = (ptr::null_mut(), 0, 0);
        if unsafe { dome_png_decode(png.as_ptr(), png.len(), &mut out, &mut w, &mut h) } != 0 {
            return None;
        }
        let len = w as usize * h as usize * 4;
        let pixels = unsafe { slice::from_raw_parts(out, len) }.to_vec();
        unsafe { release(out) };
        Some((w as usize, h as usize, pixels))
    }

    fn encode(pixels: &[u8], w: usize, h: usize, space: ColorSpace) -> Vec<u8> {
        let options = EncoderOptions::new(w, h, space, BitDepth::Eight);
        let mut png = Vec::new();
        PngEncoder::new(pixels, options).encode(&mut png).unwrap();
        png
    }

    #[test]
    fn rgba_rgb_luma_and_luma_alpha_become_rgba() {
        let rgba = [1, 2, 3, 4, 250, 251, 252, 253];
        assert_eq!(decode(&encode(&rgba, 2, 1, ColorSpace::RGBA)).unwrap(), (2, 1, rgba.to_vec()));
        let rgb = [1, 2, 3, 250, 251, 252];
        assert_eq!(decode(&encode(&rgb, 2, 1, ColorSpace::RGB)).unwrap(), (2, 1, vec![1, 2, 3, 255, 250, 251, 252, 255]));
        let luma = [10, 200];
        assert_eq!(decode(&encode(&luma, 2, 1, ColorSpace::Luma)).unwrap(), (2, 1, vec![10, 10, 10, 255, 200, 200, 200, 255]));
        let luma_a = [10, 20, 200, 100];
        assert_eq!(decode(&encode(&luma_a, 2, 1, ColorSpace::LumaA)).unwrap(), (2, 1, vec![10, 10, 10, 20, 200, 200, 200, 100]));
    }

    #[test]
    fn palette_alpha_and_sixteen_bit_samples_keep_their_colour() {
        let palette = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
            0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x08, 0x03, 0x00, 0x00, 0x00, 0xc3, 0xfc, 0x8f,
            0xb8, 0x00, 0x00, 0x00, 0x06, 0x50, 0x4c, 0x54, 0x45, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0x6c,
            0xa1, 0xfd, 0x8e, 0x00, 0x00, 0x00, 0x02, 0x74, 0x52, 0x4e, 0x53, 0xff, 0x80, 0x08, 0x0f, 0xb3,
            0x6a, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x04, 0x00,
            0x00, 0x04, 0x00, 0x02, 0xbf, 0x7a, 0x3f, 0x4a, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
            0xae, 0x42, 0x60, 0x82,
        ];
        assert_eq!(decode(&palette).unwrap(), (2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128]));
        let rgb16 = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
            0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x10, 0x02, 0x00, 0x00, 0x00, 0x2b, 0xd0, 0x34,
            0x9e, 0x00, 0x00, 0x00, 0x15, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x10, 0x32, 0x09, 0xab,
            0x98, 0xb5, 0xe7, 0xff, 0x7f, 0x06, 0x86, 0x06, 0x06, 0x00, 0x20, 0x9e, 0x04, 0xe9, 0x5a, 0x4f,
            0xd4, 0x79, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        assert_eq!(decode(&rgb16).unwrap(), (2, 1, vec![0x12, 0x56, 0x9a, 255, 0xff, 0x00, 0x80, 255]));
        assert!(decode(&rgb16[..30]).is_none());
    }
}
