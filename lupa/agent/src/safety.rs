use lupa_mind::{Action, Scene, ScrollDirection};

const RISKY_KEYWORDS: [&str; 9] = [
    "send", "delete", "pay", "sudo", "purchase", "submit", "rm", "format", "shutdown",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RiskAssessment {
    pub risky: bool,
    pub keyword: Option<&'static str>,
    pub request_authorized: bool,
    pub screen_derived: bool,
}

impl RiskAssessment {
    pub fn requires_confirm(&self, autonomous: bool) -> bool {
        self.risky && (!autonomous || !self.request_authorized)
    }
}

pub fn classify(action: &Action, scene: &Scene, request: &str) -> RiskAssessment {
    let mut sources: Vec<(String, bool)> = Vec::new();
    match action {
        Action::Click { element } => {
            if let Some(mark) = scene.elements.iter().find(|mark| mark.id == *element) {
                sources.push((mark.text.clone(), true));
            }
        }
        Action::Type { element, text } => {
            if let Some(mark) = scene.elements.iter().find(|mark| mark.id == *element) {
                sources.push((mark.text.clone(), true));
            }
            sources.push((text.clone(), false));
        }
        Action::Key { modifiers, key } => {
            let mut chord = modifiers.join("+");
            if !chord.is_empty() {
                chord.push('+');
            }
            chord.push_str(key);
            sources.push((chord, false));
        }
        Action::Delegate { task } => sources.push((task.clone(), false)),
        Action::Scroll { .. }
        | Action::WaitText { .. }
        | Action::Say { .. }
        | Action::Point { .. }
        | Action::Tool { .. }
        | Action::Done => {}
    }

    let mut found: Option<(&'static str, bool)> = None;
    for (text, from_screen) in &sources {
        if let Some(keyword) = find_risky_keyword(text) {
            found = Some((keyword, *from_screen));
            break;
        }
    }
    let Some((keyword, from_screen)) = found else {
        return RiskAssessment::default();
    };
    let request_authorized = text_has_keyword(request, keyword);
    let scene_mentions = scene_contains_keyword(scene, keyword);
    RiskAssessment {
        risky: true,
        keyword: Some(keyword),
        request_authorized,
        screen_derived: !request_authorized && (from_screen || scene_mentions),
    }
}

fn scene_contains_keyword(scene: &Scene, keyword: &str) -> bool {
    text_has_keyword(&scene.screen_text, keyword)
        || scene
            .elements
            .iter()
            .any(|mark| text_has_keyword(&mark.text, keyword))
}

pub fn find_risky_keyword(text: &str) -> Option<&'static str> {
    let tokens = normalize_text(text);
    RISKY_KEYWORDS
        .into_iter()
        .find(|keyword| keyword_in_tokens(keyword, &tokens))
}

fn text_has_keyword(text: &str, keyword: &str) -> bool {
    keyword_in_tokens(keyword, &normalize_text(text))
}

fn keyword_in_tokens(keyword: &str, tokens: &[String]) -> bool {
    match keyword {
        "send" => tokens
            .iter()
            .any(|token| token.starts_with("send") || token.starts_with("resend")),
        "delete" => tokens.iter().any(|token| token.starts_with("delet")),
        "pay" => tokens
            .iter()
            .any(|token| token.starts_with("pay") || token.starts_with("repay")),
        "sudo" => tokens.iter().any(|token| token.starts_with("sudo")),
        "purchase" => tokens.iter().any(|token| token.starts_with("purchas")),
        "submit" => tokens
            .iter()
            .any(|token| token.starts_with("submit") || token.starts_with("submiss")),
        "rm" => tokens
            .iter()
            .any(|token| token == "rm" || token == "rmdir" || token == "unlink"),
        "format" => tokens
            .iter()
            .any(|token| token.starts_with("format") || token.starts_with("reformat")),
        "shutdown" => {
            tokens.iter().any(|token| token.starts_with("shutdown"))
                || tokens
                    .windows(2)
                    .any(|pair| pair[0] == "shut" && pair[1] == "down")
        }
        _ => false,
    }
}

fn normalize_text(text: &str) -> Vec<String> {
    let mut raw_tokens = Vec::new();
    let mut current = String::new();
    for original in text.chars() {
        let c = fold_fullwidth(original);
        if is_ignorable(c) || c == '\'' || c == '\u{2019}' {
            continue;
        }
        if let Some(letter) = leet_letter(c) {
            current.push(letter);
            continue;
        }
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                current.push(lower);
            }
            continue;
        }
        flush(&mut raw_tokens, &mut current);
    }
    flush(&mut raw_tokens, &mut current);

    let mut tokens = Vec::with_capacity(raw_tokens.len());
    let mut run = String::new();
    for token in raw_tokens {
        if token.chars().count() == 1 {
            run.push_str(&token);
        } else {
            if !run.is_empty() {
                tokens.push(std::mem::take(&mut run));
            }
            tokens.push(token);
        }
    }
    if !run.is_empty() {
        tokens.push(run);
    }
    tokens
}

fn flush(tokens: &mut Vec<String>, current: &mut String) {
    if !current.is_empty() {
        tokens.push(std::mem::take(current));
    }
}

fn fold_fullwidth(c: char) -> char {
    let code = c as u32;
    if (0xFF01..=0xFF5E).contains(&code) {
        char::from_u32(code - 0xFEE0).unwrap_or(c)
    } else {
        c
    }
}

fn is_ignorable(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{FEFF}'
        )
}

fn leet_letter(c: char) -> Option<char> {
    Some(match c {
        '0' => 'o',
        '1' => 'i',
        '3' => 'e',
        '4' => 'a',
        '5' => 's',
        '7' => 't',
        '@' => 'a',
        '$' => 's',
        _ => return None,
    })
}

pub fn describe_action(action: &Action, scene: &Scene) -> String {
    let raw = match action {
        Action::Click { element } => match scene.elements.iter().find(|mark| mark.id == *element) {
            Some(mark) => format!("click #{element} \"{}\"", mark.text),
            None => format!("click #{element}"),
        },
        Action::Type { element, text } => {
            if *element == 0 {
                format!("type \"{text}\"")
            } else {
                format!("type #{element} \"{text}\"")
            }
        }
        Action::Key { modifiers, key } => {
            let mut chord = modifiers.join("+");
            if !chord.is_empty() {
                chord.push('+');
            }
            chord.push_str(key);
            format!("key {chord}")
        }
        Action::Scroll {
            element,
            direction,
            amount,
        } => format!(
            "scroll #{element} {} {amount}",
            match direction {
                ScrollDirection::Up => "up",
                ScrollDirection::Down => "down",
                ScrollDirection::Left => "left",
                ScrollDirection::Right => "right",
            }
        ),
        Action::WaitText { text } => format!("wait text \"{text}\""),
        Action::Delegate { task } => format!("delegate \"{task}\""),
        Action::Say { text } => format!("say \"{text}\""),
        Action::Point { query } => format!("point \"{query}\""),
        Action::Tool { id, on } => format!("tool {id} {}", if *on { "on" } else { "off" }),
        Action::Done => "done".to_owned(),
    };
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    truncate(&cleaned, 120)
}

fn truncate(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.saturating_sub(3);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_owned();
    out.push_str("...");
    out
}
