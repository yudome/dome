use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::root;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Benchmark {
    ScreenSpotV2,
    ScreenSpotPro,
    OSworldG,
    UiVision,
}

impl Benchmark {
    pub const ALL: [Self; 4] = [
        Self::ScreenSpotV2,
        Self::ScreenSpotPro,
        Self::OSworldG,
        Self::UiVision,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ScreenSpotV2 => "screenspot-v2",
            Self::ScreenSpotPro => "screenspot-pro",
            Self::OSworldG => "osworld-g",
            Self::UiVision => "ui-vision",
        }
    }

    pub const fn metric_prefix(self) -> &'static str {
        match self {
            Self::ScreenSpotV2 => "screenspot_v2",
            Self::ScreenSpotPro => "screenspot_pro",
            Self::OSworldG => "osworld_g",
            Self::UiVision => "ui_vision",
        }
    }

    pub fn dir(self) -> PathBuf {
        root().join(self.slug())
    }

    pub fn load(self) -> Result<Vec<GroundingItem>, String> {
        load_manifest(&self.dir().join("manifest.jsonl"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroundingItem {
    pub id: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub ui_type: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub application: String,
    pub image: String,
    pub instruction: String,
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_box_type")]
    pub box_type: String,
    #[serde(default)]
    pub bbox: Option<[f64; 4]>,
    #[serde(default)]
    pub polygon: Option<Vec<f64>>,
}

fn default_box_type() -> String {
    "bbox".to_string()
}

impl GroundingItem {
    pub fn image_path(&self, dir: &Path) -> PathBuf {
        dir.join(&self.image)
    }
}

pub fn load_manifest(path: &Path) -> Result<Vec<GroundingItem>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut items = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let item: GroundingItem = serde_json::from_str(line)
            .map_err(|e| format!("{} line {}: {e}", path.display(), index + 1))?;
        items.push(item);
    }
    if items.is_empty() {
        return Err(format!("empty grounding manifest: {}", path.display()));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_parses_bbox_polygon_and_groups() {
        let dir = std::env::temp_dir().join(format!("lupa-grounding-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("manifest.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"id":"a","platform":"desktop","ui_type":"text","group":"Dev","image":"images/a.png","instruction":"click a","width":100,"height":50,"box_type":"bbox","bbox":[10,5,20,10]}"#,
                "\n",
                r#"{"id":"b","image":"images/b.png","instruction":"refuse","width":10,"height":10,"box_type":"refusal","groups":["refusal"]}"#,
                "\n",
                r#"{"id":"c","image":"images/c.png","instruction":"poly","width":10,"height":10,"box_type":"polygon","polygon":[0,0,10,0,10,10,0,10]}"#,
                "\n"
            ),
        )
        .unwrap();
        let items = load_manifest(&path).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].bbox, Some([10.0, 5.0, 20.0, 10.0]));
        assert_eq!(items[1].box_type, "refusal");
        assert_eq!(items[1].groups, vec!["refusal".to_string()]);
        assert_eq!(items[2].polygon.as_ref().unwrap().len(), 8);
        assert!(items[0].image_path(&dir).ends_with("images/a.png"));
        let _ = fs::remove_dir_all(&dir);
    }
}
