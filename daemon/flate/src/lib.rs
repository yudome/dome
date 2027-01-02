use std::io::Read;
use std::slice;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dome_gzip_decode(data: *const u8, len: usize, out: *mut u8, out_len: usize) -> i32 {
    if data.is_null() || out.is_null() {
        return -1;
    }
    let input = unsafe { slice::from_raw_parts(data, len) };
    let output = unsafe { slice::from_raw_parts_mut(out, out_len) };
    let mut decoder = flate2::read::GzDecoder::new(input);
    if decoder.read_exact(output).is_err() {
        return -1;
    }
    let mut extra = [0u8; 1];
    match decoder.read(&mut extra) {
        Ok(0) => 0,
        _ => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn gzip_round_trips_and_rejects_bad_input() {
        let data = b"hello gzip, this is an index".repeat(10);
        let packed = gzip(&data);
        let mut out = vec![0u8; data.len()];
        assert_eq!(unsafe { dome_gzip_decode(packed.as_ptr(), packed.len(), out.as_mut_ptr(), out.len()) }, 0);
        assert_eq!(out, data);
        let mut small = vec![0u8; data.len() - 1];
        assert_eq!(unsafe { dome_gzip_decode(packed.as_ptr(), packed.len(), small.as_mut_ptr(), small.len()) }, -1);
        let mut large = vec![0u8; data.len() + 1];
        assert_eq!(unsafe { dome_gzip_decode(packed.as_ptr(), packed.len(), large.as_mut_ptr(), large.len()) }, -1);
        assert_eq!(unsafe { dome_gzip_decode(packed.as_ptr(), packed.len() - 4, out.as_mut_ptr(), out.len()) }, -1);
        assert_eq!(unsafe { dome_gzip_decode(b"nope".as_ptr(), 4, out.as_mut_ptr(), out.len()) }, -1);
    }
}
