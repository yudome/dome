use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use crate::error::{EyesError, Result};

#[derive(Deserialize)]
struct TokenizerJson {
    model: TokenizerModel,
}

#[derive(Deserialize)]
struct TokenizerModel {
    vocab: HashMap<String, u32>,
    merges: Vec<(String, String)>,
}

pub(crate) struct Tokenizer {
    chars: HashMap<char, u32>,
    bytes: [Option<u32>; 256],
    merges: HashMap<(u32, u32), (u32, u32)>,
}

impl Tokenizer {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read_to_string(path)?;
        let parsed: TokenizerJson = serde_json::from_str(&data)
            .map_err(|e| EyesError::Model(format!("tokenizer {}: {e}", path.display())))?;
        let mut chars = HashMap::with_capacity(1024);
        let mut bytes = [None; 256];
        for (tok, &id) in &parsed.model.vocab {
            let mut it = tok.chars();
            if let Some(c) = it.next()
                && it.next().is_none()
            {
                chars.insert(c, id);
            }
            if let Some(hex) = tok.strip_prefix("<0x").and_then(|s| s.strip_suffix('>'))
                && let Ok(b) = u8::from_str_radix(hex, 16)
            {
                bytes[b as usize] = Some(id);
            }
        }
        let merges = build_merges(&parsed.model.vocab, &parsed.model.merges);
        Ok(Self {
            chars,
            bytes,
            merges,
        })
    }

    pub(crate) fn encode(&self, text: &str, max_len: usize) -> Vec<i64> {
        let mut syms = Vec::with_capacity(text.len() + 2);
        for c in text.chars() {
            if c == ' ' {
                if let Some(&id) = self.chars.get(&'\u{2581}') {
                    syms.push(id);
                } else {
                    syms.push(3);
                }
            } else if let Some(&id) = self.chars.get(&c) {
                syms.push(id);
            } else {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).as_bytes() {
                    syms.push(self.bytes[*b as usize].unwrap_or(3));
                }
            }
        }
        merge_bpe(&mut syms, &self.merges);
        syms.push(1);
        if syms.len() > max_len {
            syms.truncate(max_len - 1);
            syms.push(1);
        }
        let mut out = vec![0i64; max_len];
        for (i, id) in syms.iter().enumerate() {
            out[i] = *id as i64;
        }
        out
    }
}

pub(crate) struct ClipTokenizer {
    chars: HashMap<char, u32>,
    end_chars: HashMap<char, u32>,
    merges: HashMap<(u32, u32), (u32, u32)>,
    byte_chars: [char; 256],
}

impl ClipTokenizer {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read_to_string(path)?;
        let parsed: TokenizerJson = serde_json::from_str(&data)
            .map_err(|e| EyesError::Model(format!("tokenizer {}: {e}", path.display())))?;
        let mut chars = HashMap::with_capacity(512);
        let mut end_chars = HashMap::with_capacity(256);
        for (tok, &id) in &parsed.model.vocab {
            if let Some(pre) = tok.strip_suffix("</w>") {
                let mut it = pre.chars();
                if let Some(c) = it.next()
                    && it.next().is_none()
                {
                    end_chars.insert(c, id);
                }
            }
            let mut it = tok.chars();
            if let Some(c) = it.next()
                && it.next().is_none()
            {
                chars.insert(c, id);
            }
        }
        let merges = build_merges(&parsed.model.vocab, &parsed.model.merges);
        Ok(Self {
            chars,
            end_chars,
            merges,
            byte_chars: byte_to_unicode(),
        })
    }

    pub(crate) fn encode(&self, text: &str, max_len: usize) -> Vec<i64> {
        let norm = normalize_clip(text);
        let mut ids = Vec::with_capacity(16);
        for piece in split_clip(&norm) {
            let bytes = piece.as_bytes();
            let mut syms = Vec::with_capacity(bytes.len());
            for (i, b) in bytes.iter().enumerate() {
                let c = self.byte_chars[*b as usize];
                let id = if i + 1 == bytes.len() {
                    self.end_chars
                        .get(&c)
                        .or_else(|| self.chars.get(&c))
                        .copied()
                        .unwrap_or(49407)
                } else {
                    self.chars.get(&c).copied().unwrap_or(49407)
                };
                syms.push(id);
            }
            merge_bpe(&mut syms, &self.merges);
            ids.extend(syms);
        }
        let mut out = vec![0i64; max_len];
        let limit = max_len.saturating_sub(2);
        if ids.len() > limit {
            ids.truncate(limit);
        }
        out[0] = 49406;
        for (i, id) in ids.iter().enumerate() {
            out[i + 1] = *id as i64;
        }
        out[ids.len() + 1] = 49407;
        out
    }
}

fn build_merges(
    vocab: &HashMap<String, u32>,
    merges: &[(String, String)],
) -> HashMap<(u32, u32), (u32, u32)> {
    let mut out = HashMap::with_capacity(merges.len());
    for (rank, (a, b)) in merges.iter().enumerate() {
        let (Some(&ia), Some(&ib)) = (vocab.get(a), vocab.get(b)) else {
            continue;
        };
        let mut ab = String::with_capacity(a.len() + b.len());
        ab.push_str(a);
        ab.push_str(b);
        if let Some(&im) = vocab.get(&ab) {
            out.insert((ia, ib), (rank as u32, im));
        }
    }
    out
}

fn merge_bpe(syms: &mut Vec<u32>, merges: &HashMap<(u32, u32), (u32, u32)>) {
    while syms.len() > 1 {
        let mut best: Option<(u32, u32, u32)> = None;
        for w in syms.windows(2) {
            if let Some(&(rank, _)) = merges.get(&(w[0], w[1]))
                && best.is_none_or(|(r, _, _)| rank < r)
            {
                best = Some((rank, w[0], w[1]));
            }
        }
        let Some((_, a, b)) = best else {
            break;
        };
        let mut merged = Vec::with_capacity(syms.len());
        let Some(&(_, m)) = merges.get(&(a, b)) else {
            break;
        };
        let mut i = 0;
        while i < syms.len() {
            if i + 1 < syms.len() && syms[i] == a && syms[i + 1] == b {
                merged.push(m);
                i += 2;
            } else {
                merged.push(syms[i]);
                i += 1;
            }
        }
        *syms = merged;
    }
}

fn normalize_clip(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut last_space = true;
    for c in lower.chars() {
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn split_clip(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            i += 1;
            continue;
        }
        if c == '\'' && i + 1 < chars.len() {
            let rest: String = chars[i + 1..].iter().collect::<String>().to_lowercase();
            let mut matched = None;
            for suf in ["s", "t", "re", "ve", "m", "ll", "d"] {
                if rest.starts_with(suf)
                    && matched.is_none_or(|(l, _)| suf.len() > l)
                {
                    matched = Some((suf.len(), suf.len()));
                }
            }
            if let Some((len, _)) = matched {
                out.push(chars[i..i + 1 + len].iter().collect());
                i += 1 + len;
                continue;
            }
        }
        if c.is_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_alphabetic() {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else if c.is_numeric() {
            out.push(c.to_string());
            i += 1;
        } else {
            let start = i;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && !chars[i].is_alphabetic()
                && !chars[i].is_numeric()
            {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        }
    }
    out
}

fn byte_to_unicode() -> [char; 256] {
    let mut bs = Vec::with_capacity(256);
    for b in 33u32..=126 {
        bs.push(b);
    }
    for b in 161u32..=172 {
        bs.push(b);
    }
    for b in 174u32..=255 {
        bs.push(b);
    }
    let mut cs = bs.clone();
    let mut n = 0u32;
    for b in 0..256u32 {
        if !bs.contains(&b) {
            bs.push(b);
            cs.push(256 + n);
            n += 1;
        }
    }
    let mut out = ['\0'; 256];
    for (b, c) in bs.into_iter().zip(cs) {
        out[b as usize] = char::from_u32(c).unwrap_or('\0');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn siglip_tokenizer() {
        let path = crate::ocr::model_root().join("embed/siglip2_224/tokenizer.json");
        let tok = Tokenizer::load(&path).unwrap();
        let ids = tok.encode("delete", 64);
        assert_eq!(ids[0], 4958);
        assert_eq!(ids[1], 1);
        assert_eq!(ids[2], 0);
        let ids = tok.encode("New Folder", 64);
        assert_eq!(ids[0], 2441);
        assert_eq!(ids[1], 63592);
        assert_eq!(ids[2], 1);
    }

    #[test]
    fn clip_tokenizer() {
        let path = crate::ocr::model_root().join("embed/mobileclip2_s0/tokenizer.json");
        let tok = ClipTokenizer::load(&path).unwrap();
        let ids = tok.encode("delete", 77);
        assert_eq!(&ids[..4], &[49406, 19204, 49407, 0]);
        let ids = tok.encode("delete icon", 77);
        assert_eq!(&ids[..5], &[49406, 19204, 5646, 49407, 0]);
    }
}
