use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use lupa_core::paths::{data, eval, train};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixSet {
    ScreenSpot100,
    Desktop60,
    Ab120,
}

impl MixSet {
    pub const ALL: [Self; 3] = [Self::ScreenSpot100, Self::Desktop60, Self::Ab120];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ScreenSpot100 => "screenspot100",
            Self::Desktop60 => "desktop60",
            Self::Ab120 => "ab120",
        }
    }
}

#[derive(Clone, Debug)]
pub struct MixItem {
    pub set: MixSet,
    pub id: String,
    pub instruction: String,
    pub bbox: [f64; 4],
    pub width: u32,
    pub height: u32,
    pub image_path: PathBuf,
}

impl MixItem {
    pub fn key(&self) -> String {
        format!("mix:{}:{}", self.set.slug(), self.id)
    }

    pub fn inside(&self, x: u16, y: u16) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let px = f64::from(x) / 1000.0;
        let py = f64::from(y) / 1000.0;
        let [bx, by, bw, bh] = self.bbox;
        let width = f64::from(self.width);
        let height = f64::from(self.height);
        bx / width <= px && px <= (bx + bw) / width && by / height <= py && py <= (by + bh) / height
    }
}

#[derive(Deserialize)]
struct ScreenSpotRow {
    img_filename: String,
    bbox: [f64; 4],
    instruction: String,
}

#[derive(Deserialize)]
struct DesktopRow {
    image: String,
    bbox: [f64; 4],
    instruction: String,
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct AbRow {
    image: String,
    bbox: [f64; 4],
    instruction: String,
    img_wh: [u32; 2],
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn load() -> Result<Vec<MixItem>, String> {
    let screenspot_dir = data().join("bench/gemma/screenspot-v2");
    let round2_dir = train().join("gemma/data/grounding_round2_json");
    let round2_images = round2_dir.join("images");
    let mut items = Vec::new();

    let screenspot: Vec<ScreenSpotRow> =
        read_json(&screenspot_dir.join("sample100.json"))?;
    for row in screenspot {
        let image_path = screenspot_dir.join("images100").join(&row.img_filename);
        let (width, height) = image_dimensions(&image_path)?;
        items.push(MixItem {
            set: MixSet::ScreenSpot100,
            id: row.img_filename,
            instruction: row.instruction,
            bbox: row.bbox,
            width,
            height,
            image_path,
        });
    }

    let desktop: Vec<DesktopRow> = read_json(&round2_dir.join("heldout_desktop.json"))?;
    for row in desktop {
        items.push(MixItem {
            set: MixSet::Desktop60,
            id: row.image.clone(),
            instruction: row.instruction,
            bbox: row.bbox,
            width: row.width,
            height: row.height,
            image_path: round2_images.join(row.image),
        });
    }

    let ab: Vec<AbRow> = read_json(&eval().join("ab40_heldout120.json"))?;
    for row in ab {
        items.push(MixItem {
            set: MixSet::Ab120,
            id: row.image.clone(),
            instruction: row.instruction,
            bbox: row.bbox,
            width: row.img_wh[0],
            height: row.img_wh[1],
            image_path: round2_images.join(row.image),
        });
    }

    Ok(items)
}

fn read_byte(file: &mut File, path: &Path) -> Result<u8, String> {
    let mut byte = [0u8; 1];
    match file.read(&mut byte) {
        Ok(1) => Ok(byte[0]),
        Ok(_) => Err(format!("truncated image header: {}", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn jpeg_dimensions(file: &mut File, path: &Path) -> Result<(u32, u32), String> {
    loop {
        let mut byte = read_byte(file, path)?;
        while byte != 0xFF {
            byte = read_byte(file, path)?;
        }
        while byte == 0xFF {
            byte = read_byte(file, path)?;
        }
        let marker = byte;
        if marker == 0xD9 || marker == 0xDA {
            return Err(format!("jpeg has no frame header: {}", path.display()));
        }
        if marker == 0x01 || marker == 0xD8 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        let hi = read_byte(file, path)?;
        let lo = read_byte(file, path)?;
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        if len < 2 {
            return Err(format!("invalid jpeg segment length in {}", path.display()));
        }
        if matches!(
            marker,
            0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
        ) {
            let mut data = vec![0u8; len - 2];
            file.read_exact(&mut data)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if data.len() < 5 {
                return Err(format!("short jpeg frame header in {}", path.display()));
            }
            let height = u32::from(u16::from_be_bytes([data[1], data[2]]));
            let width = u32::from(u16::from_be_bytes([data[3], data[4]]));
            if width == 0 || height == 0 {
                return Err(format!("zero jpeg dimensions in {}", path.display()));
            }
            return Ok((width, height));
        }
        file.seek(SeekFrom::Current((len - 2) as i64))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
}

fn image_dimensions(path: &Path) -> Result<(u32, u32), String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut head = [0u8; 24];
    let read = file
        .read(&mut head)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if read >= 24 && head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        let width = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
        let height = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
        if width == 0 || height == 0 {
            return Err(format!("zero png dimensions in {}", path.display()));
        }
        return Ok((width, height));
    }
    if read >= 2 && head[0] == 0xFF && head[1] == 0xD8 {
        file.seek(SeekFrom::Start(2))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        return jpeg_dimensions(&mut file, path);
    }
    Err(format!("unsupported image format: {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lupa-grounding-mix-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_png_and_jpeg_dimensions() {
        let dir = temp_dir("dims");
        let png = dir.join("a.png");
        let mut png_bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png_bytes.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        png_bytes.extend_from_slice(&1170u32.to_be_bytes());
        png_bytes.extend_from_slice(&2532u32.to_be_bytes());
        fs::write(&png, png_bytes).unwrap();
        assert_eq!(image_dimensions(&png).unwrap(), (1170, 2532));

        let jpg = dir.join("b.jpg");
        let mut jpg_bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
        jpg_bytes.extend_from_slice(&100u16.to_be_bytes());
        jpg_bytes.extend_from_slice(&200u16.to_be_bytes());
        jpg_bytes.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        fs::write(&jpg, jpg_bytes).unwrap();
        assert_eq!(image_dimensions(&jpg).unwrap(), (200, 100));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inside_matches_harness_normalization() {
        let item = MixItem {
            set: MixSet::Ab120,
            id: "item".to_string(),
            instruction: "click".to_string(),
            bbox: [50.0, 25.0, 100.0, 50.0],
            width: 200,
            height: 100,
            image_path: PathBuf::new(),
        };
        assert!(item.inside(500, 500));
        assert!(item.inside(750, 750));
        assert!(!item.inside(249, 500));
        assert!(!item.inside(500, 249));
        assert_eq!(item.key(), "mix:ab120:item");
    }
}
