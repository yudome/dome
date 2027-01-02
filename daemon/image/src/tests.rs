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

fn encode_png(data: &[u8], w: usize, h: usize, stride: usize, channels: usize, tags: &[(&[u8], &[u8])]) -> Option<Vec<u8>> {
    let tags: Vec<DomeTag> = tags
        .iter()
        .map(|(key, value)| DomeTag { key: key.as_ptr(), key_len: key.len(), value: value.as_ptr(), value_len: value.len() })
        .collect();
    let (mut out, mut len) = (ptr::null_mut(), 0usize);
    let rc = unsafe {
        dome_png_encode(
            data.as_ptr(),
            data.len(),
            w,
            h,
            stride,
            channels,
            if tags.is_empty() { ptr::null() } else { tags.as_ptr() },
            tags.len(),
            &mut out,
            &mut len,
        )
    };
    if rc != 0 {
        return None;
    }
    let bytes = unsafe { slice::from_raw_parts(out, len) }.to_vec();
    unsafe { dome_image_free(out) };
    Some(bytes)
}

fn has_text(body: &[u8], key: &[u8], value: &[u8]) -> bool {
    let mut needle = Vec::with_capacity(key.len() + 1 + value.len());
    needle.extend_from_slice(key);
    needle.push(0);
    needle.extend_from_slice(value);
    body.windows(needle.len()).any(|window| window == needle)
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

#[test]
fn cover_scale_crops_centered_rows_without_resampling_when_sizes_match() {
    let pixels: Vec<u8> = (0..8u8).flat_map(|index| [index * 10, index * 10 + 1, index * 10 + 2, index * 10 + 3]).collect();
    let mut dst = vec![0u8; 2 * 2 * 4];
    assert_eq!(unsafe { dome_cover_scale(pixels.as_ptr(), 4, 2, 2, 2, dst.as_mut_ptr()) }, 0);
    let mut expected = Vec::new();
    for index in [1usize, 2, 5, 6] {
        expected.extend_from_slice(&pixels[index * 4..index * 4 + 4]);
    }
    assert_eq!(dst, expected);
}

#[test]
fn cover_scale_and_fit_scale_preserve_solid_colour_down_and_up() {
    let solid = [10u8, 20, 30, 200];
    let src: Vec<u8> = solid.iter().copied().cycle().take(8 * 8 * 4).collect();
    for (w, h, cover) in [(2usize, 2usize, true), (16, 16, true), (4, 4, false), (16, 12, false)] {
        let mut dst = vec![0u8; w * h * 4];
        let rc = if cover {
            unsafe { dome_cover_scale(src.as_ptr(), 8, 8, w as i32, h as i32, dst.as_mut_ptr()) }
        } else {
            unsafe { dome_resize_rgba(src.as_ptr(), 8, 8, dst.as_mut_ptr(), w as i32, h as i32) }
        };
        assert_eq!(rc, 0);
        for pixel in dst.chunks_exact(4) {
            for (got, want) in pixel.iter().zip(solid) {
                assert!(got.abs_diff(want) <= 2);
            }
        }
    }
    let mut dst = vec![0u8; 4];
    assert_eq!(unsafe { dome_cover_scale(ptr::null(), 8, 8, 1, 1, dst.as_mut_ptr()) }, -1);
    assert_eq!(unsafe { dome_cover_scale(src.as_ptr(), 0, 8, 1, 1, dst.as_mut_ptr()) }, -1);
    assert_eq!(unsafe { dome_resize_rgba(ptr::null(), 8, 8, dst.as_mut_ptr(), 1, 1) }, -1);
}

#[test]
fn png_encode_round_trips_rgba_tags_and_rgb_rows_with_stride() {
    let pixels = [1u8, 2, 3, 4, 250, 251, 252, 253];
    let png = encode_png(&pixels, 2, 1, 8, 4, &[(b"Thumb::URI", b"file:///a"), (b"Thumb::MTime", b"7")]).unwrap();
    assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]));
    assert!(has_text(&png, b"Thumb::URI", b"file:///a"));
    assert!(has_text(&png, b"Thumb::MTime", b"7"));
    assert_eq!(decode(&png).unwrap(), (2, 1, pixels.to_vec()));

    let rgb = [1u8, 2, 3, 4, 5, 6, 99, 99, 7, 8, 9, 10, 11, 12, 88, 88];
    let png = encode_png(&rgb, 2, 2, 8, 3, &[]).unwrap();
    assert_eq!(decode(&png).unwrap(), (2, 2, vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]));
}

#[test]
fn png_encode_rejects_invalid_layouts() {
    let pixels = [0u8; 16];
    assert!(encode_png(&pixels, 0, 1, 0, 4, &[]).is_none());
    assert!(encode_png(&pixels, 1, 0, 4, 4, &[]).is_none());
    assert!(encode_png(&pixels, 1, 1, 4, 2, &[]).is_none());
    assert!(encode_png(&pixels, 1, 1, 4, 5, &[]).is_none());
    assert!(encode_png(&pixels, 2, 1, 4, 4, &[]).is_none());
    assert!(encode_png(&pixels, 2, 2, 12, 4, &[]).is_none());
    assert!(encode_png(&pixels[..12], 1, 1, 4, 4, &[(b"", b"x")]).is_none());
    let (mut out, mut len) = (ptr::null_mut(), 9usize);
    assert_eq!(unsafe { dome_png_encode(ptr::null(), 0, 1, 1, 4, 4, ptr::null(), 0, &mut out, &mut len) }, -1);
    assert!(out.is_null() && len == 0);
    unsafe { dome_image_free(ptr::null_mut()) };
}
