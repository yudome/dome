use std::collections::BTreeSet;
use std::fs;

use lupa_agent::APP_COMMANDS;
use lupa_intents::{ArgSpec, LanguagePack};
use serde::{Deserialize, Serialize};

use super::root;
use crate::audio::Rng;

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

const TEXTS: &[&str] = &["hello world", "save", "settings", "open settings"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PhraseCase {
    pub utterance: String,
    pub command: String,
    pub target: Option<String>,
    pub number: Option<u32>,
    #[serde(default)]
    pub text: Option<String>,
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

fn phrase_token_count(case: &PhraseCase) -> usize {
    let pack = LanguagePack::english();
    let tokens: Vec<String> = case
        .utterance
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    let Some(command) = APP_COMMANDS.iter().find(|command| command.key == case.command) else {
        return 1;
    };
    let mut best = 1;
    for phrase in pack.phrases_for(command.key) {
        let words: Vec<String> = phrase
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        if !words.is_empty()
            && words.len() <= tokens.len()
            && words.iter().zip(&tokens).all(|(a, b)| a == b)
        {
            best = best.max(words.len());
        }
    }
    best
}

fn apply_noise(case: &PhraseCase, method: usize, rng: &mut Rng) -> Option<PhraseCase> {
    let mut tokens: Vec<String> = case.utterance.split_whitespace().map(str::to_string).collect();
    let prefix = phrase_token_count(case);
    let mut candidates: Vec<usize> = Vec::new();
    let phrase = tokens
        .get(..prefix.min(tokens.len()))
        .unwrap_or_default()
        .join(" ");
    if phrase.len() >= 4 {
        candidates.push(0);
    }
    if (case.target.is_some() || case.number.is_some() || case.text.is_some())
        && tokens.len() > prefix
    {
        candidates.push(prefix);
    }
    if candidates.is_empty() {
        return None;
    }
    let slot = candidates[(rng.next_u64() as usize) % candidates.len()];
    let word = tokens.get(slot)?.clone();
    let edited = match method % 3 {
        0 => edit_delete(&word, rng),
        1 => edit_substitute(&word, rng),
        _ => edit_duplicate(&word, rng),
    }?;
    tokens[slot] = edited;
    let mut noisy = PhraseCase {
        utterance: tokens.join(" "),
        command: case.command.clone(),
        target: case.target.clone(),
        number: case.number,
        text: case.text.clone(),
        variant: format!(
            "{}.{}",
            case.variant,
            match method % 3 {
                0 => "delete",
                1 => "substitute",
                _ => "duplicate",
            }
        ),
    };
    if slot >= prefix && case.text.is_some() {
        noisy.text = Some(tokens[prefix..].join(" "));
    }
    Some(noisy)
}

fn clean_case(
    utterance: String,
    command: &str,
    target: Option<&str>,
    number: Option<u32>,
    text: Option<&str>,
) -> PhraseCase {
    PhraseCase {
        utterance,
        command: command.to_string(),
        target: target.map(str::to_string),
        number,
        text: text.map(str::to_string),
        variant: "clean".to_string(),
    }
}

pub fn ensure() -> Result<Vec<PhraseCase>, String> {
    let dir = root().join("intents");
    let manifest = dir.join("phrases.json");
    let expected_keys: BTreeSet<&str> = APP_COMMANDS
        .iter()
        .filter(|command| command.kind.is_some())
        .map(|command| command.key)
        .collect();
    if let Ok(text) = fs::read_to_string(&manifest)
        && let Ok(cases) = serde_json::from_str::<Vec<PhraseCase>>(&text)
        && !cases.is_empty()
    {
        let keys: BTreeSet<&str> = cases.iter().map(|case| case.command.as_str()).collect();
        if keys == expected_keys {
            return Ok(cases);
        }
    }
    let mut rng = Rng::new(0x5eed_0011);
    let pack = LanguagePack::english();
    let mut clean = Vec::new();
    for (index, command) in APP_COMMANDS
        .iter()
        .filter(|command| command.kind.is_some())
        .enumerate()
    {
        let phrases: Vec<String> = pack
            .phrases_for(command.key)
            .map(str::to_owned)
            .collect();
        let phrases = if phrases.is_empty() {
            vec![command.key.to_owned()]
        } else {
            phrases
        };
        match command.arg {
            ArgSpec::Target => {
                for (offset, phrase) in phrases.iter().enumerate() {
                    for variant in 0..2 {
                        let target = TARGETS[(index * 3 + offset * 2 + variant) % TARGETS.len()];
                        clean.push(clean_case(
                            format!("{phrase} {target}"),
                            command.key,
                            Some(target),
                            None,
                            None,
                        ));
                    }
                }
            }
            ArgSpec::Number => {
                for (position, (word, value)) in NUMBER_WORDS.iter().enumerate() {
                    let phrase = &phrases[position % phrases.len()];
                    let spoken = if position % 4 == 3 {
                        value.to_string()
                    } else {
                        (*word).to_string()
                    };
                    clean.push(clean_case(
                        format!("{phrase} {spoken}"),
                        command.key,
                        None,
                        Some(*value),
                        None,
                    ));
                }
            }
            ArgSpec::Text => {
                let texts: &[&str] = if command.key == "scroll" {
                    &["up", "down 2", "left 3", "right 4"]
                } else {
                    TEXTS
                };
                for (offset, phrase) in phrases.iter().enumerate() {
                    if command.key == "scroll" {
                        for text in texts {
                            clean.push(clean_case(
                                format!("{phrase} {text}"),
                                command.key,
                                None,
                                None,
                                Some(text),
                            ));
                        }
                        continue;
                    }
                    for variant in 0..2 {
                        let text = texts[(index + offset + variant) % texts.len()];
                        clean.push(clean_case(
                            format!("{phrase} {text}"),
                            command.key,
                            None,
                            None,
                            Some(text),
                        ));
                    }
                }
            }
            ArgSpec::None => {
                for phrase in &phrases {
                    clean.push(clean_case(
                        phrase.clone(),
                        command.key,
                        None,
                        None,
                        None,
                    ));
                }
            }
        }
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
