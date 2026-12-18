use std::fmt::Write as _;

use crate::{Error, Kind, MemoryRecord, Result, Source, Status};

pub(crate) struct MdEntry {
    pub kind: Kind,
    pub status: Status,
    pub source: Source,
    pub text: String,
    pub user: Option<String>,
    pub subject: Option<String>,
    pub predicate: Option<String>,
    pub object: Option<String>,
    pub importance: f32,
    pub confidence: f32,
    pub pinned: bool,
    pub valid_from: Option<i64>,
    pub valid_to: Option<i64>,
    pub recorded_at: Option<i64>,
}

fn opt(v: Option<&str>) -> Option<String> {
    v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

pub(crate) fn render(records: &[MemoryRecord]) -> String {
    let mut out = String::new();
    for rec in records {
        let _ = writeln!(out, "---");
        let _ = writeln!(out, "id: {}", rec.id);
        let _ = writeln!(out, "kind: {}", rec.kind.as_str());
        let _ = writeln!(out, "status: {}", rec.status.as_str());
        let _ = writeln!(out, "source: {}", rec.source.as_str());
        let _ = writeln!(out, "importance: {}", rec.importance);
        let _ = writeln!(out, "confidence: {}", rec.confidence);
        let _ = writeln!(out, "pinned: {}", rec.pinned);
        let _ = writeln!(out, "user: {}", rec.user.as_deref().unwrap_or(""));
        let _ = writeln!(
            out,
            "subject: {}",
            rec.subject.as_deref().unwrap_or("")
        );
        let _ = writeln!(
            out,
            "predicate: {}",
            rec.predicate.as_deref().unwrap_or("")
        );
        let _ = writeln!(out, "object: {}", rec.object.as_deref().unwrap_or(""));
        let _ = writeln!(
            out,
            "valid_from: {}",
            rec.valid_from.map(|v| v.to_string()).unwrap_or_default()
        );
        let _ = writeln!(
            out,
            "valid_to: {}",
            rec.valid_to.map(|v| v.to_string()).unwrap_or_default()
        );
        let _ = writeln!(out, "recorded_at: {}", rec.recorded_at);
        let _ = writeln!(out, "updated_at: {}", rec.updated_at);
        let _ = writeln!(out, "content_hash: {}", rec.content_hash);
        let _ = writeln!(out, "---");
        let _ = writeln!(out, "{}", rec.text);
        let _ = writeln!(out);
    }
    out
}

pub(crate) fn parse(content: &str) -> Result<Vec<MdEntry>> {
    let mut entries = Vec::new();
    let mut lines = content.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim() != "---" {
            continue;
        }
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut closed = false;
        for l in lines.by_ref() {
            if l.trim() == "---" {
                closed = true;
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                fields.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        if !closed {
            return Err(Error::Invalid("unterminated frontmatter".into()));
        }
        let mut body_lines = Vec::new();
        while let Some(&l) = lines.peek() {
            if l.trim() == "---" {
                break;
            }
            body_lines.push(lines.next().unwrap_or_default());
        }
        let text = body_lines.join("\n").trim().to_string();
        let get = |key: &str| -> Option<&str> {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        if text.is_empty() {
            continue;
        }
        let kind = get("kind")
            .and_then(Kind::parse)
            .ok_or_else(|| Error::Invalid("markdown memory missing kind".into()))?;
        let status = get("status")
            .and_then(Status::parse)
            .unwrap_or(Status::Active);
        let source = get("source").and_then(Source::parse).unwrap_or(Source::Import);
        let importance = get("importance")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.5);
        let confidence = get("confidence")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.7);
        let pinned = get("pinned").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let valid_from = get("valid_from").and_then(|v| v.parse::<i64>().ok());
        let valid_to = get("valid_to").and_then(|v| v.parse::<i64>().ok());
        let recorded_at = get("recorded_at").and_then(|v| v.parse::<i64>().ok());
        entries.push(MdEntry {
            kind,
            status,
            source,
            text,
            user: opt(get("user")),
            subject: opt(get("subject")),
            predicate: opt(get("predicate")),
            object: opt(get("object")),
            importance,
            confidence,
            pinned,
            valid_from,
            valid_to,
            recorded_at,
        });
    }
    Ok(entries)
}
