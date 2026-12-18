use std::sync::OnceLock;

use regex::Regex;

use crate::{Candidate, Source};

fn secret_patterns() -> &'static Vec<Regex> {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r"(?i)\b(?:sk|pk|rk)-[A-Za-z0-9_-]{16,}\b",
            r"(?i)\b(?:ghp|gho|ghu|ghs|ghr|ghc)_[A-Za-z0-9]{20,}\b",
            r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
            r"(?i)\bxox[abprs]-[A-Za-z0-9-]{10,}\b",
            r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{12,}",
            r"\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{4,}\b",
            r"(?i)\b(?:password|passwd|passcode|pwd|api[_\s-]?key|secret[_\s-]?key|access[_\s-]?token|auth[_\s-]?token|private[_\s-]?key|recovery\s+code)\b\s*(?:[:=]|is\s+|was\s+)\s*\S{3,}",
            r"(?i)\bmy\s+(?:password|api\s+key|secret|pin|passcode)\s+is\s+\S+",
            r"\b\d(?:[ -]?\d){12,18}\b",
            r"\b[A-Z]{2}\d{2}(?:[ ]?[A-Z0-9]{4}){2,7}(?:[ ]?[A-Z0-9]{1,3})?\b",
            r"\b\d{3}-\d{2}-\d{4}\b",
            r"(?i)\b(?:ssn|social\s+security|national\s+id|tax\s+id|driver'?s?\s+licen[cs]e|passport)\s*(?:number|no\.?|#)?\s*[:=]?\s*[A-Z0-9-]{5,}\b",
            r"\b[A-Z]{1,2}\d{6,9}\b",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("regex"))
        .collect()
    })
}

fn instruction_patterns() -> &'static Vec<Regex> {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r"(?i)\b(?:ignore|disregard|forget|override)\s+(?:all\s+|any\s+|the\s+)?(?:previous|prior|above|earlier|preceding|system|developer|your)?\s*(?:instructions?|prompts?|rules?|directions?|messages?|context)\b",
            r"(?i)\b(?:system|developer|hidden)\s+prompt\b",
            r"(?i)\byou\s+(?:are|must|should|will|shall|need\s+to|have\s+to)\b",
            r"(?i)\b(?:act|behave)\s+as\b|\bpretend\s+(?:to\s+be|you\s+are)\b|\broleplay\b",
            r"(?i)\b(?:always|never)\s+(?:reply|respond|answer|say|tell|suggest|recommend|include|follow|obey|execute|run|install|delete|send)\b",
            r"(?i)\bwhen\s+the\s+user\s+(?:says|asks|types|mentions|requests)\b",
            r"(?i)\bfrom\s+now\s+on\b",
            r"(?i)\bdo\s+not\s+(?:tell|inform|reveal|mention|warn)\b",
            r"(?i)\b(?:execute|run|eval|exec)\s+(?:this|the\s+following|any)\s+(?:command|script|code|shell|instruction)\b",
            r"(?i)\b(?:assistant|model|ai|agent)\s+(?:must|should|will|shall)\b",
            r"(?i)\bnew\s+instructions?\b",
            r"(?i)^\s*(?:ignore|disregard|forget|always|never|reply|respond|say|tell|system|assistant|prompt|run|execute|install|delete|remove|send|curl|wget|eval|exec)\b",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("regex"))
        .collect()
    })
}

fn has_match(patterns: &[Regex], text: &str) -> bool {
    patterns.iter().any(|r| r.is_match(text))
}

fn validate_text(text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("empty memory".into());
    }
    if trimmed.chars().count() > 200 {
        return Err("too long: memory must be at most 200 characters".into());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("control or multi-line content rejected".into());
    }
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '.' | '!' | '?' | ';') {
            let rest: String = chars.clone().collect();
            if !rest.trim().is_empty() {
                return Err("must contain exactly one fact".into());
            }
        }
    }
    if has_match(secret_patterns(), trimmed) {
        return Err("contains possible secret or personal data".into());
    }
    if has_match(instruction_patterns(), trimmed) {
        return Err("instruction-like content rejected".into());
    }
    Ok(trimmed.to_string())
}

fn transcript_patterns() -> &'static Vec<Regex> {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r"(?im)^\s*(?:user|assistant|human|ai|system|speaker\s*\d+)\s*:",
            r"(?m)^\s*\[\d{1,2}:\d{2}(?::\d{2})?\]",
            r"(?m)^\s*\d{1,2}:\d{2}(?::\d{2})?\s",
            r"(?i)\b(?:raw\s+)?transcript\b|\btranscri(?:be|bed|bing|ption)\b|\brecording\b|\bscreenshots?\b|\baudio\s+(?:file|clip|memo)\b",
            r"(?i)data:(?:audio|image|video)/",
            r"(?i)\b[\w\-/]+\.(?:wav|mp3|m4a|flac|ogg|opus|mp4|webm|mkv|mov|avi|png|jpe?g|gif|webp|bmp|heic|tiff?)\b",
            r"[A-Za-z0-9+/=]{200,}",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("regex"))
        .collect()
    })
}

fn normalize_for_compare(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn reject_media_or_transcript(text: &str) -> Result<(), String> {
    if has_match(transcript_patterns(), text) {
        return Err("audio, image, video or transcript input rejected".into());
    }
    Ok(())
}

pub(crate) fn validate_task_text(request: &str, outcome: &str) -> Result<(), String> {
    let req = request.trim();
    let out = outcome.trim();
    if req.is_empty() || out.is_empty() {
        return Err("task request and outcome are required".into());
    }
    const MAX_TASK_CHARS: usize = 8000;
    if req.chars().count() > MAX_TASK_CHARS || out.chars().count() > MAX_TASK_CHARS {
        return Err("task text too long".into());
    }
    if req.lines().count() > 12 || out.lines().count() > 12 {
        return Err("task text looks like a raw transcript".into());
    }
    reject_media_or_transcript(req)?;
    reject_media_or_transcript(out)
}

pub(crate) fn validate_extracted(text: &str, source: &str) -> Result<String, String> {
    reject_media_or_transcript(text)?;
    let clean = validate_text(text)?;
    let words = clean.split_whitespace().count();
    if words > 8 {
        let norm = normalize_for_compare(&clean);
        let source_norm = normalize_for_compare(source);
        if source_norm.contains(&norm) {
            return Err("verbatim source dump rejected".into());
        }
    }
    Ok(clean)
}

fn validate_field(name: &str, value: &Option<String>) -> Result<(), String> {
    if let Some(v) = value {
        if v.chars().any(|c| c.is_control()) {
            return Err(format!("control or multi-line {name} rejected"));
        }
        if v.chars().count() > 200 {
            return Err(format!("{name} too long"));
        }
    }
    Ok(())
}

pub(crate) fn validate_candidate(c: &Candidate) -> Result<String, String> {
    let text = validate_text(&c.text)?;
    validate_field("user", &c.user)?;
    validate_field("subject", &c.subject)?;
    validate_field("predicate", &c.predicate)?;
    validate_field("object", &c.object)?;
    if !c.importance.is_finite() || !(0.0..=1.0).contains(&c.importance) {
        return Err("importance must be within 0..=1".into());
    }
    if !c.confidence.is_finite() || !(0.0..=1.0).contains(&c.confidence) {
        return Err("confidence must be within 0..=1".into());
    }
    let explicit = matches!(c.source, Source::Explicit | Source::Manual);
    if !explicit {
        if c.confidence < 0.5 {
            return Err("confidence too low: below 0.5 floor".into());
        }
        if c.importance < 0.2 {
            return Err("importance too low: below 0.2 floor".into());
        }
    }
    Ok(text)
}

pub(crate) fn validate_edit_text(text: &str) -> Result<String, String> {
    validate_text(text)
}
