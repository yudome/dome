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

const TINYJPEG8: &[u8] = &[
    255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 255, 219, 0, 67,
    0, 2, 1, 1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 4, 3, 2, 2, 2, 2, 5, 4,
    4, 3, 4, 6, 5, 6, 6, 6, 5, 6, 6, 6, 7, 9, 8, 6, 7, 9, 7, 6, 6, 8, 11, 8,
    9, 10, 10, 10, 10, 10, 6, 8, 11, 12, 11, 10, 12, 9, 10, 10, 10, 255, 219, 0, 67, 1, 2, 2,
    2, 2, 2, 2, 5, 3, 3, 5, 10, 7, 6, 7, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 255, 192, 0, 17, 8, 0, 8, 0, 8, 3,
    1, 34, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 31, 0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0,
    0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 16, 0,
    2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0, 4, 17, 5, 18, 33,
    49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177, 193, 21, 82, 209, 240, 36,
    51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42, 52, 53, 54, 55, 56, 57, 58,
    67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106,
    115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153,
    154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198,
    199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 241,
    242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 196, 0, 31, 1, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 17, 0,
    2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119, 0, 1, 2, 3, 17, 4, 5, 33, 49,
    6, 18, 65, 81, 7, 97, 113, 19, 34, 50, 129, 8, 20, 66, 145, 161, 177, 193, 9, 35, 51, 82, 240, 21,
    98, 114, 209, 10, 22, 36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40, 41, 42, 53, 54, 55, 56, 57,
    58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105,
    106, 115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151,
    152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196,
    197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228, 229, 230, 231, 232, 233, 234,
    242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 111,
    252, 27, 191, 240, 91, 254, 27, 235, 254, 22, 255, 0, 252, 84, 191, 240, 137, 255, 0, 194, 39, 255, 0, 8,
    255, 0, 252, 185, 253, 191, 237, 95, 106, 254, 210, 255, 0, 110, 29, 155, 126, 207, 254, 214, 119, 246, 199, 37,
    20, 87, 173, 244, 135, 250, 60, 120, 61, 195, 158, 49, 102, 121, 118, 93, 150, 123, 58, 52, 253, 143, 44, 125,
    182, 34, 86, 230, 195, 210, 147, 214, 85, 92, 157, 228, 219, 213, 249, 108, 126, 127, 198, 252, 17, 194, 254, 52,
    241, 70, 35, 140, 184, 203, 15, 245, 188, 203, 23, 201, 237, 106, 243, 206, 151, 63, 178, 132, 104, 211, 253, 221,
    25, 83, 165, 30, 90, 84, 225, 31, 118, 10, 246, 187, 188, 155, 111, 255, 217,
];

const TINYJPEG16: &[u8] = &[
    255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 255, 219, 0, 67,
    0, 2, 1, 1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 4, 3, 2, 2, 2, 2, 5, 4,
    4, 3, 4, 6, 5, 6, 6, 6, 5, 6, 6, 6, 7, 9, 8, 6, 7, 9, 7, 6, 6, 8, 11, 8,
    9, 10, 10, 10, 10, 10, 6, 8, 11, 12, 11, 10, 12, 9, 10, 10, 10, 255, 219, 0, 67, 1, 2, 2,
    2, 2, 2, 2, 5, 3, 3, 5, 10, 7, 6, 7, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 255, 192, 0, 17, 8, 0, 16, 0, 16, 3,
    1, 34, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 31, 0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0,
    0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 16, 0,
    2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0, 4, 17, 5, 18, 33,
    49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177, 193, 21, 82, 209, 240, 36,
    51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42, 52, 53, 54, 55, 56, 57, 58,
    67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106,
    115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153,
    154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198,
    199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 241,
    242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 196, 0, 31, 1, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 17, 0,
    2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119, 0, 1, 2, 3, 17, 4, 5, 33, 49,
    6, 18, 65, 81, 7, 97, 113, 19, 34, 50, 129, 8, 20, 66, 145, 161, 177, 193, 9, 35, 51, 82, 240, 21,
    98, 114, 209, 10, 22, 36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40, 41, 42, 53, 54, 55, 56, 57,
    58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105,
    106, 115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151,
    152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196,
    197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228, 229, 230, 231, 232, 233, 234,
    242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 252,
    71, 162, 138, 43, 220, 60, 115, 255, 217,
];

fn decode_jpeg(jpg: &[u8], want_w: i32, want_h: i32) -> Option<(usize, usize, Vec<u8>)> {
    let (mut out, mut w, mut h) = (ptr::null_mut(), 0, 0);
    if unsafe { dome_jpeg_decode(jpg.as_ptr(), jpg.len(), want_w, want_h, &mut out, &mut w, &mut h) } != 0 {
        return None;
    }
    let len = w as usize * h as usize * 4;
    let pixels = unsafe { slice::from_raw_parts(out, len) }.to_vec();
    unsafe { release(out) };
    Some((w as usize, h as usize, pixels))
}

#[test]
fn jpeg_decodes_full_and_scaled_through_rust() {
    let (w, h, pixels) = decode_jpeg(TINYJPEG8, 0, 0).unwrap();
    assert_eq!((w, h), (8, 8));
    let at = |x: usize, y: usize| &pixels[(y * w + x) * 4..(y * w + x) * 4 + 4];
    let red = at(0, 0);
    let green = at(7, 0);
    let blue = at(0, 7);
    let white = at(7, 7);
    assert!(red[0] > 180 && red[1] < 80 && red[2] < 80 && red[3] == 255);
    assert!(green[0] < 80 && green[1] > 180 && green[2] < 80 && green[3] == 255);
    assert!(blue[0] < 80 && blue[1] < 80 && blue[2] > 180 && blue[3] == 255);
    assert!(white[0] > 180 && white[1] > 180 && white[2] > 180 && white[3] == 255);
    let (w, h, _) = decode_jpeg(TINYJPEG16, 8, 8).unwrap();
    assert_eq!((w, h), (8, 8));
    let (w, h, _) = decode_jpeg(TINYJPEG16, 9, 9).unwrap();
    assert_eq!((w, h), (16, 16));
    assert_eq!(dome_jpeg_scale(7680, 4320, 2560, 1440), 2);
    assert_eq!(dome_jpeg_scale(7680, 4320, 1920, 1080), 4);
    assert_eq!(dome_jpeg_scale(2560, 1440, 2560, 1440), 1);
    assert_eq!(dome_jpeg_scale(1920, 1080, 2560, 1440), 1);
    let (mut out, mut w, mut h) = (ptr::null_mut(), 7, 9);
    assert_eq!(unsafe { dome_jpeg_decode(TINYJPEG8[..20].as_ptr(), 20, 0, 0, &mut out, &mut w, &mut h) }, -1);
    assert!(out.is_null() && w == 0 && h == 0);
    assert!(decode_jpeg(&[], 0, 0).is_none());
    assert!(decode_jpeg(&[0u8; 32], 0, 0).is_none());
}
