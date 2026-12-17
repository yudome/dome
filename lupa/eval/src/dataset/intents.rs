use std::fs;

use serde::{Deserialize, Serialize};

use super::root;
use crate::audio::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    None,
    Target,
    Number,
}

pub struct CommandDef {
    pub key: &'static str,
    pub phrase: &'static str,
    pub arg: ArgKind,
}

pub const COMMANDS: &[CommandDef] = &[
    CommandDef { key: "click", phrase: "click", arg: ArgKind::Target },
    CommandDef { key: "open", phrase: "open", arg: ArgKind::Target },
    CommandDef { key: "close", phrase: "close", arg: ArgKind::Target },
    CommandDef { key: "type", phrase: "type", arg: ArgKind::Target },
    CommandDef { key: "search", phrase: "search", arg: ArgKind::Target },
    CommandDef { key: "select", phrase: "select", arg: ArgKind::Target },
    CommandDef { key: "scroll", phrase: "scroll", arg: ArgKind::Target },
    CommandDef { key: "delete", phrase: "delete", arg: ArgKind::Target },
    CommandDef { key: "press", phrase: "press", arg: ArgKind::Number },
    CommandDef { key: "undo", phrase: "undo", arg: ArgKind::None },
    CommandDef { key: "stop", phrase: "stop", arg: ArgKind::None },
    CommandDef { key: "cancel", phrase: "cancel", arg: ArgKind::None },
    CommandDef { key: "send", phrase: "send", arg: ArgKind::None },
    CommandDef { key: "confirm", phrase: "go", arg: ArgKind::None },
];

pub const TARGETS: &[&str] = &[
    "Save",
    "Send",
    "Search",
    "Settings",
    "Close",
    "Cancel",
    "File",
    "Edit",
    "View",
    "Help",
    "Inbox",
    "Calendar",
    "Terminal",
    "Browser",
    "Volume",
    "Play",
    "Pause",
    "Next",
    "Previous",
    "Profile",
    "Delete",
    "Undo",
    "Redo",
    "Zoom",
    "Back",
    "Forward",
    "Download",
    "Upload",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PhraseCase {
    pub utterance: String,
    pub command: String,
    pub target: Option<String>,
    pub number: Option<u32>,
    pub variant: String,
}

const NUMBER_WORDS: &[(&str, u32)] = &[
    ("zero", 0),
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("seventeen", 17),
];

fn edit_delete(word: &str, rng: &mut Rng) -> Option<String> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 4 {
        return None;
    }
    let index = 1 + (rng.next_u64() as usize % (chars.len() - 1));
    Some(
        chars
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, c)| *c)
            .collect(),
    )
}

fn edit_substitute(word: &str, rng: &mut Rng) -> Option<String> {
    let mut chars: Vec<char> = word.chars().collect();
    if chars.len() < 4 {
        return None;
    }
    let index = 1 + (rng.next_u64() as usize % (chars.len() - 1));
    let original = chars[index].to_ascii_lowercase();
    let replacement = match original {
        'a' => 'e',
        'e' => 'a',
        'i' => 'e',
        'o' => 'u',
        'u' => 'o',
        'b' => 'p',
        'p' => 'b',
        'd' => 't',
        't' => 'd',
        'c' => 'k',
        'k' => 'c',
        'g' => 'k',
        's' => 'z',
        'z' => 's',
        'f' => 'v',
        'v' => 'f',
        'm' => 'n',
        'n' => 'm',
        'l' => 'r',
        'r' => 'l',
        _ => return None,
    };
    if replacement == original {
        return None;
    }
    chars[index] = if chars[index].is_ascii_uppercase() {
        replacement.to_ascii_uppercase()
    } else {
        replacement
    };
    Some(chars.into_iter().collect())
}

fn edit_duplicate(word: &str, rng: &mut Rng) -> Option<String> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 4 {
        return None;
    }
    let index = 1 + (rng.next_u64() as usize % (chars.len() - 1));
    let mut out = String::with_capacity(word.len() + 1);
    for (i, c) in chars.iter().enumerate() {
        out.push(*c);
        if i == index {
            out.push(*c);
        }
    }
    Some(out)
}

fn apply_noise(case: &PhraseCase, method: usize, rng: &mut Rng) -> Option<PhraseCase> {
    let command_def = COMMANDS.iter().find(|def| def.key == case.command)?;
    let mut tokens: Vec<String> = case.utterance.split_whitespace().map(str::to_string).collect();
    let mut candidates: Vec<usize> = Vec::new();
    if command_def.phrase.len() >= 4 {
        candidates.push(0);
    }
    if case.target.is_some() {
        candidates.push(1);
    }
    if case.number.is_some() && tokens.len() >= 2 {
        candidates.push(1);
    }
    if candidates.is_empty() {
        return None;
    }
    let slot = candidates[(rng.next_u64() as usize) % candidates.len()];
    let target_index = if command_def.phrase.contains(' ') { 1 } else { 0 };
    let index = if slot == 0 {
        target_index
    } else if case.target.is_some() {
        drop_command_tokens(&tokens, command_def)?
    } else {
        tokens.len() - 1
    };
    let word = tokens.get(index)?.clone();
    let edited = match method % 3 {
        0 => edit_delete(&word, rng),
        1 => edit_substitute(&word, rng),
        _ => edit_duplicate(&word, rng),
    }?;
    tokens[index] = edited;
    Some(PhraseCase {
        utterance: tokens.join(" "),
        command: case.command.clone(),
        target: case.target.clone(),
        number: case.number,
        variant: format!(
            "{}.{}",
            case.variant,
            match method % 3 {
                0 => "delete",
                1 => "substitute",
                _ => "duplicate",
            }
        ),
    })
}

fn drop_command_tokens(tokens: &[String], command_def: &CommandDef) -> Option<usize> {
    let count = command_def.phrase.split_whitespace().count();
    (tokens.len() > count).then_some(count)
}

pub fn ensure() -> Result<Vec<PhraseCase>, String> {
    let dir = root().join("intents");
    let manifest = dir.join("phrases.json");
    if let Ok(text) = fs::read_to_string(&manifest)
        && let Ok(cases) = serde_json::from_str::<Vec<PhraseCase>>(&text)
        && !cases.is_empty()
    {
        return Ok(cases);
    }
    let mut rng = Rng::new(0x5eed_0011);
    let mut clean = Vec::new();
    let target_commands: Vec<&CommandDef> = COMMANDS
        .iter()
        .filter(|def| def.arg == ArgKind::Target)
        .collect();
    for (index, def) in target_commands.iter().enumerate() {
        for offset in 0..2 {
            let target = TARGETS[(index * 3 + offset) % TARGETS.len()];
            clean.push(PhraseCase {
                utterance: format!("{} {}", def.phrase, target),
                command: def.key.to_string(),
                target: Some(target.to_string()),
                number: None,
                variant: "clean".to_string(),
            });
        }
    }
    for (index, (word, value)) in NUMBER_WORDS.iter().enumerate() {
        let utterance = if index % 4 == 3 {
            format!("press {value}")
        } else {
            format!("press {word}")
        };
        clean.push(PhraseCase {
            utterance,
            command: "press".to_string(),
            target: None,
            number: Some(*value),
            variant: "clean".to_string(),
        });
    }
    for def in COMMANDS.iter().filter(|def| def.arg == ArgKind::None) {
        clean.push(PhraseCase {
            utterance: def.phrase.to_string(),
            command: def.key.to_string(),
            target: None,
            number: None,
            variant: "clean".to_string(),
        });
    }
    let mut cases = clean.clone();
    for case in &clean {
        for method in 0..3 {
            if let Some(noisy) = apply_noise(case, method, &mut rng) {
                cases.push(noisy);
            }
        }
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    fs::write(
        &manifest,
        serde_json::to_string_pretty(&cases).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", manifest.display()))?;
    Ok(cases)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_set_has_clean_and_noise_variants() {
        let cases = ensure().unwrap();
        assert!(cases.iter().any(|case| case.variant == "clean"));
        assert!(cases.iter().filter(|case| case.variant != "clean").count() >= 60);
        assert!(cases.iter().all(|case| !case.utterance.is_empty()));
    }
}
