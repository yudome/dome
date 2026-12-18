use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommandId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Daemon,
    Core,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgSpec {
    None,
    Target,
    Number,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phrase {
    pub lang: String,
    pub text: String,
}

impl Phrase {
    pub fn new(lang: &str, text: &str) -> Self {
        Self { lang: lang.into(), text: text.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub key: String,
    pub phrases: Vec<Phrase>,
    pub arg: ArgSpec,
    pub source: Source,
    pub tool: bool,
}

impl Command {
    pub fn new(key: &str, arg: ArgSpec, source: Source) -> Self {
        Self {
            key: key.into(),
            phrases: Vec::new(),
            arg,
            source,
            tool: false,
        }
    }

    pub fn with_tool(mut self, tool: bool) -> Self {
        self.tool = tool;
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    commands: Vec<(CommandId, Command)>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, id: CommandId, command: Command) -> Option<Command> {
        match self.commands.iter_mut().find(|(cid, _)| *cid == id) {
            Some(slot) => Some(std::mem::replace(&mut slot.1, command)),
            None => {
                self.commands.push((id, command));
                None
            }
        }
    }

    pub fn add_pack_command(
        &mut self,
        id: CommandId,
        intent: &str,
        arg: ArgSpec,
        source: Source,
        pack: &LanguagePack,
    ) -> bool {
        let mut phrases = pack.phrases_for(intent).peekable();
        if phrases.peek().is_none() {
            return false;
        }
        let mut command = Command::new(intent, arg, source);
        for text in phrases {
            command.phrases.push(Phrase::new(pack.code(), text));
        }
        self.insert(id, command);
        true
    }

    pub fn remove(&mut self, id: CommandId) -> Option<Command> {
        let pos = self.commands.iter().position(|(cid, _)| *cid == id)?;
        Some(self.commands.remove(pos).1)
    }

    pub fn get(&self, id: CommandId) -> Option<&Command> {
        self.commands.iter().find(|(cid, _)| *cid == id).map(|(_, c)| c)
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (CommandId, &Command)> {
        self.commands.iter().map(|(id, command)| (*id, command))
    }
}

fn normalize_phrase(text: &str, normalizer: fn(&str) -> String) -> Vec<String> {
    let mut out = Vec::new();
    let mut buffer = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            buffer.push(c);
        } else if !buffer.is_empty() {
            let normalized = normalizer(&buffer);
            if !normalized.is_empty() {
                out.push(normalized);
            }
            buffer.clear();
        }
    }
    if !buffer.is_empty() {
        let normalized = normalizer(&buffer);
        if !normalized.is_empty() {
            out.push(normalized);
        }
    }
    out
}

fn normalize_phrases(phrases: &[&str], normalizer: fn(&str) -> String) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = phrases
        .iter()
        .map(|phrase| normalize_phrase(phrase, normalizer))
        .filter(|words| !words.is_empty())
        .collect();
    out.sort_by_key(|words| std::cmp::Reverse(words.len()));
    out
}

#[derive(Clone)]
pub struct LanguagePack {
    code: String,
    numbers: Vec<(String, u32)>,
    phrases: Vec<(String, String)>,
    normalizer: fn(&str) -> String,
    wake_phrases: Vec<Vec<String>>,
    fillers: Vec<Vec<String>>,
    conjunctions: Vec<Vec<String>>,
}

impl LanguagePack {
    pub fn new(code: &str, numbers: &[(&str, u32)], phrases: &[(&str, &str)]) -> Self {
        Self::with_normalizer(code, numbers, phrases, normalize_ascii)
    }

    pub fn with_normalizer(
        code: &str,
        numbers: &[(&str, u32)],
        phrases: &[(&str, &str)],
        normalizer: fn(&str) -> String,
    ) -> Self {
        let numbers = numbers
            .iter()
            .map(|(word, value)| (normalizer(word), *value))
            .filter(|(word, _)| !word.is_empty())
            .collect();
        Self {
            code: code.into(),
            numbers,
            phrases: phrases.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
            normalizer,
            wake_phrases: Vec::new(),
            fillers: Vec::new(),
            conjunctions: Vec::new(),
        }
    }

    pub fn with_wake_phrases(mut self, phrases: &[&str]) -> Self {
        self.wake_phrases = normalize_phrases(phrases, self.normalizer);
        self
    }

    pub fn with_fillers(mut self, phrases: &[&str]) -> Self {
        self.fillers = normalize_phrases(phrases, self.normalizer);
        self
    }

    pub fn with_conjunctions(mut self, phrases: &[&str]) -> Self {
        self.conjunctions = normalize_phrases(phrases, self.normalizer);
        self
    }

    pub fn english() -> Self {
        Self::new(
            "en",
            &[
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
                ("thirteen", 13),
                ("fourteen", 14),
                ("fifteen", 15),
                ("sixteen", 16),
                ("seventeen", 17),
                ("eighteen", 18),
                ("nineteen", 19),
                ("twenty", 20),
                ("thirty", 30),
                ("forty", 40),
                ("fifty", 50),
                ("sixty", 60),
                ("seventy", 70),
                ("eighty", 80),
                ("ninety", 90),
                ("hundred", 100),
            ],
            &[
                ("click", "click"),
                ("type", "type"),
                ("type", "write"),
                ("type", "enter"),
                ("type", "say"),
                ("open", "open"),
                ("open", "launch"),
                ("open", "bring up"),
                ("open", "start"),
                ("close", "close"),
                ("scroll", "scroll"),
                ("drag", "drag"),
                ("press", "press"),
                ("play", "play"),
                ("play", "pause"),
                ("next", "next track"),
                ("previous", "previous track"),
                ("mute", "mute"),
                ("unmute", "unmute"),
                ("volume-up", "volume up"),
                ("volume-down", "volume down"),
                ("workspace", "workspace"),
                ("workspace", "switch to workspace"),
                ("workspace", "go to workspace"),
                ("point", "where is"),
                ("point", "show me"),
                ("point", "draw"),
                ("point", "circle"),
                ("point", "point to"),
                ("point", "point at"),
                ("draw", "let me draw"),
                ("draw", "stop drawing"),
                ("send", "send"),
                ("search", "search"),
                ("select", "select"),
                ("delete", "delete"),
                ("undo", "undo"),
                ("stop", "stop"),
                ("cancel", "cancel"),
                ("confirm", "go"),
            ],
        )
        .with_wake_phrases(&[
            "hello lupa",
            "hi lupa",
            "hey lupa",
            "hey luper",
            "hey loop",
            "hey lupus",
            "hey looper",
            "hey lupe",
            "hey lupid",
            "hey lupper",
            "hey lupople",
            "hey lupopley",
            "hey lupo",
            "hey luba",
            "loop a",
            "lupa",
            "lupus",
            "looper",
            "luper",
            "loop",
            "lupe",
            "lupid",
            "lupper",
            "lupo",
            "luba",
            "haleupa",
            "haley",
            "haleuper",
            "haloo",
            "haloopa",
            "luca",
        ])
        .with_fillers(&[
            "can you",
            "could you",
            "would you",
            "will you",
            "can i",
            "could i",
            "i want to",
            "i wanna",
            "i want",
            "i would like to",
            "i'd like to",
            "id like to",
            "i'd like",
            "go ahead and",
            "go ahead",
            "go on and",
            "let me",
            "let's",
            "lets",
            "for me",
            "for us",
            "to me",
            "please",
            "pls",
            "okay",
            "ok",
            "alright",
            "all right",
            "um",
            "uh",
            "uhm",
            "hmm",
            "hm",
            "so",
            "well",
            "oh",
            "ah",
            "hey",
            "just",
            "also",
            "maybe",
            "now",
            "the",
            "a",
            "an",
            "this",
            "that",
            "these",
            "those",
            "thanks",
            "thank you",
            "item",
            "button",
            "window",
            "key",
            "text",
            "number",
            "lines",
            "out",
            "it",
            "them",
        ])
        .with_conjunctions(&["and", "then"])
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn normalize(&self, word: &str) -> String {
        (self.normalizer)(word)
    }

    pub fn key(&self, word: &str) -> String {
        phonetic(&self.normalize(word))
    }

    pub fn number_value(&self, word: &str) -> Option<u32> {
        let normalized = self.normalize(word);
        if normalized.is_empty() {
            return None;
        }
        if normalized.bytes().all(|b| b.is_ascii_digit()) {
            return normalized.parse().ok();
        }
        self.numbers
            .iter()
            .find(|(candidate, _)| *candidate == normalized)
            .map(|(_, value)| *value)
    }

    pub fn phrase(&self, intent: &str) -> Option<&str> {
        self.phrases
            .iter()
            .find(|(key, _)| key == intent)
            .map(|(_, text)| text.as_str())
    }

    pub fn phrases_for<'a>(&'a self, intent: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.phrases
            .iter()
            .filter(move |(key, _)| key == intent)
            .map(|(_, text)| text.as_str())
    }
}

pub fn normalize_ascii(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        if let Some(folded) = fold_char(c) {
            out.push(folded);
        }
    }
    out
}

fn fold_char(c: char) -> Option<char> {
    Some(match c {
        'a'..='z' | '0'..='9' => c,
        'A'..='Z' => c.to_ascii_lowercase(),
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => return None,
    })
}

fn phonetic(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let next = bytes.get(i + 1).copied();
        match c {
            b'p' if next == Some(b'h') => {
                out.push('f');
                i += 2;
            }
            b'c' if next == Some(b'k') => {
                out.push('k');
                i += 2;
            }
            b'q' if next == Some(b'u') => {
                out.push('k');
                i += 2;
            }
            b'c' if matches!(next, Some(b'e' | b'i' | b'y')) => {
                out.push('s');
                i += 1;
            }
            b'c' => {
                out.push('k');
                i += 1;
            }
            b'x' => {
                out.push_str("ks");
                i += 1;
            }
            b'z' => {
                out.push('s');
                i += 1;
            }
            b'a' | b'e' | b'i' | b'o' | b'u' | b'y' => {
                if out.is_empty() {
                    out.push(c as char);
                }
                i += 1;
            }
            b'a'..=b'z' | b'0'..=b'9' => {
                out.push(c as char);
                i += 1;
            }
            _ => i += 1,
        }
    }
    let mut collapsed = String::with_capacity(out.len());
    let mut prev = None;
    for c in out.chars() {
        if Some(c) != prev {
            collapsed.push(c);
            prev = Some(c);
        }
    }
    collapsed
}

const MAX_FUZZY: usize = 48;

fn edit_distance_limited(a: &[u8], b: &[u8], limit: usize) -> usize {
    if a.len() > MAX_FUZZY || b.len() > MAX_FUZZY || a.len().abs_diff(b.len()) > limit {
        return limit + 1;
    }
    if a == b {
        return 0;
    }
    if limit == 0 {
        return 1;
    }
    if limit == 1 {
        if a.len() == b.len() {
            let mut mismatches = 0;
            for (&x, &y) in a.iter().zip(b) {
                if x != y {
                    mismatches += 1;
                    if mismatches > 1 {
                        return 2;
                    }
                }
            }
            return mismatches;
        }
        let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
        let mut i = 0;
        while i < short.len() && short[i] == long[i] {
            i += 1;
        }
        return if i == short.len() || short[i..] == long[i + 1..] {
            1
        } else {
            2
        };
    }
    let max = limit as u8;
    let mut prev = [0u8; MAX_FUZZY + 1];
    let mut cur = [0u8; MAX_FUZZY + 1];
    for (j, slot) in prev.iter_mut().enumerate().take(b.len() + 1) {
        *slot = j as u8;
    }
    for (i, &ca) in a.iter().enumerate() {
        cur[0] = (i + 1) as u8;
        let mut row_min = cur[0];
        for (j, &cb) in b.iter().enumerate() {
            let cost = u8::from(ca != cb);
            let value = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
            cur[j + 1] = value;
            row_min = row_min.min(value);
        }
        if row_min > max {
            return limit + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()] as usize
}

fn fuzzy_score(query: &str, vocab: &str, allowed: usize, penalty: f32) -> f32 {
    if allowed == 0 {
        return 0.0;
    }
    let distance = edit_distance_limited(query.as_bytes(), vocab.as_bytes(), allowed);
    if distance <= allowed {
        1.0 - penalty * distance as f32
    } else {
        0.0
    }
}

fn allowed_edits(max: usize) -> usize {
    match max {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    }
}

fn word_score(query: &str, query_key: &str, vocab: &str, vocab_key: &str) -> f32 {
    if query == vocab {
        return 1.0;
    }
    if query.len() >= 2 && vocab.len() > query.len() && vocab.starts_with(query) {
        return 0.9;
    }
    if query_key.len() >= 2 && vocab_key.len() > query_key.len() && vocab_key.starts_with(query_key) {
        return 0.9;
    }
    let key_score = if query_key == vocab_key {
        0.0
    } else {
        fuzzy_score(
            query_key,
            vocab_key,
            allowed_edits(query_key.len().max(vocab_key.len())),
            0.2,
        )
    };
    let raw_score = fuzzy_score(
        query,
        vocab,
        allowed_edits(query.len().max(vocab.len())),
        0.15,
    );
    let mut score = key_score.max(raw_score);
    if query_key == vocab_key {
        score = score.max(0.8);
    }
    score
}

fn split_words(
    text: &str,
    pack: &LanguagePack,
    words: &mut Vec<String>,
    keys: &mut Vec<String>,
    spans: &mut Vec<(usize, usize)>,
) {
    words.clear();
    keys.clear();
    spans.clear();
    let mut buffer = String::new();
    let mut inside = false;
    let mut start = 0usize;
    let mut end = 0usize;
    for (offset, c) in text.char_indices() {
        if c.is_alphanumeric() {
            if !inside {
                start = offset;
                inside = true;
            }
            end = offset + c.len_utf8();
            buffer.push(c);
        } else if c == '\'' || c == '\u{2019}' {
            if inside {
                end = offset + c.len_utf8();
            }
        } else if inside {
            push_word(&buffer, pack, words, keys, spans, start, end);
            buffer.clear();
            inside = false;
        }
    }
    if inside {
        push_word(&buffer, pack, words, keys, spans, start, end);
    }
}

fn push_word(
    raw: &str,
    pack: &LanguagePack,
    words: &mut Vec<String>,
    keys: &mut Vec<String>,
    spans: &mut Vec<(usize, usize)>,
    start: usize,
    end: usize,
) {
    let normalized = pack.normalize(raw);
    if normalized.is_empty() {
        return;
    }
    keys.push(phonetic(&normalized));
    words.push(normalized);
    spans.push((start, end));
}

fn phrase_at(tokens: &[String], pos: usize, end: usize, phrase: &[String]) -> bool {
    let n = phrase.len();
    n > 0 && pos + n <= end && tokens[pos..pos + n].iter().zip(phrase).all(|(a, b)| a == b)
}

fn phrase_ending(tokens: &[String], start: usize, end: usize, phrase: &[String]) -> bool {
    let n = phrase.len();
    n > 0 && end >= start + n && tokens[end - n..end].iter().zip(phrase).all(|(a, b)| a == b)
}

fn filler_starting(
    pack: &LanguagePack,
    tokens: &[String],
    pos: usize,
    end: usize,
) -> Option<usize> {
    pack.fillers
        .iter()
        .find(|phrase| phrase_at(tokens, pos, end, phrase))
        .map(Vec::len)
}

fn filler_ending(
    pack: &LanguagePack,
    tokens: &[String],
    start: usize,
    end: usize,
) -> Option<usize> {
    pack.fillers
        .iter()
        .find(|phrase| phrase_ending(tokens, start, end, phrase))
        .map(Vec::len)
}

fn all_fillers(pack: &LanguagePack, tokens: &[String], start: usize, end: usize) -> bool {
    let mut pos = start;
    while pos < end {
        match filler_starting(pack, tokens, pos, end) {
            Some(n) => pos += n,
            None => return false,
        }
    }
    true
}

fn is_filler_word(pack: &LanguagePack, word: &str) -> bool {
    pack.fillers
        .iter()
        .chain(&pack.conjunctions)
        .any(|phrase| phrase.iter().any(|candidate| candidate == word))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VocabKind {
    Ocr,
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VocabRef(pub u32);

#[derive(Clone, Debug)]
pub struct VocabEntry {
    text: String,
    kind: VocabKind,
    words: Vec<String>,
    keys: Vec<String>,
}

impl VocabEntry {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn kind(&self) -> VocabKind {
        self.kind
    }
}

fn words_exact(words: &[String], entry: &VocabEntry) -> bool {
    words.len() == entry.words.len()
        && words
            .iter()
            .zip(&entry.words)
            .all(|(query, word)| query == word)
}

fn raw_prefix_matches(words: &[String], entry: &VocabEntry) -> bool {
    if words.is_empty() || words.len() > entry.words.len() {
        return false;
    }
    if words[0].chars().count() < 3 || !entry.words[0].starts_with(words[0].as_str()) {
        return false;
    }
    if !words
        .iter()
        .zip(&entry.words)
        .skip(1)
        .all(|(query, word)| word.starts_with(query.as_str()))
    {
        return false;
    }
    !words_exact(words, entry)
}

fn key_prefix_matches(keys: &[String], entry: &VocabEntry) -> bool {
    if keys.is_empty() || keys.len() > entry.keys.len() {
        return false;
    }
    if keys[0].is_empty() || !entry.keys[0].starts_with(keys[0].as_str()) {
        return false;
    }
    keys.iter()
        .zip(&entry.keys)
        .skip(1)
        .all(|(query, key)| !query.is_empty() && key.starts_with(query.as_str()))
}

#[derive(Clone, Copy)]
enum PrefixState {
    None,
    Unique(usize),
    Blocked,
}

#[derive(Clone, Debug, Default)]
pub struct Vocabulary {
    entries: Vec<VocabEntry>,
    prefixes: HashMap<String, Vec<u32>>,
}

fn add_prefixes(map: &mut HashMap<String, Vec<u32>>, token: &str, index: u32) {
    if token.is_empty() {
        return;
    }
    for (offset, _) in token.char_indices().skip(1) {
        map.entry(token[..offset].to_string())
            .or_default()
            .push(index);
    }
    map.entry(token.to_string()).or_default().push(index);
}

impl Vocabulary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, text: &str, kind: VocabKind, pack: &LanguagePack) -> VocabRef {
        let mut words = Vec::new();
        let mut keys = Vec::new();
        let mut spans = Vec::new();
        split_words(text, pack, &mut words, &mut keys, &mut spans);
        let index = self.entries.len() as u32;
        if let (Some(word), Some(key)) = (words.first(), keys.first()) {
            add_prefixes(&mut self.prefixes, word, index);
            add_prefixes(&mut self.prefixes, key, index);
        }
        self.entries.push(VocabEntry {
            text: text.into(),
            kind,
            words,
            keys,
        });
        VocabRef(index)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.prefixes.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, reference: VocabRef) -> Option<&VocabEntry> {
        self.entries.get(reference.0 as usize)
    }

    fn classify_prefix(
        &self,
        words: &[String],
        keys: &[String],
        indices: impl Iterator<Item = u32>,
    ) -> PrefixState {
        if words.first().is_none_or(|word| word.chars().count() < 3) {
            return PrefixState::None;
        }
        let mut raw_count = 0usize;
        let mut raw_index = 0usize;
        let mut total = 0usize;
        for index in indices {
            let entry = &self.entries[index as usize];
            let raw = raw_prefix_matches(words, entry);
            let key = key_prefix_matches(keys, entry);
            if raw {
                raw_count += 1;
                raw_index = index as usize;
            }
            if raw || key {
                total += 1;
            }
        }
        if raw_count == 0 {
            PrefixState::None
        } else if raw_count == 1 && total == 1 {
            PrefixState::Unique(raw_index)
        } else {
            PrefixState::Blocked
        }
    }

    fn resolve(&self, words: &[String], keys: &[String]) -> Option<(VocabRef, f32, bool)> {
        if keys.is_empty() {
            return None;
        }
        let candidates = if words.len() == 1 {
            self.prefix_candidates(&words[0], &keys[0])
        } else {
            Vec::new()
        };
        let prefix = if words.len() == 1 && !candidates.is_empty() {
            self.classify_prefix(words, keys, candidates.iter().copied())
        } else if words.len() == 1 {
            PrefixState::None
        } else {
            self.classify_prefix(words, keys, 0..self.entries.len() as u32)
        };
        if !candidates.is_empty() {
            let (found, top) = self.resolve_from(
                candidates.iter().map(|&index| index as usize),
                words,
                keys,
                prefix,
            );
            if top >= 0.9 - 1e-4 {
                return found;
            }
        }
        self.resolve_from(0..self.entries.len(), words, keys, prefix)
            .0
    }

    fn prefix_candidates(&self, word: &str, key: &str) -> Vec<u32> {
        let mut out = Vec::new();
        if let Some(list) = self.prefixes.get(word) {
            out.extend_from_slice(list);
        }
        if key != word
            && let Some(list) = self.prefixes.get(key)
        {
            out.extend_from_slice(list);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn resolve_from(
        &self,
        indices: impl Iterator<Item = usize>,
        words: &[String],
        keys: &[String],
        prefix: PrefixState,
    ) -> (Option<(VocabRef, f32, bool)>, f32) {
        let mut best: Option<(usize, f32, bool)> = None;
        let mut second = 0.0f32;
        for index in indices {
            let entry = &self.entries[index];
            if keys.len() > entry.keys.len() {
                continue;
            }
            if matches!(prefix, PrefixState::Blocked)
                && (raw_prefix_matches(words, entry) || key_prefix_matches(keys, entry))
                && !words_exact(words, entry)
            {
                continue;
            }
            let mut candidate: Option<(f32, bool)> = None;
            let mut score = 1.0f32;
            for ((query, query_key), (word, key)) in words
                .iter()
                .zip(keys)
                .zip(entry.words.iter().zip(&entry.keys))
            {
                score = score.min(word_score(query, query_key, word, key));
                if score < 0.5 {
                    break;
                }
            }
            if score >= 0.5 {
                let mut normal = score;
                if keys.len() < entry.keys.len() {
                    normal *= keys.len() as f32 / entry.keys.len() as f32;
                }
                if normal >= 0.5 {
                    candidate = Some((normal, false));
                }
            }
            if matches!(prefix, PrefixState::Unique(unique) if unique == index) {
                candidate = Some(match candidate {
                    Some((normal, _)) => (normal.clamp(0.9, 1.0), true),
                    None => (0.9, true),
                });
            }
            let Some((score, early)) = candidate else {
                continue;
            };
            match best {
                None => best = Some((index, score, early)),
                Some((_, best_score, _)) if score > best_score => {
                    second = second.max(best_score);
                    best = Some((index, score, early));
                }
                Some(_) => second = second.max(score),
            }
        }
        let top = best.map_or(second, |(_, score, _)| score.max(second));
        let unique = match best {
            Some((index, score, early)) if score > second + 1e-4 => {
                Some((VocabRef(index as u32), score, early))
            }
            _ => None,
        };
        (unique, top)
    }

    fn knows(&self, word: &str, key: &str) -> bool {
        let candidates = self.prefix_candidates(word, key);
        if candidates.iter().any(|&index| {
            let entry = &self.entries[index as usize];
            entry
                .words
                .iter()
                .zip(&entry.keys)
                .any(|(candidate, candidate_key)| {
                    word_score(word, key, candidate, candidate_key) >= 0.5
                })
        }) {
            return true;
        }
        self.entries.iter().any(|entry| {
            entry
                .words
                .iter()
                .zip(&entry.keys)
                .any(|(candidate, candidate_key)| {
                    word_score(word, key, candidate, candidate_key) >= 0.5
                })
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub command: CommandId,
    pub target: Option<VocabRef>,
    pub number: Option<u32>,
    pub text: Option<String>,
    pub early: bool,
    pub confidence: f32,
    pub unambiguous: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Revision {
    Keep,
    Correct(Match),
    Cancel,
    Unresolved(String),
}

#[derive(Clone, Debug, Default)]
pub struct Matcher {
    last: Option<Match>,
    raw: String,
    tokens: Vec<String>,
    keys: Vec<String>,
    spans: Vec<(usize, usize)>,
    phrase_words: Vec<String>,
    phrase_keys: Vec<String>,
    phrase_spans: Vec<(usize, usize)>,
    unresolved: Vec<String>,
}

struct Candidate {
    command: CommandId,
    score: f32,
    target: Option<VocabRef>,
    number: Option<u32>,
    text: Option<String>,
    early: bool,
    unambiguous: bool,
    consumed: usize,
}

impl Matcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revise(
        &mut self,
        partial: &str,
        pack: &LanguagePack,
        vocab: &Vocabulary,
        registry: &Registry,
    ) -> Revision {
        self.raw.clear();
        self.raw.push_str(partial);
        split_words(
            partial,
            pack,
            &mut self.tokens,
            &mut self.keys,
            &mut self.spans,
        );
        let base = self.leading_skip(pack);
        let (clause_end, compound) = self.detect_compound(base, pack, registry);
        let candidate = self.best_candidate(pack, vocab, registry, base, clause_end, compound);
        let revision = match &candidate {
            Some(candidate) => {
                let found = Match {
                    command: candidate.command,
                    target: candidate.target,
                    number: candidate.number,
                    text: candidate.text.clone(),
                    early: candidate.early,
                    confidence: candidate.score,
                    unambiguous: candidate.unambiguous,
                };
                if self.last.as_ref() == Some(&found) {
                    Revision::Keep
                } else {
                    self.last = Some(found.clone());
                    Revision::Correct(found)
                }
            }
            None => {
                if self.last.take().is_some() {
                    Revision::Cancel
                } else {
                    Revision::Keep
                }
            }
        };
        let consumed = candidate.as_ref().map_or(base, |c| c.consumed);
        self.collect_unresolved(consumed, pack, vocab);
        if candidate.is_none()
            && !matches!(revision, Revision::Cancel)
            && let Some(word) = self.unresolved.last()
        {
            return Revision::Unresolved(word.clone());
        }
        revision
    }

    pub fn last(&self) -> Option<&Match> {
        self.last.as_ref()
    }

    pub fn unresolved(&self) -> &[String] {
        &self.unresolved
    }

    pub fn reset(&mut self) {
        self.last = None;
        self.unresolved.clear();
    }

    fn leading_skip(&self, pack: &LanguagePack) -> usize {
        let len = self.tokens.len();
        let mut pos = 0;
        'outer: loop {
            for list in [&pack.wake_phrases, &pack.fillers, &pack.conjunctions] {
                for phrase in list {
                    if phrase_at(&self.tokens, pos, len, phrase) {
                        pos += phrase.len();
                        continue 'outer;
                    }
                }
            }
            break;
        }
        pos
    }

    fn detect_compound(
        &mut self,
        base: usize,
        pack: &LanguagePack,
        registry: &Registry,
    ) -> (usize, bool) {
        let len = self.tokens.len();
        let mut sep = base;
        while sep < len {
            let Some(phrase) = pack
                .conjunctions
                .iter()
                .find(|phrase| phrase_at(&self.tokens, sep, len, phrase))
            else {
                sep += 1;
                continue;
            };
            let mut next = sep + phrase.len();
            loop {
                let mut progressed = false;
                for list in [&pack.fillers, &pack.conjunctions] {
                    if let Some(found) = list
                        .iter()
                        .find(|candidate| phrase_at(&self.tokens, next, len, candidate))
                    {
                        next += found.len();
                        progressed = true;
                        break;
                    }
                }
                if !progressed {
                    break;
                }
            }
            if next < len && self.starts_with_command(next, pack, registry) {
                return (sep, true);
            }
            sep += 1;
        }
        (len, false)
    }

    fn starts_with_command(
        &mut self,
        start: usize,
        pack: &LanguagePack,
        registry: &Registry,
    ) -> bool {
        let len = self.tokens.len();
        if start >= len {
            return false;
        }
        for (_, command) in registry.iter() {
            for phrase in &command.phrases {
                if phrase.lang != pack.code() {
                    continue;
                }
                split_words(
                    &phrase.text,
                    pack,
                    &mut self.phrase_words,
                    &mut self.phrase_keys,
                    &mut self.phrase_spans,
                );
                let phrase_len = self.phrase_words.len();
                if phrase_len == 0 || start + phrase_len > len {
                    continue;
                }
                if (0..phrase_len).all(|i| self.tokens[start + i] == self.phrase_words[i]) {
                    return true;
                }
            }
        }
        false
    }

    fn best_candidate(
        &mut self,
        pack: &LanguagePack,
        vocab: &Vocabulary,
        registry: &Registry,
        base: usize,
        clause_end: usize,
        compound: bool,
    ) -> Option<Candidate> {
        let mut best: Option<Candidate> = None;
        let mut second = 0.0f32;
        for (id, command) in registry.iter() {
            let mut command_best: Option<Candidate> = None;
            for phrase in &command.phrases {
                if phrase.lang != pack.code() {
                    continue;
                }
                split_words(
                    &phrase.text,
                    pack,
                    &mut self.phrase_words,
                    &mut self.phrase_keys,
                    &mut self.phrase_spans,
                );
                if let Some(candidate) =
                    self.eval_phrase(id, command, vocab, pack, base, clause_end)
                    && command_best
                        .as_ref()
                        .is_none_or(|b| candidate.score > b.score)
                {
                    command_best = Some(candidate);
                }
            }
            if let Some(candidate) = command_best {
                if best.as_ref().is_none_or(|b| candidate.score > b.score) {
                    if let Some(previous) = best.replace(candidate) {
                        second = second.max(previous.score);
                    }
                } else {
                    second = second.max(candidate.score);
                }
            }
        }
        let mut candidate = best?;
        if candidate.score <= second + 1e-4 {
            candidate.unambiguous = false;
        }
        if compound {
            candidate.unambiguous = false;
        }
        candidate.score = candidate.score.clamp(0.0, 1.0);
        Some(candidate)
    }

    fn eval_phrase(
        &self,
        id: CommandId,
        command: &Command,
        vocab: &Vocabulary,
        pack: &LanguagePack,
        base: usize,
        clause_end: usize,
    ) -> Option<Candidate> {
        let available = clause_end.saturating_sub(base);
        let phrase_len = self.phrase_words.len();
        if available < phrase_len || phrase_len == 0 {
            return None;
        }
        if (0..phrase_len).any(|index| self.tokens[base + index] != self.phrase_words[index]) {
            return None;
        }
        let matched = phrase_len;
        let full = true;
        let mut score = 1.0f32;
        let mut target = None;
        let mut number = None;
        let mut text = None;
        let mut early = false;
        let mut unambiguous = false;
        let mut consumed = base + matched;
        if full {
            let rest_start = base + matched;
            match command.arg {
                ArgSpec::None => {
                    if rest_start == clause_end
                        || all_fillers(pack, &self.tokens, rest_start, clause_end)
                    {
                        unambiguous = true;
                        consumed = clause_end;
                    } else {
                        score /= 1.0 + (clause_end - rest_start) as f32;
                    }
                }
                ArgSpec::Target => {
                    if rest_start < clause_end {
                        if let Some((reference, target_score, target_early)) =
                            self.resolve_target(vocab, pack, rest_start, clause_end)
                        {
                            target = Some(reference);
                            score = score.min(target_score);
                            early = target_early;
                            unambiguous = true;
                            consumed = clause_end;
                        } else {
                            score *= 0.5;
                        }
                    }
                }
                ArgSpec::Number => {
                    if rest_start < clause_end {
                        let mut value = None;
                        let mut valid = true;
                        let mut pos = rest_start;
                        while pos < clause_end {
                            if let Some(n) = filler_starting(pack, &self.tokens, pos, clause_end) {
                                pos += n;
                                continue;
                            }
                            if value.is_none()
                                && let Some(found) = pack.number_value(&self.tokens[pos])
                            {
                                value = Some(found);
                                pos += 1;
                                continue;
                            }
                            valid = false;
                            break;
                        }
                        if valid && value.is_some() {
                            number = value;
                            unambiguous = true;
                            consumed = clause_end;
                        } else {
                            score *= 0.5;
                        }
                    }
                }
                ArgSpec::Text => {
                    if rest_start < clause_end
                        && let Some(&(token_start, _)) = self.spans.get(rest_start)
                    {
                        let mut start = token_start;
                        while start > 0 {
                            let Some(previous) = self.raw[..start].chars().next_back() else {
                                break;
                            };
                            if previous.is_whitespace() || previous.is_alphanumeric() {
                                break;
                            }
                            start -= previous.len_utf8();
                        }
                        let end = if clause_end < self.tokens.len() {
                            self.spans
                                .get(clause_end)
                                .map_or(self.raw.len(), |&(offset, _)| offset)
                        } else {
                            self.raw.len()
                        };
                        let value = self.raw.get(start..end).unwrap_or("").trim();
                        if !value.is_empty() {
                            text = Some(value.to_owned());
                            unambiguous = true;
                            consumed = clause_end;
                        }
                    }
                }
            }
        }
        if score < 0.2 {
            return None;
        }
        Some(Candidate {
            command: id,
            score,
            target,
            number,
            text,
            early,
            unambiguous,
            consumed,
        })
    }

    fn resolve_target(
        &self,
        vocab: &Vocabulary,
        pack: &LanguagePack,
        start: usize,
        end: usize,
    ) -> Option<(VocabRef, f32, bool)> {
        let mut best: Option<(VocabRef, f32, usize, bool)> = None;
        let mut tied = false;
        let mut left = start;
        while left < end {
            let mut right = end;
            loop {
                let has_number = (left..right)
                    .any(|index| pack.number_value(&self.tokens[index]).is_some());
                let only_numbers = has_number
                    && (left..right)
                        .filter(|&index| !is_filler_word(pack, &self.tokens[index]))
                        .all(|index| pack.number_value(&self.tokens[index]).is_some());
                if left < right
                    && !only_numbers
                    && let Some((reference, score, early)) =
                        vocab.resolve(&self.tokens[left..right], &self.keys[left..right])
                {
                    let span = right - left;
                    let replace = match best {
                        None => true,
                        Some((current, best_score, best_span, _)) => {
                            if score > best_score + 1e-4
                                || ((score - best_score).abs() <= 1e-4 && span > best_span)
                            {
                                true
                            } else {
                                if (score - best_score).abs() <= 1e-4
                                    && span == best_span
                                    && reference != current
                                {
                                    tied = true;
                                }
                                false
                            }
                        }
                    };
                    if replace {
                        best = Some((reference, score, span, early));
                        tied = false;
                    }
                }
                let trim = filler_ending(pack, &self.tokens, left, right).or_else(|| {
                    (right > left && pack.number_value(&self.tokens[right - 1]).is_some())
                        .then_some(1)
                });
                match trim {
                    Some(n) => right -= n,
                    None => break,
                }
            }
            if best.is_some_and(|(_, score, _, _)| score >= 0.999) {
                break;
            }
            match filler_starting(pack, &self.tokens, left, end) {
                Some(n) if left + n <= end => left += n,
                _ => break,
            }
        }
        if tied {
            return None;
        }
        best.map(|(reference, score, _, early)| (reference, score, early))
    }

    fn collect_unresolved(&mut self, consumed: usize, pack: &LanguagePack, vocab: &Vocabulary) {
        self.unresolved.clear();
        for index in consumed..self.tokens.len() {
            let word = self.tokens[index].clone();
            if word.chars().count() < 2 {
                continue;
            }
            if word.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if pack.number_value(&word).is_some() {
                continue;
            }
            if is_filler_word(pack, &word) {
                continue;
            }
            if vocab.knows(&word, &self.keys[index]) {
                continue;
            }
            if self.unresolved.last() != Some(&word) {
                self.unresolved.push(word);
            }
        }
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn english_command(id: u32, phrase: &str, arg: ArgSpec) -> (CommandId, Command) {
        let mut command = Command::new(phrase, arg, Source::Daemon);
        command.phrases.push(Phrase::new("en", phrase));
        (CommandId(id), command)
    }

    fn setup() -> (LanguagePack, Registry, Vocabulary, Matcher) {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let (id, command) = english_command(1, "click", ArgSpec::Target);
        registry.insert(id, command);
        let vocab = Vocabulary::new();
        (pack, registry, vocab, Matcher::new())
    }

    fn correct(revision: Revision) -> Match {
        match revision {
            Revision::Correct(found) => found,
            other => panic!("expected Correct, got {other:?}"),
        }
    }

    #[test]
    fn partial_match_starts_on_unambiguous_prefix() {
        let (pack, registry, mut vocab, mut matcher) = setup();
        let send = vocab.insert("Send", VocabKind::Icon, &pack);

        let early = correct(matcher.revise("click s", &pack, &vocab, &registry));
        assert!(!early.unambiguous);
        assert_eq!(early.target, None);

        let start = correct(matcher.revise("click sen", &pack, &vocab, &registry));
        assert!(start.unambiguous);
        assert_eq!(start.command, CommandId(1));
        assert_eq!(start.target, Some(send));
        assert!(start.confidence > 0.8);

        assert_eq!(matcher.revise("click sen", &pack, &vocab, &registry), Revision::Keep);
    }

    #[test]
    fn corrects_on_next_chunk() {
        let (pack, registry, mut vocab, mut matcher) = setup();
        let send = vocab.insert("Send", VocabKind::Icon, &pack);
        let search = vocab.insert("Search", VocabKind::Icon, &pack);

        let first = correct(matcher.revise("click sen", &pack, &vocab, &registry));
        assert_eq!(first.target, Some(send));
        assert!(first.unambiguous);

        let revised = correct(matcher.revise("click search", &pack, &vocab, &registry));
        assert_eq!(revised.target, Some(search));
        assert!(revised.unambiguous);
    }

    #[test]
    fn ambiguous_targets_are_not_unambiguous() {
        let (pack, registry, mut vocab, mut matcher) = setup();
        vocab.insert("Send", VocabKind::Icon, &pack);
        vocab.insert("Sandbox", VocabKind::Icon, &pack);

        let found = correct(matcher.revise("click sen", &pack, &vocab, &registry));
        assert_eq!(found.target, None);
        assert!(!found.unambiguous);
    }

    #[test]
    fn ambiguous_commands_stay_deterministic() {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        for (id, source) in [(CommandId(1), Source::Daemon), (CommandId(2), Source::Core)] {
            let mut command = Command::new("stop", ArgSpec::None, source);
            command.phrases.push(Phrase::new("en", "stop"));
            registry.insert(id, command);
        }
        let vocab = Vocabulary::new();
        let mut matcher = Matcher::new();

        let found = correct(matcher.revise("stop", &pack, &vocab, &registry));
        assert_eq!(found.command, CommandId(1));
        assert!(!found.unambiguous);
    }

    #[test]
    fn spanish_pack_is_data_only() {
        let es = LanguagePack::new(
            "es",
            &[("cero", 0), ("uno", 1), ("dos", 2), ("tres", 3)],
            &[("click", "clic"), ("open", "abrir")],
        );
        let mut registry = Registry::new();
        assert!(registry.add_pack_command(
            CommandId(1),
            "click",
            ArgSpec::Target,
            Source::Daemon,
            &es,
        ));
        let mut vocab = Vocabulary::new();
        let enviar = vocab.insert("Enviar", VocabKind::Icon, &es);
        let config = vocab.insert("Configuración", VocabKind::Ocr, &es);
        let mut matcher = Matcher::new();

        let found = correct(matcher.revise("clic envia", &es, &vocab, &registry));
        assert_eq!(found.target, Some(enviar));
        assert!(found.unambiguous);

        let accented = correct(matcher.revise("clic configuracion", &es, &vocab, &registry));
        assert_eq!(accented.target, Some(config));
        assert!(accented.unambiguous);

        assert_eq!(es.number_value("tres"), Some(3));
        assert_eq!(es.phrase("click"), Some("clic"));
    }

    #[test]
    fn number_argument_resolves_words_and_digits() {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let (id, command) = english_command(1, "press", ArgSpec::Number);
        registry.insert(id, command);
        let vocab = Vocabulary::new();
        let mut matcher = Matcher::new();

        let word = correct(matcher.revise("press three", &pack, &vocab, &registry));
        assert_eq!(word.number, Some(3));
        assert!(word.unambiguous);

        let digit = correct(matcher.revise("press 7", &pack, &vocab, &registry));
        assert_eq!(digit.number, Some(7));
        assert!(digit.unambiguous);

        let bare = correct(matcher.revise("press", &pack, &vocab, &registry));
        assert_eq!(bare.number, None);
        assert!(!bare.unambiguous);
    }

    #[test]
    fn unknown_words_are_reported() {
        let (pack, registry, mut vocab, mut matcher) = setup();
        vocab.insert("Send", VocabKind::Icon, &pack);

        assert_eq!(
            matcher.revise("banana", &pack, &vocab, &registry),
            Revision::Unresolved("banana".into())
        );

        let found = correct(matcher.revise("click banana", &pack, &vocab, &registry));
        assert_eq!(found.target, None);
        assert!(!found.unambiguous);
        assert_eq!(matcher.unresolved(), ["banana"]);
    }

    #[test]
    fn registry_add_and_remove_at_runtime() {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let (id, command) = english_command(7, "open", ArgSpec::None);
        assert_eq!(registry.insert(id, command), None);
        assert_eq!(registry.len(), 1);
        assert!(registry.get(id).is_some());

        let vocab = Vocabulary::new();
        let mut matcher = Matcher::new();
        let found = correct(matcher.revise("open", &pack, &vocab, &registry));
        assert_eq!(found.command, id);
        assert!(found.unambiguous);

        assert!(registry.remove(id).is_some());
        assert!(registry.is_empty());
        assert!(registry.get(id).is_none());
        matcher.reset();
        assert_eq!(
            matcher.revise("open", &pack, &vocab, &registry),
            Revision::Unresolved("open".into())
        );
    }

    #[test]
    fn fuzzy_matching_survives_stt_errors() {
        let (pack, registry, mut vocab, _) = setup();
        let send = vocab.insert("Send", VocabKind::Icon, &pack);

        for partial in ["click snd", "click sendd"] {
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(partial, &pack, &vocab, &registry));
            assert_eq!(found.command, CommandId(1), "{partial}");
            assert_eq!(found.target, Some(send), "{partial}");
            assert!(found.unambiguous, "{partial}");
        }
        let mut matcher = Matcher::new();
        assert_eq!(
            matcher.revise("clik send", &pack, &vocab, &registry),
            Revision::Unresolved("clik".into())
        );
        assert!(matcher.last().is_none());
    }

    #[test]
    fn phrases_are_filtered_by_language() {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let (id, command) = english_command(1, "click", ArgSpec::Target);
        registry.insert(id, command);
        let es = LanguagePack::new("es", &[("tres", 3)], &[("click", "clic")]);
        let vocab = Vocabulary::new();
        let mut matcher = Matcher::new();

        let found = correct(matcher.revise("click", &pack, &vocab, &registry));
        assert_eq!(found.command, id);

        matcher.reset();
        assert_eq!(
            matcher.revise("click", &es, &vocab, &registry),
            Revision::Unresolved("click".into())
        );
    }

    #[test]
    fn cancel_after_match_disappears() {
        let (pack, registry, mut vocab, mut matcher) = setup();
        vocab.insert("Send", VocabKind::Icon, &pack);
        let _ = correct(matcher.revise("click sen", &pack, &vocab, &registry));
        assert_eq!(matcher.revise("", &pack, &vocab, &registry), Revision::Cancel);
        assert_eq!(matcher.last(), None);
    }

    const EVAL_COMMANDS: &[(&str, ArgSpec)] = &[
        ("click", ArgSpec::Target),
        ("open", ArgSpec::Target),
        ("close", ArgSpec::Target),
        ("type", ArgSpec::Target),
        ("search", ArgSpec::Target),
        ("select", ArgSpec::Target),
        ("scroll", ArgSpec::Target),
        ("delete", ArgSpec::Target),
        ("press", ArgSpec::Number),
        ("undo", ArgSpec::None),
        ("stop", ArgSpec::None),
        ("cancel", ArgSpec::None),
        ("send", ArgSpec::None),
        ("go", ArgSpec::None),
    ];

    const EVAL_TARGETS: &[&str] = &[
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

    fn eval_fixture() -> (LanguagePack, Registry, Vocabulary) {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        for (index, (key, arg)) in EVAL_COMMANDS.iter().enumerate() {
            let mut command = Command::new(key, *arg, Source::Core);
            command.phrases.push(Phrase::new("en", key));
            registry.insert(CommandId(index as u32 + 1), command);
        }
        let mut vocab = Vocabulary::new();
        for target in EVAL_TARGETS {
            vocab.insert(target, VocabKind::Ocr, &pack);
        }
        (pack, registry, vocab)
    }

    #[test]
    fn short_word_stt_edits_match() {
        let (pack, registry, vocab) = eval_fixture();
        for utterance in [
            "opem Settings",
            "oen Close",
            "oben Close",
            "tye Help",
            "tybe Inbox",
            "serect Play",
            "unto",
            "sop",
        ] {
            let mut matcher = Matcher::new();
            let _ = matcher.revise(utterance, &pack, &vocab, &registry);
            assert!(
                matcher.last().is_none(),
                "mistyped verb matched: {utterance} -> {:?}",
                matcher.last()
            );
        }
        let cases: &[(&str, &str, Option<&str>)] = &[
            ("open Settings", "open", Some("Settings")),
            ("type Help", "type", Some("Help")),
            ("select Play", "select", Some("Play")),
            ("undo", "undo", None),
            ("stop", "stop", None),
        ];
        for &(utterance, command_key, target) in cases {
            let id = registry
                .iter()
                .find(|(_, command)| command.key == command_key)
                .expect("command")
                .0;
            let expected_target = target.map(|name| {
                let index = EVAL_TARGETS
                    .iter()
                    .position(|candidate| *candidate == name)
                    .expect("target");
                VocabRef(index as u32)
            });
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert!(found.unambiguous, "{utterance}");
            assert_eq!(found.command, id, "{utterance}");
            assert_eq!(found.target, expected_target, "{utterance}");
            assert_eq!(found.number, None, "{utterance}");
        }
    }

    #[test]
    fn unrelated_short_words_do_not_match() {
        let (pack, registry, mut vocab, _) = setup();
        let send = vocab.insert("Send", VocabKind::Icon, &pack);
        vocab.insert("On", VocabKind::Ocr, &pack);
        vocab.insert("Undo", VocabKind::Ocr, &pack);

        let mut matcher = Matcher::new();
        assert_eq!(
            matcher.revise("mud Send", &pack, &vocab, &registry),
            Revision::Unresolved("mud".into())
        );

        matcher.reset();
        assert_eq!(
            matcher.revise("zip Send", &pack, &vocab, &registry),
            Revision::Unresolved("zip".into())
        );

        matcher.reset();
        let missing = correct(matcher.revise("click zip", &pack, &vocab, &registry));
        assert_eq!(missing.target, None);
        assert!(!missing.unambiguous);
        assert_eq!(matcher.unresolved(), ["zip"]);

        matcher.reset();
        let short = correct(matcher.revise("click in", &pack, &vocab, &registry));
        assert_eq!(short.target, None);
        assert!(!short.unambiguous);

        matcher.reset();
        let tied = correct(matcher.revise("click and", &pack, &vocab, &registry));
        assert_eq!(tied.target, None);
        assert!(!tied.unambiguous);

        matcher.reset();
        let resolved = correct(matcher.revise("click send", &pack, &vocab, &registry));
        assert_eq!(resolved.target, Some(send));
        assert!(resolved.unambiguous);
    }

    fn feature_fixture() -> (LanguagePack, Registry, Vocabulary) {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let defs: &[(&str, ArgSpec)] = &[
            ("click", ArgSpec::Target),
            ("open", ArgSpec::Target),
            ("select", ArgSpec::Target),
            ("delete", ArgSpec::Target),
            ("send", ArgSpec::None),
            ("undo", ArgSpec::None),
            ("press", ArgSpec::Number),
        ];
        for (index, (key, arg)) in defs.iter().enumerate() {
            let mut command = Command::new(key, *arg, Source::Daemon);
            command.phrases.push(Phrase::new("en", key));
            registry.insert(CommandId(index as u32 + 1), command);
        }
        let mut vocab = Vocabulary::new();
        for text in [
            "settings",
            "send",
            "slider",
            "previous tab",
            "tab",
            "help",
            "find and replace",
            "inbox",
            "file",
        ] {
            vocab.insert(text, VocabKind::Ocr, &pack);
        }
        (pack, registry, vocab)
    }

    fn target_text<'a>(vocab: &'a Vocabulary, found: &Match) -> Option<&'a str> {
        found
            .target
            .and_then(|reference| vocab.get(reference))
            .map(VocabEntry::text)
    }

    #[test]
    fn wake_fillers_and_between_fillers() {
        let (pack, registry, vocab) = feature_fixture();
        let cases: &[(&str, &str, Option<&str>)] = &[
            ("lupa open settings please", "open", Some("settings")),
            (
                "hey lupa can you select the previous tab",
                "select",
                Some("previous tab"),
            ),
            ("okay click send", "click", Some("send")),
            (
                "hey lupus please open settings now",
                "open",
                Some("settings"),
            ),
            (
                "hey looper select the previous tab for me",
                "select",
                Some("previous tab"),
            ),
            ("go ahead and click the send button", "click", Some("send")),
            (
                "could you open the find and replace button",
                "open",
                Some("find and replace"),
            ),
            ("please press the twelve key", "press", None),
        ];
        for &(utterance, key, target) in cases {
            let id = registry
                .iter()
                .find(|(_, command)| command.key == key)
                .expect("command")
                .0;
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert!(found.unambiguous, "{utterance}");
            assert_eq!(found.command, id, "{utterance}");
            assert_eq!(target_text(&vocab, &found), target, "{utterance}");
        }
    }

    #[test]
    fn compound_utterances_mark_unambiguous_false() {
        let (pack, registry, vocab) = feature_fixture();
        let cases: &[(&str, &str, Option<&str>)] = &[
            (
                "lupa select previous tab and delete it",
                "select",
                Some("previous tab"),
            ),
            ("open settings and click slider", "open", Some("settings")),
            ("hey lupa click send then undo", "click", Some("send")),
            ("undo and click send", "undo", None),
        ];
        for &(utterance, key, target) in cases {
            let id = registry
                .iter()
                .find(|(_, command)| command.key == key)
                .expect("command")
                .0;
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert!(!found.unambiguous, "{utterance}");
            assert_eq!(found.command, id, "{utterance}");
            assert_eq!(target_text(&vocab, &found), target, "{utterance}");
        }
        let mut matcher = Matcher::new();
        let direct = correct(matcher.revise("click find and replace", &pack, &vocab, &registry));
        assert!(direct.unambiguous);
        assert_eq!(target_text(&vocab, &direct), Some("find and replace"));
    }

    #[test]
    fn number_phrase_does_not_bind_to_a_target() {
        let (pack, registry, vocab) = feature_fixture();
        let mut matcher = Matcher::new();
        let found = correct(matcher.revise("select number five", &pack, &vocab, &registry));
        assert_eq!(found.command, CommandId(3));
        assert_eq!(found.target, None);
        assert!(!found.unambiguous);

        let mut matcher = Matcher::new();
        let pressed = correct(matcher.revise("press the five key", &pack, &vocab, &registry));
        assert_eq!(pressed.command, CommandId(7));
        assert_eq!(pressed.number, Some(5));
        assert!(pressed.unambiguous);
    }

    #[test]
    fn chatter_does_not_match() {
        let (pack, registry, vocab) = feature_fixture();
        for utterance in [
            "the quick brown fox",
            "can you believe it",
            "please thank you",
            "okay",
            "hey lupa",
            "help me please",
            "i think so",
            "nothing to click here",
        ] {
            let mut matcher = Matcher::new();
            let _ = matcher.revise(utterance, &pack, &vocab, &registry);
            assert!(matcher.last().is_none(), "{utterance}");
        }
    }

    #[test]
    fn spanish_wake_fillers_and_compounds_are_data_only() {
        let es = LanguagePack::new(
            "es",
            &[("cero", 0), ("uno", 1), ("dos", 2), ("tres", 3)],
            &[("click", "clic"), ("delete", "borrar")],
        )
        .with_wake_phrases(&["oye lupa"])
        .with_fillers(&["por favor", "el", "la"])
        .with_conjunctions(&["y"]);
        let mut registry = Registry::new();
        assert!(registry.add_pack_command(
            CommandId(1),
            "click",
            ArgSpec::Target,
            Source::Daemon,
            &es,
        ));
        assert!(registry.add_pack_command(
            CommandId(2),
            "delete",
            ArgSpec::None,
            Source::Daemon,
            &es,
        ));
        let mut vocab = Vocabulary::new();
        let enviar = vocab.insert("Enviar", VocabKind::Icon, &es);
        let mut matcher = Matcher::new();
        let found = correct(matcher.revise("oye lupa por favor clic el enviar", &es, &vocab, &registry));
        assert!(found.unambiguous);
        assert_eq!(found.command, CommandId(1));
        assert_eq!(found.target, Some(enviar));

        let mut matcher = Matcher::new();
        let compound = correct(matcher.revise("clic enviar y borrar", &es, &vocab, &registry));
        assert!(!compound.unambiguous);
        assert_eq!(compound.command, CommandId(1));
        assert_eq!(compound.target, Some(enviar));
    }

    fn text_fixture() -> (LanguagePack, Registry, Vocabulary) {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        assert!(registry.add_pack_command(
            CommandId(1),
            "type",
            ArgSpec::Text,
            Source::Core,
            &pack,
        ));
        let (id, command) = english_command(2, "click", ArgSpec::Target);
        registry.insert(id, command);
        let mut vocab = Vocabulary::new();
        vocab.insert("hello", VocabKind::Icon, &pack);
        vocab.insert("send", VocabKind::Icon, &pack);
        vocab.insert("hello world", VocabKind::Ocr, &pack);
        (pack, registry, vocab)
    }

    #[test]
    fn english_type_aliases_are_pack_phrases() {
        let pack = LanguagePack::english();
        assert_eq!(pack.phrase("type"), Some("type"));
        assert_eq!(
            pack.phrases_for("type").collect::<Vec<_>>(),
            ["type", "write", "enter", "say"]
        );
        let (_, registry, _) = text_fixture();
        let command = registry.get(CommandId(1)).expect("type command");
        let phrases: Vec<&str> = command
            .phrases
            .iter()
            .map(|phrase| phrase.text.as_str())
            .collect();
        assert_eq!(phrases, ["type", "write", "enter", "say"]);
        assert!(command.phrases.iter().all(|phrase| phrase.lang == "en"));
        assert_eq!(command.arg, ArgSpec::Text);
    }

    #[test]
    fn point_phrases_parse_target_text() {
        let pack = LanguagePack::english();
        assert_eq!(pack.phrase("point"), Some("where is"));
        assert_eq!(
            pack.phrases_for("point").collect::<Vec<_>>(),
            ["where is", "show me", "draw", "circle", "point to", "point at"]
        );
        let mut registry = Registry::new();
        assert!(registry.add_pack_command(
            CommandId(1),
            "point",
            ArgSpec::Text,
            Source::Core,
            &pack,
        ));
        let vocab = Vocabulary::new();
        let cases: &[(&str, &str)] = &[
            ("where is the Save button", "the Save button"),
            ("show me Cancel", "Cancel"),
            ("draw a circle around Send", "a circle around Send"),
            ("circle Save", "Save"),
            ("point to Save", "Save"),
            ("point at Close", "Close"),
        ];
        for &(utterance, expected) in cases {
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert_eq!(found.command, CommandId(1), "{utterance}");
            assert_eq!(found.text.as_deref(), Some(expected), "{utterance}");
            assert!(found.unambiguous, "{utterance}");
        }
    }

    #[test]
    fn command_verbs_match_exact_tokens_or_aliases_only() {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        assert!(registry.add_pack_command(
            CommandId(1),
            "click",
            ArgSpec::Target,
            Source::Core,
            &pack,
        ));
        assert!(registry.add_pack_command(
            CommandId(2),
            "press",
            ArgSpec::Number,
            Source::Core,
            &pack,
        ));
        assert!(registry.add_pack_command(
            CommandId(3),
            "type",
            ArgSpec::Text,
            Source::Core,
            &pack,
        ));
        assert!(registry.add_pack_command(
            CommandId(4),
            "point",
            ArgSpec::Text,
            Source::Core,
            &pack,
        ));
        let mut vocab = Vocabulary::new();
        vocab.insert("Settings", VocabKind::Ocr, &pack);
        for utterance in [
            "close Settings",
            "search Settings",
            "drag Settings",
            "drag to Settings",
            "open Settings",
            "delete Settings",
            "select Settings",
            "scroll down",
            "go to Settings",
            "switch to Settings",
            "clicking Settings",
            "cli Settings",
            "writ hello",
        ] {
            let mut matcher = Matcher::new();
            let _ = matcher.revise(utterance, &pack, &vocab, &registry);
            assert!(
                matcher.last().is_none(),
                "unexpected match for {utterance:?}: {:?}",
                matcher.last()
            );
        }
        let mut compound = Matcher::new();
        let found = correct(compound.revise(
            "type hello and click Settings",
            &pack,
            &vocab,
            &registry,
        ));
        assert!(!found.unambiguous);

        for (utterance, expected) in [
            ("click Settings", 1),
            ("press 2", 2),
            ("type hello", 3),
            ("write hello", 3),
            ("enter hello", 3),
            ("say hello", 3),
            ("where is Settings", 4),
            ("show me Settings", 4),
            ("draw a circle around Settings", 4),
            ("circle Settings", 4),
            ("point to Settings", 4),
            ("point at Settings", 4),
        ] {
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert!(found.unambiguous, "{utterance}");
            assert_eq!(found.command, CommandId(expected), "{utterance}");
        }
    }

    #[test]
    fn draw_tool_phrases_are_in_pack() {
        let pack = LanguagePack::english();
        assert_eq!(
            pack.phrases_for("draw").collect::<Vec<_>>(),
            ["let me draw", "stop drawing"]
        );
        let mut registry = Registry::new();
        assert!(registry.add_pack_command(
            CommandId(1),
            "draw",
            ArgSpec::None,
            Source::Core,
            &pack,
        ));
        assert!(!registry.get(CommandId(1)).unwrap().tool);
        registry.insert(
            CommandId(2),
            Command::new("draw", ArgSpec::None, Source::Core)
                .with_tool(true),
        );
        assert!(registry.get(CommandId(2)).unwrap().tool);
    }

    #[test]
    fn text_argument_keeps_verbatim_remainder() {
        let (pack, registry, vocab) = text_fixture();
        let cases: &[(&str, &str)] = &[
            ("type hello world", "hello world"),
            ("type Hello, World!", "Hello, World!"),
            ("type Don't stop, 42 times!", "Don't stop, 42 times!"),
            ("type forty two", "forty two"),
            ("type hello world   ", "hello world"),
            ("type \"Hello\"", "\"Hello\""),
            ("write Please call me.", "Please call me."),
            ("write please call me", "please call me"),
            ("enter new line", "new line"),
            ("say hello there", "hello there"),
            ("type hello please", "hello please"),
            ("hey lupa please type The Report Now!", "The Report Now!"),
        ];
        for &(utterance, expected) in cases {
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert_eq!(found.command, CommandId(1), "{utterance}");
            assert_eq!(found.text.as_deref(), Some(expected), "{utterance}");
            assert_eq!(found.target, None, "{utterance}");
            assert_eq!(found.number, None, "{utterance}");
            assert!(found.unambiguous, "{utterance}");
        }
        let mut matcher = Matcher::new();
        let first = correct(matcher.revise("type hel", &pack, &vocab, &registry));
        assert_eq!(first.text.as_deref(), Some("hel"));
        let second = correct(matcher.revise("type hello", &pack, &vocab, &registry));
        assert_eq!(second.text.as_deref(), Some("hello"));
        assert_eq!(
            matcher.revise("type hello", &pack, &vocab, &registry),
            Revision::Keep
        );
    }

    #[test]
    fn text_argument_empty_and_compound() {
        let (pack, registry, vocab) = text_fixture();
        let mut matcher = Matcher::new();
        let empty = correct(matcher.revise("type", &pack, &vocab, &registry));
        assert_eq!(empty.command, CommandId(1));
        assert_eq!(empty.text, None);
        assert!(!empty.unambiguous);

        let mut matcher = Matcher::new();
        let compound = correct(matcher.revise("type hello and click send", &pack, &vocab, &registry));
        assert_eq!(compound.command, CommandId(1));
        assert_eq!(compound.text.as_deref(), Some("hello"));
        assert_eq!(compound.target, None);
        assert!(!compound.unambiguous);

        let mut matcher = Matcher::new();
        let compound_punctuation = correct(matcher.revise(
            "type Hello, World! and click send",
            &pack,
            &vocab,
            &registry,
        ));
        assert_eq!(compound_punctuation.command, CommandId(1));
        assert_eq!(
            compound_punctuation.text.as_deref(),
            Some("Hello, World!")
        );
        assert!(!compound_punctuation.unambiguous);

        let mut matcher = Matcher::new();
        let plain = correct(matcher.revise("type hello and goodbye", &pack, &vocab, &registry));
        assert_eq!(plain.command, CommandId(1));
        assert_eq!(plain.text.as_deref(), Some("hello and goodbye"));
        assert!(plain.unambiguous);

        let mut matcher = Matcher::new();
        let chained = correct(matcher.revise(
            "write hello world then click send",
            &pack,
            &vocab,
            &registry,
        ));
        assert_eq!(chained.command, CommandId(1));
        assert_eq!(chained.text.as_deref(), Some("hello world"));
        assert!(!chained.unambiguous);

        let mut matcher = Matcher::new();
        let no_text = correct(matcher.revise("type and click send", &pack, &vocab, &registry));
        assert_eq!(no_text.command, CommandId(1));
        assert_eq!(no_text.text, None);
        assert!(!no_text.unambiguous);
    }

    fn prefix_fixture() -> (LanguagePack, Registry, Vocabulary) {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let (id, command) = english_command(1, "click", ArgSpec::Target);
        registry.insert(id, command);
        let mut vocab = Vocabulary::new();
        for text in [
            "Search",
            "Send",
            "Settings",
            "Previous Tab",
            "Previous Page",
        ] {
            vocab.insert(text, VocabKind::Ocr, &pack);
        }
        (pack, registry, vocab)
    }

    #[test]
    fn unique_prefix_sets_early_and_ambiguity_does_not_fire() {
        let (pack, registry, vocab) = prefix_fixture();
        let search = VocabRef(0);
        let settings = VocabRef(2);
        let previous_tab = VocabRef(3);

        let mut matcher = Matcher::new();
        let full = correct(matcher.revise("click search", &pack, &vocab, &registry));
        assert_eq!(full.target, Some(search));
        assert!(!full.early);
        assert!(full.unambiguous);

        for (utterance, target) in [
            ("click sear", search),
            ("click searc", search),
            ("click sett", settings),
            ("click previous ta", previous_tab),
        ] {
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert_eq!(found.command, CommandId(1), "{utterance}");
            assert_eq!(found.target, Some(target), "{utterance}");
            assert!(found.early, "{utterance}");
            assert!(found.unambiguous, "{utterance}");
            assert_eq!(
                matcher.revise(utterance, &pack, &vocab, &registry),
                Revision::Keep,
                "{utterance}"
            );
        }

        for utterance in ["click se", "click sea", "click previ", "click previous"] {
            let mut matcher = Matcher::new();
            let found = correct(matcher.revise(utterance, &pack, &vocab, &registry));
            assert_eq!(found.target, None, "{utterance}");
            assert!(!found.early, "{utterance}");
            assert!(!found.unambiguous, "{utterance}");
        }
    }

    #[test]
    fn prefix_contradiction_corrects_and_retracts() {
        let (pack, registry, vocab) = prefix_fixture();
        let search = VocabRef(0);
        let send = VocabRef(1);
        let settings = VocabRef(2);

        let mut matcher = Matcher::new();
        let first = correct(matcher.revise("click searc", &pack, &vocab, &registry));
        assert_eq!(first.target, Some(search));
        assert!(first.early);
        let second = correct(matcher.revise("click sett", &pack, &vocab, &registry));
        assert_eq!(second.target, Some(settings));
        assert!(second.early);
        assert!(second.unambiguous);
        assert_eq!(matcher.last(), Some(&second));
        let third = correct(matcher.revise("click send", &pack, &vocab, &registry));
        assert_eq!(third.target, Some(send));
        assert!(!third.early);
        assert!(third.unambiguous);
        assert_eq!(matcher.last(), Some(&third));

        let mut matcher = Matcher::new();
        let early = correct(matcher.revise("click searc", &pack, &vocab, &registry));
        assert!(early.early);
        let retracted = correct(matcher.revise("click", &pack, &vocab, &registry));
        assert_eq!(retracted.target, None);
        assert!(!retracted.early);
        assert!(!retracted.unambiguous);
        assert_eq!(matcher.last(), Some(&retracted));
    }

    #[test]
    fn predicted_full_word_partials_fire_and_correct() {
        let (pack, registry, vocab) = prefix_fixture();
        let search = VocabRef(0);
        let send = VocabRef(1);
        let mut matcher = Matcher::new();
        let predicted = correct(matcher.revise("click send", &pack, &vocab, &registry));
        assert_eq!(predicted.target, Some(send));
        assert!(!predicted.early);
        assert!(predicted.unambiguous);
        let changed = correct(matcher.revise("click search", &pack, &vocab, &registry));
        assert_eq!(changed.target, Some(search));
        assert!(changed.unambiguous);
        assert_eq!(
            matcher.revise("click search", &pack, &vocab, &registry),
            Revision::Keep
        );
    }

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }
    }

    #[test]
    fn fast_path_p99_under_one_ms() {
        let pack = LanguagePack::english();
        let mut registry = Registry::new();
        let verbs = [
            "click", "open", "select", "press", "type", "find", "close", "drag", "focus", "mark",
        ];
        for (index, verb) in verbs.iter().enumerate() {
            let arg = if *verb == "press" {
                ArgSpec::Number
            } else {
                ArgSpec::Target
            };
            let (id, command) = english_command(index as u32, verb, arg);
            registry.insert(id, command);
        }

        let syllables = [
            "ka", "lo", "mi", "ne", "su", "ta", "ri", "vo", "ze", "pu", "dra", "fen", "gor", "hil",
            "jun", "mar",
        ];
        let mut rng = Lcg(0x5eed_5eed);
        let mut vocab = Vocabulary::new();
        for _ in 0..2000 {
            let first = syllables[(rng.next() % syllables.len() as u64) as usize];
            let second = syllables[(rng.next() % syllables.len() as u64) as usize];
            vocab.insert(&format!("{first}{second}"), VocabKind::Icon, &pack);
        }

        let mut matcher = Matcher::new();
        let mut samples = Vec::with_capacity(10_000);
        for index in 0..10_000 {
            let verb = verbs[index % verbs.len()];
            let word_index = (rng.next() % 2000) as u32;
            let text = vocab.get(VocabRef(word_index)).expect("vocab entry").text();
            let partial = if index % 3 == 0 {
                format!("{verb} {}", &text[..text.len() - 1])
            } else {
                format!("{verb} {text}")
            };
            let mut best = Duration::MAX;
            for _ in 0..3 {
                let start = Instant::now();
                let _ = matcher.revise(&partial, &pack, &vocab, &registry);
                best = best.min(start.elapsed());
            }
            samples.push(best);
        }
        samples.sort_unstable();
        let total: Duration = samples.iter().sum();
        let p50 = samples[samples.len() / 2];
        let p99 = samples[samples.len() * 99 / 100];
        eprintln!("fast path p50 {p50:?} p99 {p99:?} total {total:?} over 10k queries");
        if cfg!(debug_assertions) {
            eprintln!("debug build, timing assertion skipped");
        } else {
            assert!(
                p99 < Duration::from_millis(1),
                "fast path p99 {p99:?} exceeds 1 ms"
            );
        }
    }
}
