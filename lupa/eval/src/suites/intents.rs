use lupa_intents::{
    ArgSpec, Command, CommandId, LanguagePack, Matcher, Phrase, Registry, Source, VocabKind,
    VocabRef, Vocabulary,
};

use super::{Skip, SuiteOutput, SuiteResult};
use crate::dataset::intents::{self, ArgKind, COMMANDS, TARGETS};

fn arg_spec(kind: ArgKind) -> ArgSpec {
    match kind {
        ArgKind::None => ArgSpec::None,
        ArgKind::Target => ArgSpec::Target,
        ArgKind::Number => ArgSpec::Number,
    }
}

pub fn run() -> SuiteResult {
    let cases = intents::ensure().map_err(|e| Skip::new(format!("intents dataset: {e}")))?;
    let pack = LanguagePack::english();
    let mut registry = Registry::new();
    let mut command_ids: Vec<(&'static str, CommandId)> = Vec::new();
    for (index, def) in COMMANDS.iter().enumerate() {
        let id = CommandId((index + 1) as u32);
        let mut command = Command::new(def.key, arg_spec(def.arg), Source::Core);
        command.phrases.push(Phrase::new("en", def.phrase));
        registry.insert(id, command);
        command_ids.push((def.key, id));
    }
    let mut vocab = Vocabulary::new();
    let mut target_refs: Vec<(&'static str, VocabRef)> = Vec::new();
    for target in TARGETS {
        let reference = vocab.insert(target, VocabKind::Ocr, &pack);
        target_refs.push((target, reference));
    }
    let mut correct = 0usize;
    let mut clean_correct = 0usize;
    let mut clean_total = 0usize;
    let mut noisy_correct = 0usize;
    let mut noisy_total = 0usize;
    let mut misses: Vec<String> = Vec::new();
    for case in &cases {
        let expected_id = command_ids
            .iter()
            .find(|(key, _)| *key == case.command)
            .map(|(_, id)| *id)
            .ok_or_else(|| Skip::new(format!("unknown command {}", case.command)))?;
        let mut matcher = Matcher::new();
        let _ = matcher.revise(&case.utterance, &pack, &vocab, &registry);
        let matched = matcher.last();
        let ok = matched.is_some_and(|found| {
            if !found.unambiguous || found.command != expected_id {
                return false;
            }
            match (&case.target, case.number) {
                (Some(target), _) => {
                    let expected_ref = target_refs
                        .iter()
                        .find(|(text, _)| *text == target.as_str())
                        .map(|(_, reference)| *reference);
                    expected_ref.is_some() && found.target == expected_ref
                }
                (None, Some(number)) => found.number == Some(number) && found.target.is_none(),
                (None, None) => found.target.is_none() && found.number.is_none(),
            }
        });
        if case.variant == "clean" {
            clean_total += 1;
            if ok {
                clean_correct += 1;
            }
        } else {
            noisy_total += 1;
            if ok {
                noisy_correct += 1;
            }
        }
        if ok {
            correct += 1;
        } else if misses.len() < 8 {
            misses.push(format!("{:?}({})", case.utterance, case.variant));
        }
    }
    let accuracy = if cases.is_empty() {
        0.0
    } else {
        correct as f64 / cases.len() as f64
    };
    let mut out = SuiteOutput::new(cases.len());
    out.push(
        "intents.fast_path_accuracy",
        accuracy,
        cases.len(),
        Some(format!(
            "clean={clean_correct}/{clean_total} noisy={noisy_correct}/{noisy_total} total={correct}/{} misses={misses:?}",
            cases.len()
        )),
    );
    Ok(out)
}
