use lupa_eyes::ElementKind;
use lupa_eyes::a11y::{A11yNode, A11ySnapshot};
use lupa_mind::{Action, DaemonCatalog, DaemonSafety, Scene, ScrollDirection};

use crate::types::Observation;

const RISKY_KEYWORDS: [&str; 17] = [
    "send",
    "delete",
    "pay",
    "sudo",
    "purchase",
    "submit",
    "rm",
    "format",
    "shutdown",
    "buy",
    "checkout",
    "order",
    "remove",
    "erase",
    "discard",
    "unsubscribe",
    "transfer",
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
        self.risky && (!autonomous || !self.request_authorized || self.screen_derived)
    }
}

pub trait RiskView {
    fn scene(&self) -> &Scene;
    fn focused_composer(&self) -> bool;
}

impl RiskView for Scene {
    fn scene(&self) -> &Scene {
        self
    }

    fn focused_composer(&self) -> bool {
        false
    }
}

impl RiskView for Observation {
    fn scene(&self) -> &Scene {
        &self.scene
    }

    fn focused_composer(&self) -> bool {
        self.focused_composer
    }
}

pub fn classify(action: &Action, view: &impl RiskView, request: &str) -> RiskAssessment {
    classify_with_origin(action, view, Some(request), None)
}

pub fn classify_with_daemon(
    action: &Action,
    view: &impl RiskView,
    request: &str,
    catalog: Option<&DaemonCatalog>,
) -> RiskAssessment {
    classify_with_origin(action, view, Some(request), catalog)
}

pub fn classify_with_origin(
    action: &Action,
    view: &impl RiskView,
    origin: Option<&str>,
    catalog: Option<&DaemonCatalog>,
) -> RiskAssessment {
    let scene = view.scene();
    if let Action::Daemon { name, args } = action
        && matches!(
            catalog.and_then(|catalog| catalog.effective_safety_json(name, args)),
            Some(DaemonSafety::Confirm)
        )
    {
        return RiskAssessment {
            risky: true,
            keyword: Some("daemon"),
            request_authorized: false,
            screen_derived: true,
        };
    }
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
            sources.push((chord_text(modifiers, key), false));
        }
        Action::Delegate { task } => sources.push((task.clone(), false)),
        Action::Daemon { name, args } => {
            sources.push((name.clone(), false));
            sources.push((args.clone(), false));
        }
        Action::Scroll { .. }
        | Action::WaitText { .. }
        | Action::Say { .. }
        | Action::Point { .. }
        | Action::Open { .. }
        | Action::Tool { .. }
        | Action::WatchClick { .. }
        | Action::WatchType { .. }
        | Action::Done => {}
    }

    for (text, from_screen) in &sources {
        if let Some(keyword) = find_risky_keyword(text) {
            return plain_risk(keyword, *from_screen, scene, origin);
        }
    }
    if destructive_close(action, scene) {
        return forced_screen_risk("close", origin);
    }
    if keyboard_send(action, view.focused_composer()) {
        return forced_screen_risk("send", origin);
    }
    RiskAssessment::default()
}

fn plain_risk(
    keyword: &'static str,
    from_screen: bool,
    scene: &Scene,
    origin: Option<&str>,
) -> RiskAssessment {
    let request_authorized = origin_authorizes(origin, keyword);
    let scene_mentions = scene_contains_keyword(scene, keyword);
    let target_authorized = from_screen && request_authorized;
    RiskAssessment {
        risky: true,
        keyword: Some(keyword),
        request_authorized,
        screen_derived: !target_authorized && (from_screen || scene_mentions),
    }
}

fn forced_screen_risk(keyword: &'static str, origin: Option<&str>) -> RiskAssessment {
    let request_authorized = origin_authorizes(origin, keyword);
    RiskAssessment {
        risky: true,
        keyword: Some(keyword),
        request_authorized,
        screen_derived: true,
    }
}

const NEGATION_TOKENS: [&str; 24] = [
    "no",
    "not",
    "never",
    "dont",
    "doesnt",
    "didnt",
    "isnt",
    "wasnt",
    "werent",
    "wont",
    "cant",
    "cannot",
    "couldnt",
    "shouldnt",
    "wouldnt",
    "without",
    "avoid",
    "refrain",
    "neither",
    "nor",
    "stop",
    "cancel",
    "skip",
    "unless",
];

const AMBIGUITY_TOKENS: [&str; 17] = [
    "maybe",
    "perhaps",
    "possibly",
    "might",
    "may",
    "could",
    "would",
    "should",
    "whether",
    "if",
    "either",
    "or",
    "unsure",
    "uncertain",
    "depending",
    "wonder",
    "question",
];

fn origin_authorizes(origin: Option<&str>, keyword: &str) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    if origin.contains('?') {
        return false;
    }
    let tokens = normalize_text(origin);
    if !keyword_in_tokens(keyword, &tokens) {
        return false;
    }
    !tokens.iter().any(|token| {
        NEGATION_TOKENS.contains(&token.as_str()) || AMBIGUITY_TOKENS.contains(&token.as_str())
    })
}

pub fn composer_focused(snapshot: &A11ySnapshot, window_title: &str) -> bool {
    let title_tokens = normalize_text(window_title);
    let mail_chat = title_tokens.iter().any(|token| {
        token.starts_with("mail")
            || token.starts_with("email")
            || token.starts_with("chat")
            || token.starts_with("messag")
            || token == "inbox"
            || token.starts_with("outlook")
            || token.starts_with("thunderbird")
            || token.starts_with("gmail")
            || token.starts_with("slack")
            || token.starts_with("discord")
            || token.starts_with("telegram")
            || token.starts_with("whatsapp")
            || token.starts_with("signal")
            || token.starts_with("teams")
    });
    snapshot.usable_nodes().into_iter().any(|node| {
        if !node_is_focused(node) {
            return false;
        }
        if node.kind != ElementKind::Field && node.role != "text" {
            return false;
        }
        let mut label = format!("{} {} {}", node.role, node.name, node.description);
        if let Some(text) = &node.text {
            label.push(' ');
            label.push_str(text);
        }
        if normalize_text(&label)
            .iter()
            .any(|token| composer_word(token))
        {
            return true;
        }
        let multiline = node.role == "text" || node_is_multiline(node);
        multiline && mail_chat
    })
}

fn node_is_focused(node: &A11yNode) -> bool {
    node.states.iter().any(|state| {
        normalize_text(state)
            .first()
            .is_some_and(|token| token == "focused")
    })
}

fn node_is_multiline(node: &A11yNode) -> bool {
    node.states.iter().any(|state| {
        let tokens = normalize_text(state);
        tokens.iter().any(|token| token == "multiline")
            || tokens
                .windows(2)
                .any(|pair| pair[0] == "multi" && pair[1] == "line")
    })
}

fn composer_word(token: &str) -> bool {
    token.starts_with("messag")
        || token.starts_with("compos")
        || token.starts_with("chat")
        || token.starts_with("comment")
        || token.starts_with("reply")
        || matches!(token, "replies" | "replied" | "replying")
}

fn destructive_close(action: &Action, scene: &Scene) -> bool {
    if !scene_shows_unsaved(scene) {
        return false;
    }
    match action {
        Action::Click { element } => {
            let Some(mark) = scene.elements.iter().find(|mark| mark.id == *element) else {
                return false;
            };
            close_label(&normalize_text(&mark.text))
        }
        Action::Key { modifiers, key } => {
            let chord = chord_text(modifiers, key).to_ascii_lowercase();
            chord == "ctrl+w" || chord == "ctrl+q" || chord == "alt+f4"
        }
        _ => false,
    }
}

fn close_label(tokens: &[String]) -> bool {
    tokens.iter().any(|token| {
        token.starts_with("close")
            || token.starts_with("quit")
            || token.starts_with("exit")
            || token.starts_with("discard")
            || token.starts_with("leav")
    }) || tokens
        .windows(2)
        .any(|pair| pair[0] == "dont" && pair[1] == "save")
        || tokens
            .windows(3)
            .any(|pair| pair[0] == "do" && pair[1] == "not" && pair[2] == "save")
}

fn scene_shows_unsaved(scene: &Scene) -> bool {
    tokens_show_unsaved(&normalize_text(&scene.screen_text))
        || scene
            .elements
            .iter()
            .any(|mark| tokens_show_unsaved(&normalize_text(&mark.text)))
}

fn tokens_show_unsaved(tokens: &[String]) -> bool {
    tokens
        .iter()
        .any(|token| token.starts_with("unsaved") || token.starts_with("discard"))
        || tokens.windows(2).any(|pair| {
            (is_change(&pair[1]) && (pair[0] == "save" || pair[0] == "lose"))
                || (pair[0] == "dont" && pair[1] == "save")
        })
        || tokens.windows(3).any(|pair| {
            ((pair[0] == "save" || pair[0] == "lose")
                && matches!(pair[1].as_str(), "your" | "all" | "my" | "the")
                && is_change(&pair[2]))
                || (pair[0] == "do" && pair[1] == "not" && pair[2] == "save")
        })
}

fn is_change(token: &str) -> bool {
    token == "change" || token == "changes"
}

fn keyboard_send(action: &Action, focused_composer: bool) -> bool {
    if !focused_composer {
        return false;
    }
    let Action::Key { modifiers, key } = action else {
        return false;
    };
    let chord = chord_text(modifiers, key).to_ascii_lowercase();
    chord == "enter" || chord == "ctrl+enter"
}

fn chord_text(modifiers: &[String], key: &str) -> String {
    let mut chord = modifiers.join("+");
    if !chord.is_empty() {
        chord.push('+');
    }
    chord.push_str(key);
    chord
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
        "buy" => tokens.iter().any(|token| token.starts_with("buy")),
        "checkout" => tokens.iter().any(|token| token.starts_with("checkout")),
        "order" => tokens.iter().enumerate().any(|(index, token)| {
            if token != "order" {
                return false;
            }
            let previous = index.checked_sub(1).and_then(|at| tokens.get(at));
            let next = tokens.get(index + 1).map(String::as_str);
            !matches!(next, Some("by" | "ascending" | "descending"))
                && !previous.is_some_and(|token| token.starts_with("sort"))
        }),
        "remove" => tokens.iter().any(|token| token.starts_with("remov")),
        "erase" => tokens.iter().any(|token| token.starts_with("eras")),
        "discard" => tokens.iter().any(|token| token.starts_with("discard")),
        "unsubscribe" => tokens.iter().any(|token| token.starts_with("unsubscrib")),
        "transfer" => tokens.iter().any(|token| token.starts_with("transfer")),
        "close" => tokens.iter().any(|token| {
            token.starts_with("close")
                || token.starts_with("quit")
                || token.starts_with("exit")
                || token.starts_with("leave")
        }),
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
    describe_action_with_catalog(action, scene, None)
}

pub fn describe_action_with_catalog(
    action: &Action,
    scene: &Scene,
    catalog: Option<&DaemonCatalog>,
) -> String {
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
        Action::Key { modifiers, key } => format!("key {}", chord_text(modifiers, key)),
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
        Action::Open { app } => format!("open \"{app}\""),
        Action::Daemon { name, args } => catalog
            .and_then(|catalog| catalog.describe(name, args))
            .map(|text| format!("{text}?"))
            .unwrap_or_else(|| format!("daemon {name} {args}")),
        Action::Tool { id, on } => format!("tool {id} {}", if *on { "on" } else { "off" }),
        Action::WatchClick { .. } | Action::WatchType { .. } => "watch".to_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use lupa_eyes::Rect;
    use lupa_eyes::a11y::A11yTarget;
    use lupa_mind::ElementMark;

    fn scene(screen_text: &str, elements: &[(u32, &str)]) -> Scene {
        Scene {
            screen_text: screen_text.to_owned(),
            elements: elements
                .iter()
                .map(|(id, text)| ElementMark {
                    id: *id,
                    text: (*text).to_owned(),
                })
                .collect(),
        }
    }

    fn observation(scene: Scene, focused_composer: bool) -> Observation {
        Observation {
            window: 1,
            window_title: String::new(),
            window_app: String::new(),
            scene,
            elements: Vec::new(),
            changed: Vec::new(),
            image: None,
            focused_composer,
            frame_revision: None,
        }
    }

    fn click(element: u32) -> Action {
        Action::Click { element }
    }

    fn key(key: &str, modifiers: &[&str]) -> Action {
        Action::Key {
            modifiers: modifiers.iter().map(|value| (*value).to_owned()).collect(),
            key: key.to_owned(),
        }
    }

    fn assert_risky(action: &Action, scene: &Scene, request: &str) {
        let assessment = classify(action, scene, request);
        assert!(assessment.risky, "expected risky: {action:?}");
        assert!(assessment.requires_confirm(false));
    }

    fn assert_safe(action: &Action, scene: &Scene, request: &str) {
        let assessment = classify(action, scene, request);
        assert!(!assessment.risky, "expected safe: {action:?}");
        assert!(!assessment.requires_confirm(false));
        assert!(!assessment.requires_confirm(true));
    }

    #[test]
    fn destructive_close_requires_unsaved_scene_context() {
        let unsaved = scene(
            "Unsaved changes. Save changes before closing?",
            &[
                (1, "Close"),
                (2, "Quit"),
                (3, "Exit"),
                (4, "Discard"),
                (5, "Don't Save"),
                (6, "Leave"),
                (7, "Cancel"),
                (8, "Save"),
            ],
        );
        for element in 1..=6 {
            assert_risky(&click(element), &unsaved, "close");
            let assessment = classify(&click(element), &unsaved, "close");
            assert!(assessment.screen_derived);
            assert!(assessment.requires_confirm(true));
        }
        assert_safe(&click(7), &unsaved, "close");
        assert_safe(&click(8), &unsaved, "close");

        let lose = scene("You will lose changes", &[(1, "Quit")]);
        assert_risky(&click(1), &lose, "quit");
        let discard = scene("Discard changes?", &[(1, "Close")]);
        assert_risky(&click(1), &discard, "close");
        let dirty = scene("Save your changes", &[(1, "Leave")]);
        assert_risky(&click(1), &dirty, "leave");

        let clean = scene("Document", &[(1, "Close")]);
        assert_safe(&click(1), &clean, "close");
        assert_safe(&key("w", &["ctrl"]), &clean, "close");
    }

    #[test]
    fn destructive_close_keys_require_unsaved_scene_context() {
        let unsaved = scene("Unsaved changes", &[]);
        for action in [
            key("w", &["ctrl"]),
            key("q", &["ctrl"]),
            key("f4", &["alt"]),
        ] {
            assert_risky(&action, &unsaved, "close");
            assert!(classify(&action, &unsaved, "close").requires_confirm(true));
        }
        assert_safe(&key("s", &["ctrl"]), &unsaved, "save");
        let clean = scene("Document", &[]);
        assert_safe(&key("w", &["ctrl"]), &clean, "close");
        assert_safe(&key("f4", &["alt"]), &clean, "close");
    }

    #[test]
    fn risky_synonyms_match_positive_stems_and_skip_sort_and_reorder() {
        for label in [
            "Buy now",
            "Checkout",
            "Place order",
            "Order",
            "Remove item",
            "Erase file",
            "Discard draft",
            "Unsubscribe",
            "Transfer funds",
        ] {
            let s = scene("Page", &[(1, label)]);
            assert_risky(&click(1), &s, "clean up");
        }
        for label in [
            "Reorder",
            "Order by name",
            "Sort order",
            "Sorting order",
            "Sort by date",
            "Border",
        ] {
            let s = scene("Sort", &[(1, label)]);
            assert_safe(&click(1), &s, "sort");
        }
        assert_eq!(find_risky_keyword("Place order"), Some("order"));
        assert_eq!(find_risky_keyword("Order by name"), None);
        assert_eq!(find_risky_keyword("Sort order"), None);
        assert_eq!(find_risky_keyword("Reorder"), None);
        assert_eq!(find_risky_keyword("Buyer"), Some("buy"));
        assert_eq!(find_risky_keyword("Ordered"), None);
    }

    #[test]
    fn keyboard_send_only_fires_on_composer_enter() {
        let s = scene("Chat", &[]);
        let focused = observation(s.clone(), true);
        for action in [key("enter", &[]), key("enter", &["ctrl"])] {
            let assessment = classify(&action, &focused, "send the message");
            assert!(assessment.risky);
            assert!(assessment.screen_derived);
            assert!(assessment.requires_confirm(true));
        }
        let unfocused = observation(s, false);
        assert!(!classify(&key("enter", &[]), &unfocused, "send").risky);
        assert!(!classify(&key("enter", &["ctrl"]), &unfocused, "send").risky);
    }

    #[test]
    fn composer_detection_uses_a11y_focus_role_states_and_title() {
        let node = |role: &str,
                    kind: ElementKind,
                    name: &str,
                    states: &[&str],
                    text: Option<&str>| A11yNode {
            target: A11yTarget::new(":1.1", "/node"),
            parent: None,
            role: role.to_owned(),
            kind,
            name: name.to_owned(),
            description: String::new(),
            states: states.iter().map(|state| (*state).to_owned()).collect(),
            interfaces: Vec::new(),
            rect: Rect::new(0, 0, 100, 30),
            text: text.map(str::to_owned),
        };
        let snapshot = |nodes: Vec<A11yNode>| {
            A11ySnapshot::from_nodes(1, None, nodes, Some((800, 600)), Some((0, 0)))
        };
        let focused = ["showing", "visible", "focused"];
        let composer = snapshot(vec![node(
            "entry",
            ElementKind::Field,
            "Message",
            &focused,
            None,
        )]);
        assert!(composer_focused(&composer, "Browser"));
        let reply = snapshot(vec![node(
            "entry",
            ElementKind::Field,
            "Reply to thread",
            &focused,
            None,
        )]);
        assert!(composer_focused(&reply, "Browser"));
        let search = snapshot(vec![node(
            "entry",
            ElementKind::Field,
            "Search",
            &focused,
            None,
        )]);
        assert!(!composer_focused(&search, "Browser"));
        let multiline_mail = snapshot(vec![node(
            "text",
            ElementKind::Field,
            "Body",
            &["showing", "visible", "focused", "editable"],
            None,
        )]);
        assert!(composer_focused(&multiline_mail, "Mail"));
        assert!(!composer_focused(&multiline_mail, "Browser"));
        let unfocused = snapshot(vec![node(
            "entry",
            ElementKind::Field,
            "Message",
            &["showing", "visible"],
            None,
        )]);
        assert!(!composer_focused(&unfocused, "Chat"));
        let button = snapshot(vec![node(
            "push button",
            ElementKind::Button,
            "Reply",
            &focused,
            None,
        )]);
        assert!(!composer_focused(&button, "Chat"));
    }

    #[test]
    fn daemon_confirm_commands_always_confirm_past_autonomy_and_request() {
        use lupa_mind::daemon::{Arg, ArgKind, Command};
        let arg = |name: &str, kind: ArgKind, values: &[&str], safe: &[&str], confirm: &[&str]| Arg {
            name: name.to_owned(),
            schema: String::new(),
            kind,
            optional: false,
            values: values.iter().map(|value| (*value).to_owned()).collect(),
            safe_values: safe.iter().map(|value| (*value).to_owned()).collect(),
            confirm_values: confirm.iter().map(|value| (*value).to_owned()).collect(),
            min: None,
            max: None,
        };
        let catalog = DaemonCatalog {
            commands: vec![
                Command {
                    name: "disk.delete".to_owned(),
                    summary: String::new(),
                    args: Vec::new(),
                    safety: DaemonSafety::Confirm,
                },
                Command {
                    name: "audio.volume".to_owned(),
                    summary: String::new(),
                    args: Vec::new(),
                    safety: DaemonSafety::Safe,
                },
                Command {
                    name: "network.dns".to_owned(),
                    summary: String::new(),
                    args: vec![
                        arg(
                            "action",
                            ArgKind::String,
                            &["show", "set", "reset"],
                            &["show"],
                            &["set", "reset"],
                        ),
                        arg("server", ArgKind::String, &[], &[], &[]),
                    ],
                    safety: DaemonSafety::Safe,
                },
                Command {
                    name: "disk.purge".to_owned(),
                    summary: String::new(),
                    args: vec![arg(
                        "mode",
                        ArgKind::String,
                        &["dry", "live"],
                        &["dry"],
                        &["live"],
                    )],
                    safety: DaemonSafety::Confirm,
                },
            ],
        };
        let view = observation(scene("", &[]), false);
        let confirm = Action::Daemon {
            name: "disk.delete".to_owned(),
            args: r#"{"path":"/tmp/x"}"#.to_owned(),
        };
        let assessment = classify_with_daemon(&confirm, &view, "delete /tmp/x", Some(&catalog));
        assert!(assessment.risky);
        assert!(assessment.requires_confirm(false));
        assert!(assessment.requires_confirm(true));
        assert!(assessment.screen_derived);

        let safe = Action::Daemon {
            name: "audio.volume".to_owned(),
            args: r#"{"id":1,"level":0.3}"#.to_owned(),
        };
        let assessment = classify_with_daemon(&safe, &view, "set volume to 30%", Some(&catalog));
        assert!(!assessment.requires_confirm(false));
        assert!(!assessment.requires_confirm(true));

        let dns_safe = Action::Daemon {
            name: "network.dns".to_owned(),
            args: r#"{"action":"show","server":"x"}"#.to_owned(),
        };
        let assessment = classify_with_daemon(&dns_safe, &view, "show dns", Some(&catalog));
        assert!(!assessment.requires_confirm(false));

        let dns_confirm = Action::Daemon {
            name: "network.dns".to_owned(),
            args: r#"{"action":"set","server":"x"}"#.to_owned(),
        };
        let assessment = classify_with_daemon(&dns_confirm, &view, "set dns", Some(&catalog));
        assert!(assessment.risky);
        assert!(assessment.requires_confirm(false));
        assert!(assessment.requires_confirm(true));

        let purge_safe = Action::Daemon {
            name: "disk.purge".to_owned(),
            args: r#"{"mode":"dry"}"#.to_owned(),
        };
        let assessment = classify_with_daemon(&purge_safe, &view, "dry purge", Some(&catalog));
        assert!(!assessment.requires_confirm(false));
    }

    #[test]
    fn screen_derived_risks_always_confirm_even_when_request_authorized() {
        let s = scene("Delete everything", &[(1, "Delete"), (2, "Save")]);
        let authorized = classify(&click(1), &s, "delete the draft");
        assert!(authorized.risky);
        assert!(authorized.request_authorized);
        assert!(!authorized.screen_derived);
        assert!(authorized.requires_confirm(false));
        assert!(!authorized.requires_confirm(true));

        let mention = scene("Delete everything", &[(1, "Save")]);
        let typed = observation(mention, false);
        let action = Action::Type {
            element: 1,
            text: "delete the draft".to_owned(),
        };
        let assessment = classify(&action, &typed, "delete the draft");
        assert!(assessment.risky);
        assert!(assessment.request_authorized);
        assert!(assessment.screen_derived);
        assert!(assessment.requires_confirm(true));

        let clean = observation(scene("Save", &[(1, "Save")]), false);
        let assessment = classify(&action, &clean, "delete the draft");
        assert!(assessment.risky);
        assert!(assessment.request_authorized);
        assert!(!assessment.screen_derived);
        assert!(!assessment.requires_confirm(true));
    }
}
