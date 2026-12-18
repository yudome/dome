use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::root;

pub const SLUG: &str = "omni-tier";
pub const VERSION: u32 = 1;
pub const LABELS: [&str; 3] = ["ACT", "SAY", "PASS"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OmniItem {
    pub id: String,
    pub split: String,
    pub timeline: String,
    #[serde(default)]
    pub context: String,
    pub expected: String,
}

pub fn dir() -> PathBuf {
    root().join(SLUG)
}

fn push_item(
    out: &mut Vec<OmniItem>,
    label: &str,
    index: usize,
    timeline: String,
    context: String,
) {
    let split = if index < 10 { "dev" } else { "test" };
    let seq = if split == "dev" { index + 1 } else { index - 9 };
    out.push(OmniItem {
        id: format!("omni-{split}-{}-{seq:02}", label.to_ascii_lowercase()),
        split: split.to_string(),
        timeline,
        context,
        expected: label.to_string(),
    });
}

fn act_items(out: &mut Vec<OmniItem>) {
    let click_targets = [
        "Save", "Cancel", "Continue", "Back", "Next", "Settings", "Profile", "Help", "Download",
        "Upload", "Refresh", "Retry", "Share", "Search", "Close", "Open", "New tab", "Bookmarks",
        "History", "Fullscreen",
    ];
    let mut index = 0usize;
    for target in click_targets {
        let timeline = if index.is_multiple_of(2) {
            format!("Click the {target} button.")
        } else {
            format!("Press the {target} button.")
        };
        let context = if index.is_multiple_of(3) {
            String::new()
        } else {
            format!("Session timeline:\n- screen: window with the {target} button visible")
        };
        push_item(out, "ACT", index, timeline, context);
        index += 1;
    }
    let keys = [
        ("Press ctrl+s.", "Session timeline:\n- screen: text editor with an open document"),
        ("Press ctrl+z.", "Session timeline:\n- screen: editor with typing focus"),
        ("Press ctrl+c.", "Session timeline:\n- screen: selected text highlighted"),
        ("Press alt+tab.", "Session timeline:\n- screen: two application windows open"),
        ("Press ctrl+f.", "Session timeline:\n- screen: document viewer open"),
        ("Press enter.", "Session timeline:\n- screen: focused text field"),
        ("Press escape.", "Session timeline:\n- screen: dialog open"),
        ("Press ctrl+t.", "Session timeline:\n- screen: browser window open"),
        ("Press ctrl+w.", "Session timeline:\n- screen: active browser tab open"),
        ("Press ctrl+l.", "Session timeline:\n- screen: browser address bar visible"),
    ];
    for (timeline, context) in keys {
        push_item(out, "ACT", index, timeline.to_string(), context.to_string());
        index += 1;
    }
    let texts = [
        "hello",
        "weekly report",
        "meeting notes",
        "user@example.com",
        "project status",
        "draft-2.md",
        "42",
        "search query",
        "good morning",
        "invoice 4821",
    ];
    for text in texts {
        push_item(
            out,
            "ACT",
            index,
            format!("Type \"{text}\" into the search field."),
            "Session timeline:\n- screen: focused search field".to_string(),
        );
        index += 1;
    }
    let scrolls = [
        ("Scroll down 3 steps in the results list.", "Session timeline:\n- screen: results list"),
        ("Scroll up 2 steps in the inbox.", "Session timeline:\n- screen: mail inbox"),
        ("Scroll right 4 units in the timeline.", "Session timeline:\n- screen: timeline view"),
        ("Scroll left 1 step in the sidebar.", "Session timeline:\n- screen: file sidebar"),
        ("Scroll down 5 steps in the messages list.", "Session timeline:\n- screen: messages list"),
        ("Scroll up 4 steps in the settings panel.", "Session timeline:\n- screen: settings panel"),
        ("Scroll down 2 steps in the contacts list.", "Session timeline:\n- screen: contacts list"),
        ("Scroll right 3 units in the calendar view.", "Session timeline:\n- screen: calendar view"),
        ("Scroll up 1 step in the document.", "Session timeline:\n- screen: document viewer"),
        ("Scroll down 6 steps in the notifications.", "Session timeline:\n- screen: notifications list"),
    ];
    for (timeline, context) in scrolls {
        push_item(out, "ACT", index, timeline.to_string(), context.to_string());
        index += 1;
    }
}

fn say_items(out: &mut Vec<OmniItem>) {
    let topics = [
        "the current time",
        "today's date",
        "the weather",
        "your name",
        "what you can do",
        "how to say hello in Spanish",
        "whether you are listening",
        "the battery level",
        "the day of the week",
        "the current month",
    ];
    let templates = [
        "What is {topic}?",
        "Can you tell me {topic}?",
        "Do you know {topic}?",
        "Tell me {topic}.",
        "Answer briefly: {topic}.",
    ];
    let mut index = 0usize;
    for topic in topics {
        for template in templates {
            let timeline = template.replace("{topic}", topic);
            let context = if index.is_multiple_of(4) {
                String::new()
            } else {
                "Session timeline:\n- user: waiting for a short spoken reply".to_string()
            };
            push_item(out, "SAY", index, timeline, context);
            index += 1;
        }
    }
}

fn pass_items(out: &mut Vec<OmniItem>) {
    let tasks = [
        "find the cheapest flight to Denver and book it",
        "refactor the project and fix every failing test",
        "sort all the photos by date and remove duplicates",
        "summarize the meeting notes and email the team",
        "install the dependencies and run the benchmark suite",
        "merge the two spreadsheets and update the charts",
        "write a script that backs up my notes folder nightly",
        "compare three laptop reviews and recommend one",
        "clean up the downloads folder and organize files by type",
        "research the best phone plan and draft a comparison",
    ];
    let templates = [
        "I need you to {task}.",
        "Please {task}.",
        "Can you {task}?",
        "Go ahead and {task}.",
        "Take care of this: {task}.",
    ];
    let mut index = 0usize;
    for task in tasks {
        for template in templates {
            let timeline = template.replace("{task}", task);
            let context = if index.is_multiple_of(3) {
                String::new()
            } else {
                "Session timeline:\n- screen: desktop with several windows open".to_string()
            };
            push_item(out, "PASS", index, timeline, context);
            index += 1;
        }
    }
}

pub fn generate() -> Vec<OmniItem> {
    let mut items = Vec::new();
    act_items(&mut items);
    say_items(&mut items);
    pass_items(&mut items);
    items
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn write_dataset(dir: &Path, items: &[OmniItem]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut manifest = String::new();
    for item in items {
        manifest.push_str(&serde_json::to_string(item).map_err(|e| e.to_string())?);
        manifest.push('\n');
    }
    let mut dev = String::new();
    let mut test = String::new();
    for item in items {
        let line = serde_json::to_string(item).map_err(|e| e.to_string())? + "\n";
        if item.split == "dev" {
            dev.push_str(&line);
        } else {
            test.push_str(&line);
        }
    }
    let files = [
        ("manifest.jsonl", manifest),
        ("dev.jsonl", dev),
        ("test.jsonl", test),
    ];
    for (name, text) in &files {
        let path = dir.join(name);
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let dev_count = items.iter().filter(|item| item.split == "dev").count();
    let test_count = items.iter().filter(|item| item.split == "test").count();
    let provenance = format!(
        "# Synthetic Gemma omni-tier provenance\n\n\
         Generated deterministically by `lupa/eval/src/dataset/omni_tier.rs` (version {VERSION}); no data is committed to git.\n\
         Synthetic timeline snippets for the omni triage labels ACT, SAY and PASS defined by `lupa/app/src/engine.rs`.\n\n\
         | Dataset | Source | Licence | Items | Dev | Test | Local path |\n\
         |---|---|---|---:|---:|---:|---|\n\
         | omni-tier | synthetic generator version {VERSION} | CC0-1.0 (original synthetic) | {} | {dev_count} | {test_count} | `{}` |\n\n\
         Splits: `dev.jsonl` and `test.jsonl`, also combined in `manifest.jsonl` with a `split` field per item.\n\
         Data manifest: `data-sha256.jsonl` (`path`, `relative`, `sha256`) covering the dataset files.\n",
        items.len(),
        dir.display()
    );
    let provenance_path = dir.join("PROVENANCE.md");
    fs::write(&provenance_path, &provenance)
        .map_err(|e| format!("{}: {e}", provenance_path.display()))?;
    let mut rows = String::new();
    for name in ["manifest.jsonl", "dev.jsonl", "test.jsonl", "PROVENANCE.md"] {
        let path = dir.join(name);
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let _ = writeln!(
            rows,
            "{}",
            json!({
                "path": path.display().to_string(),
                "relative": name,
                "sha256": sha256_hex(&bytes),
            })
        );
    }
    let manifest_path = dir.join("data-sha256.jsonl");
    fs::write(&manifest_path, rows).map_err(|e| format!("{}: {e}", manifest_path.display()))
}

pub fn ensure() -> Result<Vec<OmniItem>, String> {
    let dir = dir();
    let items = generate();
    write_dataset(&dir, &items)?;
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dataset_has_split_and_balanced_labels() {
        let items = generate();
        assert_eq!(items.len(), 150);
        assert_eq!(items.iter().filter(|item| item.split == "dev").count(), 30);
        assert_eq!(items.iter().filter(|item| item.split == "test").count(), 120);
        for label in LABELS {
            assert_eq!(
                items.iter().filter(|item| item.expected == label).count(),
                50,
                "{label}"
            );
            assert_eq!(
                items
                    .iter()
                    .filter(|item| item.expected == label && item.split == "test")
                    .count(),
                40,
                "{label}"
            );
        }
        let ids: std::collections::BTreeSet<_> = items.iter().map(|item| item.id.clone()).collect();
        assert_eq!(ids.len(), items.len());
    }

    #[test]
    fn write_dataset_hashes_all_files() {
        let dir = std::env::temp_dir().join(format!("lupa-omni-tier-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let items = generate();
        write_dataset(&dir, &items).unwrap();
        let hashes = fs::read_to_string(dir.join("data-sha256.jsonl")).unwrap();
        let rows: Vec<serde_json::Value> =
            hashes.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(rows.len(), 4);
        for row in rows {
            let name = row["relative"].as_str().unwrap();
            let bytes = fs::read(dir.join(name)).unwrap();
            assert_eq!(row["sha256"].as_str().unwrap(), sha256_hex(&bytes));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
