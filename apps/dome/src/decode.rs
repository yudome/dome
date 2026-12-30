use anyhow::{Result, bail, ensure};
use rune::NativeSurface;
use std::{ffi::c_void, ptr::{null, null_mut}};

type Ref = *const c_void;

#[repr(C)]
struct Record { run: extern "C" fn(*mut c_void, *mut c_void, i32, u32, Ref, Time, Time), ctx: *mut c_void }

#[repr(C)]
#[derive(Clone, Copy)]
struct Time { value: i64, scale: i32, flags: u32, epoch: i64 }

#[repr(C)]
struct Timing { duration: Time, at: Time, decode: Time }

const NO_TIME: Time = Time { value: 0, scale: 0, flags: 0, epoch: 0 };
const REAL_TIME: u32 = 4;
static NV12: i32 = 0x34323076;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCFAllocatorNull: Ref;
    static kCFBooleanTrue: Ref;
    fn CFDictionaryCreate(a: Ref, keys: *const Ref, values: *const Ref, n: isize, kc: *const c_void, vc: *const c_void) -> Ref;
    fn CFNumberCreate(a: Ref, kind: isize, v: *const c_void) -> Ref;
    fn CFRelease(r: Ref);
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: Ref;
    static kCVPixelBufferIOSurfacePropertiesKey: Ref;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMVideoFormatDescriptionCreateFromHEVCParameterSets(a: Ref, n: usize, sets: *const *const u8, sizes: *const usize, prefix: i32, more: Ref, out: *mut Ref) -> i32;
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(a: Ref, n: usize, sets: *const *const u8, sizes: *const usize, prefix: i32, out: *mut Ref) -> i32;
    fn CMBlockBufferCreateWithMemoryBlock(a: Ref, block: *mut c_void, len: usize, owner: Ref, source: Ref, from: usize, n: usize, flags: u32, out: *mut Ref) -> i32;
    fn CMSampleBufferCreateReady(a: Ref, data: Ref, format: Ref, n: isize, times: isize, timing: *const Timing, sizes: isize, size: *const usize, out: *mut Ref) -> i32;
}

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    static kVTDecompressionPropertyKey_RealTime: Ref;
    fn VTDecompressionSessionCreate(a: Ref, format: Ref, spec: Ref, attrs: Ref, cb: *const Record, out: *mut Ref) -> i32;
    fn VTDecompressionSessionDecodeFrame(s: Ref, sample: Ref, flags: u32, ctx: *mut c_void, info: *mut u32) -> i32;
    fn VTDecompressionSessionInvalidate(s: Ref);
    fn VTSessionSetProperty(s: Ref, key: Ref, v: Ref) -> i32;
}

struct Held(Ref);
impl Drop for Held { fn drop(&mut self) { if !self.0.is_null() { unsafe { CFRelease(self.0) } } } }

struct Target { surface: NativeSurface, n: u64, shown: bool }

pub struct Decoder { session: Ref, format: Held, sets: Vec<Vec<u8>>, to: Box<Target> }

unsafe impl Send for Decoder {}

extern "C" fn ready(ctx: *mut c_void, _: *mut c_void, status: i32, _: u32, image: Ref, _: Time, _: Time) {
    let to = unsafe { &mut *ctx.cast::<Target>() };
    if status != 0 || image.is_null() { return }
    let Ok(b) = (unsafe { rune::native_surface::macos::PixelBuffer::from_raw(image.cast_mut()) }) else { return };
    to.n += 1;
    to.shown = to.surface.push(b, to.n).is_ok();
}

pub fn pieces(all: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= all.len() { if all[i..i + 3] == [0, 0, 1] { starts.push(i); i += 3 } else { i += 1 } }
    starts.iter().enumerate().map(|(k, s)| {
        let end = starts.get(k + 1).copied().unwrap_or(all.len());
        let mut p = &all[s + 3..end];
        if k + 1 < starts.len() { while let [rest @ .., 0] = p { p = rest } }
        p
    }).filter(|p| !p.is_empty()).collect()
}

fn setup(p: &[u8], h264: bool) -> bool { if h264 { matches!(p[0] & 31, 7 | 8) } else { matches!((p[0] >> 1) & 63, 32..=34) } }

impl Decoder {
    pub fn new(surface: NativeSurface) -> Self { Decoder { session: null(), format: Held(null()), sets: vec![], to: Box::new(Target { surface, n: 0, shown: false }) } }

    pub fn show(&mut self, picture: &[u8], h264: bool) -> Result<()> {
        let all = pieces(picture);
        let sets: Vec<Vec<u8>> = all.iter().filter(|p| setup(p, h264)).map(|p| p.to_vec()).collect();
        if !sets.is_empty() && sets != self.sets { self.begin(sets, h264)? }
        ensure!(!self.session.is_null(), "no picture to start from");
        let mut body = vec![];
        for p in all.iter().filter(|p| !setup(p, h264)) { body.extend((p.len() as u32).to_be_bytes()); body.extend(*p) }
        ensure!(!body.is_empty(), "an empty picture");
        let (mut block, mut sample) = (Held(null()), Held(null()));
        let timing = Timing { duration: NO_TIME, at: Time { value: self.to.n as i64, scale: 1000, flags: 1, epoch: 0 }, decode: NO_TIME };
        self.to.shown = false;
        let size = body.len();
        let r = unsafe {
            if CMBlockBufferCreateWithMemoryBlock(null(), body.as_mut_ptr().cast(), size, kCFAllocatorNull, null(), 0, size, 0, &mut block.0) != 0 { bail!("no memory for the picture") }
            if CMSampleBufferCreateReady(null(), block.0, self.format.0, 1, 1, &timing, 1, &size, &mut sample.0) != 0 { bail!("the picture can't be read") }
            VTDecompressionSessionDecodeFrame(self.session, sample.0, REAL_TIME, null_mut(), null_mut())
        };
        ensure!(r == 0 && self.to.shown, "the picture can't be shown ({r})");
        Ok(())
    }

    fn begin(&mut self, sets: Vec<Vec<u8>>, h264: bool) -> Result<()> {
        self.end();
        let (at, sizes): (Vec<_>, Vec<_>) = sets.iter().map(|s| (s.as_ptr(), s.len())).unzip();
        let cb = Record { run: ready, ctx: (&raw mut *self.to).cast() };
        let r = unsafe {
            let r = if h264 { CMVideoFormatDescriptionCreateFromH264ParameterSets(null(), at.len(), at.as_ptr(), sizes.as_ptr(), 4, &mut self.format.0) } else { CMVideoFormatDescriptionCreateFromHEVCParameterSets(null(), at.len(), at.as_ptr(), sizes.as_ptr(), 4, null(), &mut self.format.0) };
            ensure!(r == 0, "this kind of picture is unknown ({r})");
            let kind = Held(CFNumberCreate(null(), 3, (&raw const NV12).cast()));
            let none = Held(CFDictionaryCreate(null(), null(), null(), 0, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks));
            let (k, v) = ([kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferIOSurfacePropertiesKey], [kind.0, none.0]);
            let attrs = Held(CFDictionaryCreate(null(), k.as_ptr(), v.as_ptr(), 2, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks));
            VTDecompressionSessionCreate(null(), self.format.0, null(), attrs.0, &cb, &mut self.session)
        };
        ensure!(r == 0, "this Mac can't decode the picture ({r})");
        unsafe { VTSessionSetProperty(self.session, kVTDecompressionPropertyKey_RealTime, kCFBooleanTrue) };
        self.sets = sets;
        Ok(())
    }

    fn end(&mut self) {
        if !self.session.is_null() { unsafe { VTDecompressionSessionInvalidate(self.session); CFRelease(self.session) } }
        self.session = null();
        self.format = Held(null());
        self.sets.clear();
    }
}

impl Drop for Decoder { fn drop(&mut self) { self.end() } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_cut_at_its_marks() {
        assert_eq!(pieces(&[0, 0, 0, 1, 64, 5, 0, 0, 1, 66, 0, 0, 0, 1, 2, 7, 0]), [&[64, 5][..], &[66][..], &[2, 7, 0][..]]);
        assert!(pieces(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn a_real_stream_is_decoded() {
        for (file, h264) in [("small.h265", false), ("small.h264", true)] {
            let all = std::fs::read(format!("{}/tests/{file}", option_env!("DOME_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))).unwrap();
            let s = NativeSurface::new();
            let mut d = Decoder::new(s.clone());
            assert!(Decoder::new(NativeSurface::new()).show(&[0, 0, 1, 2, 9], h264).is_err());
            d.show(&all, h264).unwrap();
            assert_eq!(s.latest().unwrap().size, [320, 192]);
        }
    }
}
