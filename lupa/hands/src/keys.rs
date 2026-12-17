use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyStroke {
    pub code: u16,
    pub shift: bool,
}

impl KeyStroke {
    pub const fn new(code: u16, shift: bool) -> Self {
        Self { code, shift }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(pub u8);

impl Mods {
    pub const CTRL: u8 = 1;
    pub const ALT: u8 = 2;
    pub const SHIFT: u8 = 4;
    pub const SUPER: u8 = 8;

    pub fn contains(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub mods: Mods,
    pub key: u16,
}

impl Chord {
    pub const fn new(key: u16) -> Self {
        Self { mods: Mods(0), key }
    }

    pub const fn with_mods(key: u16, mods: Mods) -> Self {
        Self { mods, key }
    }

    pub fn codes(&self) -> impl DoubleEndedIterator<Item = u16> + '_ {
        const MODIFIERS: [(u8, u16); 4] = [
            (Mods::CTRL, 29),
            (Mods::ALT, 56),
            (Mods::SHIFT, 42),
            (Mods::SUPER, 125),
        ];
        MODIFIERS
            .into_iter()
            .filter_map(move |(bit, code)| self.mods.contains(bit).then_some(code))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    Empty,
    UnknownKey(String),
    NotModifier(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty key"),
            Self::UnknownKey(key) => write!(f, "unknown key: {key}"),
            Self::NotModifier(key) => write!(f, "not a modifier: {key}"),
        }
    }
}

impl std::error::Error for KeyError {}

fn modifier_bit(name: &str) -> Option<u8> {
    Some(match name {
        "ctrl" | "control" | "ctl" | "leftctrl" | "lctrl" => Mods::CTRL,
        "shift" | "leftshift" | "lshift" => Mods::SHIFT,
        "alt" | "option" | "opt" | "leftalt" | "lalt" => Mods::ALT,
        "super" | "meta" | "win" | "logo" | "cmd" | "command" | "leftmeta" | "lmeta" => Mods::SUPER,
        _ => return None,
    })
}

fn modifier_code(name: &str) -> Option<u16> {
    Some(match name {
        "ctrl" | "control" | "ctl" | "leftctrl" | "lctrl" => 29,
        "rightctrl" | "rctrl" => 97,
        "shift" | "leftshift" | "lshift" => 42,
        "rightshift" | "rshift" => 54,
        "alt" | "option" | "opt" | "leftalt" | "lalt" => 56,
        "rightalt" | "ralt" | "altgr" => 100,
        "super" | "meta" | "win" | "logo" | "cmd" | "command" | "leftmeta" | "lmeta" => 125,
        "rightmeta" | "rmeta" => 126,
        _ => return None,
    })
}

const LETTERS: [(char, u16); 26] = [
    ('q', 16),
    ('w', 17),
    ('e', 18),
    ('r', 19),
    ('t', 20),
    ('y', 21),
    ('u', 22),
    ('i', 23),
    ('o', 24),
    ('p', 25),
    ('a', 30),
    ('s', 31),
    ('d', 32),
    ('f', 33),
    ('g', 34),
    ('h', 35),
    ('j', 36),
    ('k', 37),
    ('l', 38),
    ('z', 44),
    ('x', 45),
    ('c', 46),
    ('v', 47),
    ('b', 48),
    ('n', 49),
    ('m', 50),
];

fn letter_code(c: char) -> Option<u16> {
    LETTERS
        .iter()
        .find(|(letter, _)| *letter == c)
        .map(|(_, code)| *code)
}

fn char_key(c: char) -> Option<u16> {
    if let Some(code) = letter_code(c.to_ascii_lowercase()) {
        return Some(code);
    }
    Some(match c {
        '1'..='9' => (c as u16 - b'0' as u16) + 1,
        '0' => 11,
        ' ' => 57,
        '-' => 12,
        '=' => 13,
        '[' => 26,
        ']' => 27,
        '\\' => 43,
        ';' => 39,
        '\'' => 40,
        '`' => 41,
        ',' => 51,
        '.' => 52,
        '/' => 53,
        _ => return None,
    })
}

fn named_key(name: &str) -> Option<u16> {
    Some(match name {
        "esc" | "escape" => 1,
        "enter" | "return" => 28,
        "tab" => 15,
        "backspace" => 14,
        "delete" | "del" => 111,
        "insert" | "ins" => 110,
        "home" => 102,
        "end" => 107,
        "pageup" | "pgup" => 104,
        "pagedown" | "pgdown" | "pgdn" => 109,
        "up" | "arrowup" => 103,
        "down" | "arrowdown" => 108,
        "left" | "arrowleft" => 105,
        "right" | "arrowright" => 106,
        "space" | "spacebar" => 57,
        "capslock" | "caps" => 58,
        "numlock" => 69,
        "scrolllock" => 70,
        "sysrq" | "print" | "printscreen" => 99,
        "pause" => 119,
        "menu" | "apps" => 139,
        "compose" => 127,
        "minus" => 12,
        "equal" => 13,
        "leftbrace" | "bracketleft" | "lbracket" => 26,
        "rightbrace" | "bracketright" | "rbracket" => 27,
        "backslash" => 43,
        "semicolon" => 39,
        "apostrophe" | "quote" => 40,
        "grave" | "backtick" => 41,
        "comma" => 51,
        "dot" | "period" => 52,
        "slash" => 53,
        "kpasterisk" | "kpstar" => 55,
        "kpminus" => 74,
        "kpplus" => 78,
        "kpdot" | "kpdecimal" => 83,
        "kpenter" => 96,
        "kpslash" => 98,
        "kpequal" => 117,
        "mute" => 113,
        "volumedown" => 114,
        "volumeup" => 115,
        "power" => 116,
        "playpause" => 164,
        "nextsong" | "nexttrack" | "next" => 163,
        "previoussong" | "prevtrack" | "prev" => 165,
        "stop" => 166,
        "record" => 167,
        "rewind" => 168,
        "fastforward" | "ff" => 169,
        "brightnessdown" => 224,
        "brightnessup" => 225,
        "media" => 226,
        "sleep" => 142,
        "wakeup" => 143,
        "calc" | "calculator" => 140,
        "copy" => 133,
        "paste" => 135,
        "cut" => 137,
        "find" => 136,
        "undo" => 131,
        "open" => 134,
        "help" => 138,
        "front" => 132,
        "browserback" => 158,
        "browserforward" => 159,
        "refresh" => 173,
        "homepage" => 172,
        _ => {
            let digits = name.strip_prefix('f')?;
            let n = digits.parse::<u32>().ok()?;
            return match n {
                1..=10 => Some(58 + n as u16),
                11 => Some(87),
                12 => Some(88),
                13..=24 => Some(170 + n as u16),
                _ => None,
            };
        }
    })
}

pub fn parse_key(name: &str) -> Result<u16, KeyError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(KeyError::Empty);
    }
    let lower = name.to_ascii_lowercase();
    if let Some(code) = modifier_code(&lower) {
        return Ok(code);
    }
    if lower.chars().count() == 1 {
        let c = lower.chars().next().unwrap();
        if let Some(code) = char_key(c) {
            return Ok(code);
        }
    }
    named_key(&lower).ok_or_else(|| KeyError::UnknownKey(name.to_owned()))
}

pub fn parse_chord(chord: &str) -> Result<Chord, KeyError> {
    let chord = chord.trim();
    if chord.is_empty() {
        return Err(KeyError::Empty);
    }
    let parts: Vec<&str> = chord.split('+').collect();
    if parts.len() == 1 {
        return Ok(Chord::new(parse_key(parts[0])?));
    }
    let mut mods = Mods(0);
    for part in &parts[..parts.len() - 1] {
        let name = part.trim().to_ascii_lowercase();
        match modifier_bit(&name) {
            Some(bit) => mods.0 |= bit,
            None => return Err(KeyError::NotModifier(part.trim().to_owned())),
        }
    }
    let key = parse_key(parts[parts.len() - 1])?;
    Ok(Chord { mods, key })
}

pub fn stroke(c: char) -> Option<KeyStroke> {
    if let Some(code) = letter_code(c.to_ascii_lowercase()) {
        return Some(KeyStroke::new(code, c.is_ascii_uppercase()));
    }
    let stroke = match c {
        '1'..='9' => KeyStroke::new((c as u16 - b'0' as u16) + 1, false),
        '0' => KeyStroke::new(11, false),
        ' ' => KeyStroke::new(57, false),
        '\n' => KeyStroke::new(28, false),
        '\t' => KeyStroke::new(15, false),
        '-' => KeyStroke::new(12, false),
        '_' => KeyStroke::new(12, true),
        '=' => KeyStroke::new(13, false),
        '+' => KeyStroke::new(13, true),
        '[' => KeyStroke::new(26, false),
        '{' => KeyStroke::new(26, true),
        ']' => KeyStroke::new(27, false),
        '}' => KeyStroke::new(27, true),
        '\\' => KeyStroke::new(43, false),
        '|' => KeyStroke::new(43, true),
        ';' => KeyStroke::new(39, false),
        ':' => KeyStroke::new(39, true),
        '\'' => KeyStroke::new(40, false),
        '"' => KeyStroke::new(40, true),
        '`' => KeyStroke::new(41, false),
        '~' => KeyStroke::new(41, true),
        ',' => KeyStroke::new(51, false),
        '<' => KeyStroke::new(51, true),
        '.' => KeyStroke::new(52, false),
        '>' => KeyStroke::new(52, true),
        '/' => KeyStroke::new(53, false),
        '?' => KeyStroke::new(53, true),
        '!' => KeyStroke::new(2, true),
        '@' => KeyStroke::new(3, true),
        '#' => KeyStroke::new(4, true),
        '$' => KeyStroke::new(5, true),
        '%' => KeyStroke::new(6, true),
        '^' => KeyStroke::new(7, true),
        '&' => KeyStroke::new(8, true),
        '*' => KeyStroke::new(9, true),
        '(' => KeyStroke::new(10, true),
        ')' => KeyStroke::new(11, true),
        _ => return None,
    };
    Some(stroke)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextPlan {
    Keys(Vec<KeyStroke>),
    Clipboard,
}

pub const PASTE_THRESHOLD: usize = 64;

pub fn plan_text(text: &str) -> TextPlan {
    if text.chars().count() > PASTE_THRESHOLD {
        return TextPlan::Clipboard;
    }
    let mut keys = Vec::with_capacity(text.len());
    for c in text.chars() {
        match stroke(c) {
            Some(stroke) => keys.push(stroke),
            None => return TextPlan::Clipboard,
        }
    }
    TextPlan::Keys(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_with_modifiers() {
        let chord = parse_chord("ctrl+shift+t").unwrap();
        assert_eq!(chord.key, 20);
        assert_eq!(chord.mods, Mods(Mods::CTRL | Mods::SHIFT));
        assert_eq!(chord.codes().collect::<Vec<_>>(), vec![29, 42]);
        assert_eq!(chord.codes().rev().collect::<Vec<_>>(), vec![42, 29]);
    }

    #[test]
    fn chord_modifier_order_is_canonical() {
        let a = parse_chord("shift+ctrl+t").unwrap();
        let b = parse_chord("ctrl+shift+t").unwrap();
        assert_eq!(a, b);
        assert_eq!(b.codes().collect::<Vec<_>>(), vec![29, 42]);
    }

    #[test]
    fn chord_all_four_modifiers() {
        let chord = parse_chord("ctrl+alt+shift+super+a").unwrap();
        assert_eq!(chord.key, 30);
        assert_eq!(chord.codes().collect::<Vec<_>>(), vec![29, 56, 42, 125]);
    }

    #[test]
    fn chord_aliases() {
        assert_eq!(parse_chord("control+option+delete").unwrap().key, 111);
        assert_eq!(
            parse_chord("meta+win+cmd+cmd+x").unwrap().mods,
            Mods(Mods::SUPER)
        );
        assert_eq!(parse_key("CTRL").unwrap(), 29);
        assert_eq!(parse_key("  Shift ").unwrap(), 42);
        assert_eq!(parse_key("rightctrl").unwrap(), 97);
        assert_eq!(parse_key("altgr").unwrap(), 100);
    }

    #[test]
    fn single_keys() {
        assert_eq!(parse_chord("esc").unwrap(), Chord::new(1));
        assert_eq!(parse_chord("Escape").unwrap(), Chord::new(1));
        assert_eq!(parse_chord("enter").unwrap(), Chord::new(28));
        assert_eq!(parse_chord("space").unwrap(), Chord::new(57));
        assert_eq!(parse_chord("a").unwrap(), Chord::new(30));
        assert_eq!(parse_chord("Z").unwrap(), Chord::new(44));
        assert_eq!(parse_chord("0").unwrap(), Chord::new(11));
        assert_eq!(parse_chord("9").unwrap(), Chord::new(10));
        assert_eq!(parse_chord("/").unwrap(), Chord::new(53));
        assert_eq!(parse_chord("semicolon").unwrap(), Chord::new(39));
    }

    #[test]
    fn function_keys() {
        assert_eq!(parse_key("f1").unwrap(), 59);
        assert_eq!(parse_key("F10").unwrap(), 68);
        assert_eq!(parse_key("f11").unwrap(), 87);
        assert_eq!(parse_key("f12").unwrap(), 88);
        assert_eq!(parse_key("f13").unwrap(), 183);
        assert_eq!(parse_key("f24").unwrap(), 194);
        assert!(parse_key("f0").is_err());
        assert!(parse_key("f25").is_err());
    }

    #[test]
    fn navigation_and_media_keys() {
        assert_eq!(parse_key("home").unwrap(), 102);
        assert_eq!(parse_key("end").unwrap(), 107);
        assert_eq!(parse_key("pageup").unwrap(), 104);
        assert_eq!(parse_key("pagedown").unwrap(), 109);
        assert_eq!(parse_key("up").unwrap(), 103);
        assert_eq!(parse_key("down").unwrap(), 108);
        assert_eq!(parse_key("left").unwrap(), 105);
        assert_eq!(parse_key("right").unwrap(), 106);
        assert_eq!(parse_key("delete").unwrap(), 111);
        assert_eq!(parse_key("backspace").unwrap(), 14);
        assert_eq!(parse_key("mute").unwrap(), 113);
        assert_eq!(parse_key("volumedown").unwrap(), 114);
        assert_eq!(parse_key("volumeup").unwrap(), 115);
        assert_eq!(parse_key("playpause").unwrap(), 164);
        assert_eq!(parse_key("nextsong").unwrap(), 163);
        assert_eq!(parse_key("previoussong").unwrap(), 165);
        assert_eq!(parse_key("brightnessup").unwrap(), 225);
        assert_eq!(parse_key("kpenter").unwrap(), 96);
    }

    #[test]
    fn chord_errors() {
        assert_eq!(parse_chord(""), Err(KeyError::Empty));
        assert_eq!(parse_chord("   "), Err(KeyError::Empty));
        assert_eq!(parse_chord("ctrl+"), Err(KeyError::Empty));
        assert_eq!(
            parse_chord("hyper+a"),
            Err(KeyError::NotModifier("hyper".to_owned()))
        );
        assert_eq!(
            parse_chord("a+b"),
            Err(KeyError::NotModifier("a".to_owned()))
        );
        assert_eq!(
            parse_chord("ctrl+nope"),
            Err(KeyError::UnknownKey("nope".to_owned()))
        );
    }

    #[test]
    fn strokes_letters_digits_and_shift() {
        assert_eq!(stroke('a'), Some(KeyStroke::new(30, false)));
        assert_eq!(stroke('A'), Some(KeyStroke::new(30, true)));
        assert_eq!(stroke('z'), Some(KeyStroke::new(44, false)));
        assert_eq!(stroke('5'), Some(KeyStroke::new(6, false)));
        assert_eq!(stroke('0'), Some(KeyStroke::new(11, false)));
        assert_eq!(stroke(' '), Some(KeyStroke::new(57, false)));
        assert_eq!(stroke('\n'), Some(KeyStroke::new(28, false)));
        assert_eq!(stroke('\t'), Some(KeyStroke::new(15, false)));
    }

    #[test]
    fn strokes_all_printable_ascii() {
        for c in ' '..='~' {
            assert!(stroke(c).is_some(), "missing {c:?}");
        }
        assert_eq!(stroke('!'), Some(KeyStroke::new(2, true)));
        assert_eq!(stroke('@'), Some(KeyStroke::new(3, true)));
        assert_eq!(stroke('#'), Some(KeyStroke::new(4, true)));
        assert_eq!(stroke('$'), Some(KeyStroke::new(5, true)));
        assert_eq!(stroke('%'), Some(KeyStroke::new(6, true)));
        assert_eq!(stroke('^'), Some(KeyStroke::new(7, true)));
        assert_eq!(stroke('&'), Some(KeyStroke::new(8, true)));
        assert_eq!(stroke('*'), Some(KeyStroke::new(9, true)));
        assert_eq!(stroke('('), Some(KeyStroke::new(10, true)));
        assert_eq!(stroke(')'), Some(KeyStroke::new(11, true)));
        assert_eq!(stroke('_'), Some(KeyStroke::new(12, true)));
        assert_eq!(stroke('+'), Some(KeyStroke::new(13, true)));
        assert_eq!(stroke('{'), Some(KeyStroke::new(26, true)));
        assert_eq!(stroke('}'), Some(KeyStroke::new(27, true)));
        assert_eq!(stroke('|'), Some(KeyStroke::new(43, true)));
        assert_eq!(stroke(':'), Some(KeyStroke::new(39, true)));
        assert_eq!(stroke('"'), Some(KeyStroke::new(40, true)));
        assert_eq!(stroke('~'), Some(KeyStroke::new(41, true)));
        assert_eq!(stroke('<'), Some(KeyStroke::new(51, true)));
        assert_eq!(stroke('>'), Some(KeyStroke::new(52, true)));
        assert_eq!(stroke('?'), Some(KeyStroke::new(53, true)));
        assert_eq!(stroke('\u{e9}'), None);
        assert_eq!(stroke('\u{1b}'), None);
    }

    #[test]
    fn text_plan_routes() {
        let TextPlan::Keys(keys) = plan_text("Hi!") else {
            panic!("expected keys");
        };
        assert_eq!(
            keys,
            vec![
                KeyStroke::new(35, true),
                KeyStroke::new(23, false),
                KeyStroke::new(2, true),
            ]
        );
        assert_eq!(plan_text("caf\u{e9}"), TextPlan::Clipboard);
        assert!(matches!(
            plan_text(&"a".repeat(PASTE_THRESHOLD)),
            TextPlan::Keys(_)
        ));
        assert_eq!(
            plan_text(&"a".repeat(PASTE_THRESHOLD + 1)),
            TextPlan::Clipboard
        );
        assert!(matches!(plan_text(""), TextPlan::Keys(keys) if keys.is_empty()));
    }
}
