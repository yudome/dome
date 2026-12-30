use anyhow::{Result, anyhow, ensure};
use rune::{NativeSurface, native_surface::{ByteFrame, ColorInfo, Format}};
use std::ffi::c_int;

#[repr(C)]
struct See { _hidden: [u8; 0] }

unsafe extern "C" {
    fn see_open(h264: c_int, soft: c_int) -> *mut See;
    fn see_show(s: *mut See, bytes: *const u8, len: c_int, wide: *mut c_int, high: *mut c_int) -> c_int;
    fn see_take(s: *mut See, light: *mut u8, tint: *mut u8, wide: c_int, high: c_int) -> c_int;
    fn see_close(s: *mut See);
}

pub struct Decoder { open: Option<(*mut See, bool)>, soft: bool, surface: NativeSurface, n: u64 }

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new(surface: NativeSurface) -> Self { Decoder { open: None, soft: false, surface, n: 0 } }

    pub fn show(&mut self, picture: &[u8], h264: bool) -> Result<()> {
        if self.open.is_some_and(|o| o.1 != h264) { self.end() }
        let done = self.decode(picture, h264);
        if done.is_ok() || self.soft { return done }
        self.end();
        self.soft = true;
        self.decode(picture, h264)
    }

    fn decode(&mut self, picture: &[u8], h264: bool) -> Result<()> {
        let s = match self.open {
            Some((s, _)) => s,
            None => {
                let s = unsafe { see_open(h264.into(), self.soft.into()) };
                ensure!(!s.is_null(), "this computer has no decoder for the picture");
                self.open = Some((s, h264));
                s
            }
        };
        let (mut w, mut h) = (0, 0);
        let got = unsafe { see_show(s, picture.as_ptr(), picture.len().try_into()?, &mut w, &mut h) };
        ensure!(got == 1, "no picture to show ({got})");
        let size = w as usize * h as usize;
        let mut planes = [vec![0; size], vec![0; size / 2]];
        let [light, tint] = &mut planes;
        ensure!(unsafe { see_take(s, light.as_mut_ptr(), tint.as_mut_ptr(), w, h) } == 0, "the picture can't be read");
        self.n += 1;
        self.surface.push_bytes(ByteFrame::new(w as u32, h as u32, Format::Nv12Video, ColorInfo::default(), planes), self.n).map_err(|e| anyhow!(e))
    }

    fn end(&mut self) { if let Some((s, _)) = self.open.take() { unsafe { see_close(s) } } }
}

impl Drop for Decoder { fn drop(&mut self) { self.end() } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_stream_is_decoded_with_and_without_a_card() {
        for (all, h264) in [(&include_bytes!("../tests/small.h265")[..], false), (&include_bytes!("../tests/small.h264")[..], true)] {
            for soft in [false, true] {
                let s = NativeSurface::new();
                let mut d = Decoder::new(s.clone());
                d.soft = soft;
                assert!(Decoder::new(NativeSurface::new()).show(&[0, 0, 1, 2, 9], h264).is_err());
                d.show(all, h264).unwrap();
                assert_eq!(s.latest().unwrap().size, [320, 192], "h264 {h264} soft {soft}");
            }
        }
    }
}
