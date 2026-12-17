use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CocoCategory {
    pub id: u64,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CocoImage {
    pub id: u64,
    pub file_name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CocoAnnotation {
    pub id: u64,
    pub image_id: u64,
    pub category_id: u64,
    pub bbox: [f64; 4],
    #[serde(default)]
    pub score: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CocoDataset {
    pub images: Vec<CocoImage>,
    pub annotations: Vec<CocoAnnotation>,
    pub categories: Vec<CocoCategory>,
}

pub fn load(path: &Path) -> Result<CocoDataset, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let dataset: CocoDataset =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let category_ids: Vec<u64> = dataset.categories.iter().map(|c| c.id).collect();
    let image_ids: Vec<u64> = dataset.images.iter().map(|i| i.id).collect();
    for annotation in &dataset.annotations {
        if !category_ids.contains(&annotation.category_id) {
            return Err(format!(
                "{}: annotation {} has unknown category {}",
                path.display(),
                annotation.id,
                annotation.category_id
            ));
        }
        if !image_ids.contains(&annotation.image_id) {
            return Err(format!(
                "{}: annotation {} has unknown image {}",
                path.display(),
                annotation.id,
                annotation.image_id
            ));
        }
        if annotation.bbox[2] <= 0.0 || annotation.bbox[3] <= 0.0 {
            return Err(format!(
                "{}: annotation {} has empty bbox",
                path.display(),
                annotation.id
            ));
        }
    }
    Ok(dataset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_coco_json() {
        let dir = std::env::temp_dir().join(format!("lupa-eval-coco-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("coco.json");
        fs::write(
            &path,
            r#"{
                "images": [{"id": 1, "file_name": "a.png", "width": 100, "height": 50}],
                "annotations": [{"id": 1, "image_id": 1, "category_id": 7, "bbox": [1, 2, 30, 20]}],
                "categories": [{"id": 7, "name": "button"}]
            }"#,
        )
        .unwrap();
        let dataset = load(&path).unwrap();
        assert_eq!(dataset.images.len(), 1);
        assert_eq!(dataset.annotations[0].bbox, [1.0, 2.0, 30.0, 20.0]);
        assert_eq!(dataset.categories[0].name, "button");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unknown_category() {
        let dir = std::env::temp_dir().join(format!("lupa-eval-coco-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("coco.json");
        fs::write(
            &path,
            r#"{
                "images": [{"id": 1, "file_name": "a.png", "width": 100, "height": 50}],
                "annotations": [{"id": 1, "image_id": 1, "category_id": 9, "bbox": [1, 2, 30, 20]}],
                "categories": [{"id": 7, "name": "button"}]
            }"#,
        )
        .unwrap();
        assert!(load(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
