use std::fs;
use std::path::Path;

fn varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(*pos)?;
        *pos += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
}

fn length_delimited<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let len = usize::try_from(varint(bytes, pos)?).ok()?;
    let end = pos.checked_add(len)?;
    let slice = bytes.get(*pos..end)?;
    *pos = end;
    Some(slice)
}

fn skip(bytes: &[u8], pos: &mut usize, wire: u64) -> Option<()> {
    match wire {
        0 => {
            varint(bytes, pos)?;
        }
        1 => {
            *pos = pos.checked_add(8)?;
        }
        2 => {
            length_delimited(bytes, pos)?;
        }
        5 => {
            *pos = pos.checked_add(4)?;
        }
        _ => return None,
    }
    (*pos <= bytes.len()).then_some(())
}

fn string_field(bytes: &[u8], pos: &mut usize, wire: u64, out: &mut Option<String>) -> Option<()> {
    if wire == 2 {
        let slice = length_delimited(bytes, pos)?;
        *out = Some(String::from_utf8_lossy(slice).into_owned());
    } else {
        skip(bytes, pos, wire)?;
    }
    Some(())
}

fn parse_entry(bytes: &[u8]) -> Option<(String, String)> {
    let mut pos = 0usize;
    let mut key = None;
    let mut value = None;
    while pos < bytes.len() {
        let tag = varint(bytes, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        match field {
            1 => string_field(bytes, &mut pos, wire, &mut key)?,
            2 => string_field(bytes, &mut pos, wire, &mut value)?,
            _ => skip(bytes, &mut pos, wire)?,
        }
    }
    Some((key?, value?))
}

pub fn metadata(path: &Path) -> Result<Vec<(String, String)>, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut pos = 0usize;
    let mut entries = Vec::new();
    while pos < bytes.len() {
        let tag = varint(&bytes, &mut pos).ok_or_else(|| "invalid onnx protobuf".to_string())?;
        let field = tag >> 3;
        let wire = tag & 7;
        if field == 14 && wire == 2 {
            let slice = length_delimited(&bytes, &mut pos)
                .ok_or_else(|| "invalid onnx metadata field".to_string())?;
            if let Some(entry) = parse_entry(slice) {
                entries.push(entry);
            }
        } else {
            skip(&bytes, &mut pos, wire).ok_or_else(|| "invalid onnx field".to_string())?;
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(number: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut tag = number << 3 | 2;
        while tag >= 0x80 {
            out.push((tag as u8 & 0x7f) | 0x80);
            tag >>= 7;
        }
        out.push(tag as u8);
        let mut len = payload.len() as u64;
        while len >= 0x80 {
            out.push((len as u8 & 0x7f) | 0x80);
            len >>= 7;
        }
        out.push(len as u8);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn parses_metadata_props() {
        let mut entry = field(1, b"threshold");
        entry.extend(field(2, b"0.64"));
        let bytes = field(14, &entry);
        let mut pos = 0usize;
        let tag = varint(&bytes, &mut pos).unwrap();
        assert_eq!(tag >> 3, 14);
        let slice = length_delimited(&bytes, &mut pos).unwrap();
        assert_eq!(parse_entry(slice), Some(("threshold".into(), "0.64".into())));
    }
}
