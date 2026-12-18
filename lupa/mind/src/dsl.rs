use std::fmt;

use serde_json::Value;

use crate::daemon::{self, Catalog};
use crate::Grammar;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

impl ScrollDirection {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    WatchClick { prefix: String },
    WatchType { element: u32, prefix: String },
    Click { element: u32 },
    Type { element: u32, text: String },
    Key { modifiers: Vec<String>, key: String },
    Scroll { element: u32, direction: ScrollDirection, amount: u32 },
    WaitText { text: String },
    Delegate { task: String },
    Say { text: String },
    Point { query: String },
    Open { app: String },
    Daemon { name: String, args: String },
    Tool { id: String, on: bool },
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

fn err(message: impl Into<String>) -> ParseError {
    ParseError(message.into())
}

const MODIFIERS: [&str; 4] = ["ctrl", "alt", "shift", "super"];
const NAMED_KEYS: [&str; 23] = [
    "enter", "esc", "escape", "tab", "space", "backspace", "delete", "insert", "home", "end",
    "pageup", "pagedown", "up", "down", "left", "right", "f1", "f2", "f3", "f4", "f5", "f6",
    "f7",
];

fn valid_key(key: &str) -> bool {
    if key.len() == 1 {
        let b = key.as_bytes()[0];
        return b.is_ascii_lowercase() || b.is_ascii_digit();
    }
    if NAMED_KEYS.contains(&key) {
        return true;
    }
    matches!(
        key,
        "f8" | "f9" | "f10" | "f11" | "f12"
    )
}

fn parse_positive(s: &str) -> Result<u32, ParseError> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(err(format!("expected number, got {s:?}")));
    }
    if s.starts_with('0') {
        return Err(err(format!("number must start at 1, got {s:?}")));
    }
    s.parse::<u32>().map_err(|_| err(format!("number out of range: {s:?}")))
}

fn parse_string(input: &str) -> Result<(String, &str), ParseError> {
    let mut chars = input.char_indices();
    match chars.next() {
        Some((_, '"')) => {}
        _ => return Err(err("expected quoted string")),
    }
    let mut out = String::new();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &input[idx + 1..])),
            '\\' => {
                let Some((_, esc)) = chars.next() else {
                    return Err(err("unterminated escape"));
                };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => return Err(err(format!("invalid escape: \\{other}"))),
                }
            }
            c if c.is_control() => return Err(err("control character in string")),
            c => out.push(c),
        }
    }
    Err(err("unterminated string"))
}

fn require_text(text: String) -> Result<String, ParseError> {
    if text.trim().is_empty() {
        return Err(err("text must not be empty"));
    }
    Ok(text)
}

fn require_end(rest: &str) -> Result<(), ParseError> {
    if rest.trim().is_empty() {
        Ok(())
    } else {
        Err(err(format!("unexpected trailing input: {:?}", rest.trim())))
    }
}

fn strip_keyword<'a>(input: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(keyword)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn parse_element_and_rest(rest: &str) -> Result<(u32, &str), ParseError> {
    let Some(after_hash) = rest.strip_prefix('#') else {
        return Err(err("expected element mark like #12"));
    };
    let digits_end = after_hash.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_end == 0 {
        return Err(err("expected element number after #"));
    }
    let element = parse_positive(&after_hash[..digits_end])?;
    let tail = &after_hash[digits_end..];
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return Err(err("expected whitespace after element mark"));
    }
    Ok((element, tail.trim_start()))
}

fn parse_key_chord(rest: &str) -> Result<(Vec<String>, String), ParseError> {
    let chord = rest.trim();
    if chord.is_empty() {
        return Err(err("key requires a chord"));
    }
    if chord.split_whitespace().count() != 1 {
        return Err(err("key chord must be one token"));
    }
    let parts: Vec<String> = chord.split('+').map(|p| p.to_ascii_lowercase()).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(err("empty key chord component"));
    }
    let (last, modifiers_raw) = parts.split_last().unwrap();
    if !valid_key(last) {
        return Err(err(format!("unknown key: {last:?}")));
    }
    let mut modifiers = Vec::with_capacity(modifiers_raw.len());
    for modifier in modifiers_raw {
        if !MODIFIERS.contains(&modifier.as_str()) {
            return Err(err(format!("unknown modifier: {modifier:?}")));
        }
        if modifiers.contains(modifier) {
            return Err(err(format!("duplicate modifier: {modifier:?}")));
        }
        modifiers.push(modifier.clone());
    }
    Ok((modifiers, last.clone()))
}

impl Action {
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        Self::parse_with_catalog(input, None)
    }

    pub fn parse_with_catalog(input: &str, catalog: Option<&Catalog>) -> Result<Self, ParseError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(err("empty action"));
        }
        if input == "done" {
            return Ok(Self::Done);
        }
        if let Some(rest) = strip_keyword(input, "watch") {
            if let Some(rest) = strip_keyword(rest, "click") {
                let (prefix, rest) = parse_string(rest)?;
                require_end(rest)?;
                return Ok(Self::WatchClick { prefix: require_text(prefix)? });
            }
            if let Some(rest) = strip_keyword(rest, "type") {
                let (element, rest) = parse_element_and_rest(rest)?;
                let (prefix, rest) = parse_string(rest)?;
                require_end(rest)?;
                return Ok(Self::WatchType { element, prefix });
            }
            return Err(err("expected watch click or watch type"));
        }
        if let Some(rest) = strip_keyword(input, "click") {
            let (element, rest) = parse_element_and_rest(rest)?;
            require_end(rest)?;
            return Ok(Self::Click { element });
        }
        if let Some(rest) = strip_keyword(input, "type") {
            let (element, rest) = parse_element_and_rest(rest)?;
            let (text, rest) = parse_string(rest)?;
            require_end(rest)?;
            return Ok(Self::Type { element, text: require_text(text)? });
        }
        if let Some(rest) = strip_keyword(input, "key") {
            let (modifiers, key) = parse_key_chord(rest)?;
            return Ok(Self::Key { modifiers, key });
        }
        if let Some(rest) = strip_keyword(input, "scroll") {
            let (element, rest) = parse_element_and_rest(rest)?;
            let (direction_word, rest) = split_word(rest)?;
            let direction = ScrollDirection::parse(direction_word)
                .ok_or_else(|| err(format!("unknown scroll direction: {direction_word:?}")))?;
            let (amount_word, rest) = split_word(rest)?;
            let amount = parse_positive(amount_word)?;
            require_end(rest)?;
            return Ok(Self::Scroll { element, direction, amount });
        }
        if let Some(rest) = strip_keyword(input, "wait") {
            let Some(rest) = strip_keyword(rest, "text") else {
                return Err(err("expected: wait text \"...\""));
            };
            let (text, rest) = parse_string(rest)?;
            require_end(rest)?;
            return Ok(Self::WaitText { text: require_text(text)? });
        }
        if let Some(rest) = strip_keyword(input, "delegate") {
            let (task, rest) = parse_string(rest)?;
            require_end(rest)?;
            return Ok(Self::Delegate { task: require_text(task)? });
        }
        if let Some(rest) = strip_keyword(input, "say") {
            let (text, rest) = parse_string(rest)?;
            require_end(rest)?;
            return Ok(Self::Say { text: require_text(text)? });
        }
        if let Some(rest) = strip_keyword(input, "point") {
            let (query, rest) = parse_string(rest)?;
            require_end(rest)?;
            return Ok(Self::Point { query: require_text(query)? });
        }
        if let Some(rest) = strip_keyword(input, "open") {
            let (app, rest) = parse_string(rest)?;
            require_end(rest)?;
            return Ok(Self::Open { app: require_text(app)? });
        }
        if let Some(rest) = strip_keyword(input, "daemon") {
            let (name, rest) = split_word(rest)?;
            if !daemon::valid_name(name) {
                return Err(err(format!("invalid daemon command name: {name:?}")));
            }
            if rest.trim().is_empty() {
                return Err(err("daemon requires json args"));
            }
            let value: Value = serde_json::from_str(rest.trim())
                .map_err(|error| err(format!("invalid daemon args json: {error}")))?;
            if !value.is_object() {
                return Err(err("daemon args must be a JSON object"));
            }
            let args = serde_json::to_string(&value)
                .map_err(|error| err(format!("invalid daemon args json: {error}")))?;
            if let Some(catalog) = catalog {
                catalog.validate(name, &args).map_err(err)?;
            }
            return Ok(Self::Daemon {
                name: name.to_owned(),
                args,
            });
        }
        if let Some(rest) = strip_keyword(input, "tool") {
            let (id, rest) = split_word(rest)?;
            let mut chars = id.chars();
            let valid_id = chars.next().is_some_and(|first| {
                (first.is_ascii_lowercase() || first.is_ascii_digit())
                    && chars.all(|ch| {
                        ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-'
                    })
            });
            if !valid_id {
                return Err(err(format!("invalid tool id: {id:?}")));
            }
            let (state, rest) = split_word(rest)?;
            let on = match state {
                "on" => true,
                "off" => false,
                _ => return Err(err(format!("expected on or off, got {state:?}"))),
            };
            require_end(rest)?;
            return Ok(Self::Tool {
                id: id.to_owned(),
                on,
            });
        }
        Err(err(format!("unknown action: {input:?}")))
    }
}

fn split_word(input: &str) -> Result<(&str, &str), ParseError> {
    let input = input.trim_start();
    if input.is_empty() {
        return Err(err("missing argument"));
    }
    match input.find(char::is_whitespace) {
        Some(idx) => Ok((&input[..idx], input[idx..].trim_start())),
        None => Ok((input, "")),
    }
}

const KEY_NAMES: &str = r#""enter" | "esc" | "escape" | "tab" | "space" | "backspace" | "delete" | "insert" | "home" | "end" | "pageup" | "pagedown" | "up" | "down" | "left" | "right" | "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12""#;

pub fn action_grammar() -> Grammar {
    action_grammar_with_catalog(None)
}

pub fn action_grammar_with_catalog(catalog: Option<&Catalog>) -> Grammar {
    let daemon_name = catalog
        .and_then(Catalog::grammar_names)
        .unwrap_or_else(|| "[A-Za-z0-9_] [A-Za-z0-9_.-]*".to_owned());
    let gbnf = format!(
        r#"root ::= action
action ::= watch | click | type | key | scroll | wait | delegate | say | point | open | daemon | tool | done
watch ::= "watch click " string | "watch type #" id " " string
click ::= "click #" id
type ::= "type #" id " " string
key ::= "key " chord
scroll ::= "scroll #" id " " direction " " id
wait ::= "wait text " string
delegate ::= "delegate " string
say ::= "say " string
point ::= "point " string
open ::= "open " string
daemon ::= "daemon " daemon-name " " jobject
daemon-name ::= {daemon_name}
tool ::= "tool " tool-id " " onoff
done ::= "done"
tool-id ::= [a-z0-9] [a-z0-9_-]*
onoff ::= "on" | "off"
direction ::= "up" | "down" | "left" | "right"
chord ::= modifier "+" chord | keyname
modifier ::= "ctrl" | "alt" | "shift" | "super"
keyname ::= [a-z0-9] | {KEY_NAMES}
id ::= [1-9] [0-9]*
string ::= "\"" char* "\""
char ::= [^"\\\x00-\x1F] | "\\" ["\\nrt]
jobject ::= "{{" ws (pair (ws "," ws pair)*)? ws "}}"
pair ::= jstring ws ":" ws json
jarray ::= "[" ws (json (ws "," ws json)*)? ws "]"
json ::= jobject | jarray | jstring | jnumber | "true" | "false" | "null"
jstring ::= "\"" jchar* "\""
jchar ::= [^"\\\x00-\x1F] | "\\" ["\\/bfnrt] | "\\u" hex hex hex hex
jnumber ::= "-"? [0-9]+ ("." [0-9]+)?
hex ::= [0-9a-fA-F]
ws ::= " "*
"#
    );
    Grammar(gbnf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_click() {
        assert_eq!(Action::parse("click #12"), Ok(Action::Click { element: 12 }));
        assert_eq!(Action::parse("  click #1  "), Ok(Action::Click { element: 1 }));
    }

    #[test]
    fn parses_type_with_escapes_and_unicode() {
        assert_eq!(
            Action::parse(r#"type #4 "hello \"lupa\"\nline\t\\""#),
            Ok(Action::Type { element: 4, text: "hello \"lupa\"\nline\t\\".to_owned() })
        );
        assert_eq!(
            Action::parse(r#"type #4 "héllo 世界""#),
            Ok(Action::Type { element: 4, text: "héllo 世界".to_owned() })
        );
    }

    #[test]
    fn parses_key_chords() {
        assert_eq!(
            Action::parse("key ctrl+s"),
            Ok(Action::Key { modifiers: vec!["ctrl".to_owned()], key: "s".to_owned() })
        );
        assert_eq!(
            Action::parse("key Ctrl+Shift+Enter"),
            Ok(Action::Key {
                modifiers: vec!["ctrl".to_owned(), "shift".to_owned()],
                key: "enter".to_owned(),
            })
        );
        assert_eq!(
            Action::parse("key escape"),
            Ok(Action::Key { modifiers: vec![], key: "escape".to_owned() })
        );
        assert_eq!(
            Action::parse("key f12"),
            Ok(Action::Key { modifiers: vec![], key: "f12".to_owned() })
        );
    }

    #[test]
    fn parses_scroll_all_directions() {
        for (word, direction) in [
            ("up", ScrollDirection::Up),
            ("down", ScrollDirection::Down),
            ("left", ScrollDirection::Left),
            ("right", ScrollDirection::Right),
        ] {
            assert_eq!(
                Action::parse(&format!("scroll #7 {word} 3")),
                Ok(Action::Scroll { element: 7, direction, amount: 3 })
            );
        }
    }

    #[test]
    fn parses_wait_delegate_say_done() {
        assert_eq!(
            Action::parse(r#"wait text "Saved""#),
            Ok(Action::WaitText { text: "Saved".to_owned() })
        );
        assert_eq!(
            Action::parse(r#"delegate "fix the failing tests""#),
            Ok(Action::Delegate { task: "fix the failing tests".to_owned() })
        );
        assert_eq!(
            Action::parse(r#"say "Done, saved the file""#),
            Ok(Action::Say { text: "Done, saved the file".to_owned() })
        );
        assert_eq!(
            Action::parse(r#"point "Save""#),
            Ok(Action::Point { query: "Save".to_owned() })
        );
        assert_eq!(
            Action::parse(r#"open "text editor""#),
            Ok(Action::Open { app: "text editor".to_owned() })
        );
        assert_eq!(
            Action::parse("tool draw on"),
            Ok(Action::Tool { id: "draw".to_owned(), on: true })
        );
        assert_eq!(
            Action::parse("tool draw off"),
            Ok(Action::Tool { id: "draw".to_owned(), on: false })
        );
        assert_eq!(Action::parse("done"), Ok(Action::Done));
    }

    #[test]
    fn rejects_malformed_input() {
        for bad in [
            "",
            "   ",
            "bogus",
            "CLICK #1",
            "click",
            "click 12",
            "click #",
            "click #0",
            "click #01",
            "click #-1",
            "click #12 extra",
            "click #12x",
            "type #4",
            "type #4 \"unterminated",
            "type #4 \"\"",
            "type #4 \"   \"",
            "type #4 \"bad\\q\"",
            "type #4 \"raw\nnewline\"",
            "type #4 no-quotes",
            "key",
            "key ctrl",
            "key ctrl+ctrl+s",
            "key ctrl+s+",
            "key ctrl++s",
            "key hyper+s",
            "key ctrl+s t",
            "scroll #7 down 0",
            "scroll #7 down",
            "scroll #7 side 3",
            "scroll #7 down 3 extra",
            "watch click \"\"",
            "watch type #0 \"\"",
            "watch type #1 \"\" now",
            "watch key enter",
            "wait text",
            "wait text \"\"",
            "wait text \"Saved\" now",
            "delegate \"\"",
            "delegate",
            "say \"ok\" extra",
            "say",
            "point \"\"",
            "point \"Save\" extra",
            "point Save",
            "point",
            "open \"\"",
            "open \"Editor\" extra",
            "open Editor",
            "open",
            "tool",
            "tool draw",
            "tool draw maybe",
            "tool Draw on",
            "tool draw on extra",
            "done now",
        ] {
            assert!(Action::parse(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn grammar_mentions_every_action() {
        let grammar = action_grammar();
        let gbnf = grammar.as_str();
        assert!(gbnf.starts_with("root ::= action\n"));
        for keyword in ["watch", "click", "type", "key", "scroll", "wait", "delegate", "say", "point", "open", "daemon", "tool", "done"] {
            assert!(gbnf.contains(&format!("\"{keyword}")), "missing {keyword}");
        }
        assert!(gbnf.contains("[1-9] [0-9]*"));
        assert!(gbnf.contains("[^\"\\\\\\x00-\\x1F]"));
    }

    #[test]
    fn parses_daemon_action_and_rejects_unknown_with_catalog() {
        let action = Action::parse(r#"daemon audio.volume {"id": 1, "level": 0.3}"#).unwrap();
        assert_eq!(
            action,
            Action::Daemon {
                name: "audio.volume".to_owned(),
                args: r#"{"id":1,"level":0.3}"#.to_owned(),
            }
        );
        assert!(Action::parse(r#"daemon audio.volume []"#).is_err());
        assert!(Action::parse("daemon audio.volume").is_err());
        assert!(Action::parse(r#"daemon audio.volume {"id":1"#).is_err());

        let catalog = Catalog::from_json(&serde_json::json!({
            "catalog": [{
                "name": "audio.volume",
                "summary": "Set a node volume",
                "args": {"id": "integer", "level": "number:0..1"},
                "safety": "safe"
            }]
        }))
        .unwrap();
        assert_eq!(
            Action::parse_with_catalog(r#"daemon audio.volume {"id":1,"level":0.3}"#, Some(&catalog)),
            Ok(Action::Daemon {
                name: "audio.volume".to_owned(),
                args: r#"{"id":1,"level":0.3}"#.to_owned(),
            })
        );
        assert!(Action::parse_with_catalog(r#"daemon audio.volume {"id":1,"level":2}"#, Some(&catalog)).is_err());
        assert!(Action::parse_with_catalog(r#"daemon audio.missing {}"#, Some(&catalog)).is_err());
    }

    #[test]
    fn grammar_constrains_daemon_names_with_catalog() {
        let catalog = Catalog::from_json(&serde_json::json!({
            "catalog": [
                {"name": "audio.volume", "summary": "Set volume", "args": {"id": "integer"}, "safety": "safe"},
                {"name": "workspaces.focus", "summary": "Focus workspace", "args": {"focus": "integer"}, "safety": "safe"}
            ]
        }))
        .unwrap();
        let grammar = action_grammar_with_catalog(Some(&catalog));
        let text = grammar.as_str();
        assert!(text.contains(r#""audio.volume" | "workspaces.focus""#), "{text}");
        assert!(text.contains("daemon ::= \"daemon \" daemon-name \" \" jobject"));
        crate::validate_grammar(text).expect("catalog grammar");
    }
}
