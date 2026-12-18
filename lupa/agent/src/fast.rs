use std::collections::{BTreeMap, HashMap};

use lupa_core::ids::ElementId;
use lupa_intents::{
    ArgSpec, Command, CommandId, LanguagePack, Match, Matcher, Phrase, Registry, Source, VocabKind,
    Vocabulary,
};
use lupa_mind::Action;

use crate::types::Observation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastCommand {
    ClickTarget,
    ClickNumber,
    TypeText,
    Point,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FastHit {
    pub action: Action,
    pub window: u64,
    pub command: CommandId,
    pub early: bool,
    pub prefix_len: usize,
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FastFeedResult {
    Keep,
    Match(FastHit),
    Retracted,
}

struct WindowEntry {
    element: ElementId,
    text: String,
    kind: VocabKind,
}

pub struct FastPath {
    pack: LanguagePack,
    registry: Registry,
    matcher: Matcher,
    vocab: Vocabulary,
    targets: Vec<(u64, ElementId)>,
    commands: HashMap<u32, FastCommand>,
    windows: BTreeMap<u64, Vec<WindowEntry>>,
    active: bool,
    last_partial: Option<String>,
}

impl Default for FastPath {
    fn default() -> Self {
        Self::new()
    }
}

impl FastPath {
    pub fn new() -> Self {
        Self {
            pack: LanguagePack::english(),
            registry: Registry::new(),
            matcher: Matcher::new(),
            vocab: Vocabulary::new(),
            targets: Vec::new(),
            commands: HashMap::new(),
            windows: BTreeMap::new(),
            active: false,
            last_partial: None,
        }
    }

    pub fn register_command(
        &mut self,
        id: CommandId,
        phrase: &str,
        arg: ArgSpec,
        kind: FastCommand,
    ) {
        if !self
            .registry
            .add_pack_command(id, phrase, arg, Source::Core, &self.pack)
        {
            let mut command = Command::new(phrase, arg, Source::Core);
            command.phrases.push(Phrase::new(self.pack.code(), phrase));
            self.registry.insert(id, command);
        }
        self.commands.insert(id.0, kind);
        self.matcher.reset();
        self.active = false;
        self.last_partial = None;
    }

    pub fn update_observation(&mut self, observation: &Observation) {
        let mut entries = Vec::new();
        for element in &observation.elements {
            let (text, kind) = match (element.text.as_deref(), element.icon_label.as_deref()) {
                (Some(text), _) => (text, VocabKind::Ocr),
                (None, Some(label)) => (label, VocabKind::Icon),
                (None, None) => continue,
            };
            if text.trim().is_empty() {
                continue;
            }
            entries.push(WindowEntry {
                element: element.id,
                text: text.to_owned(),
                kind,
            });
        }
        self.windows.insert(observation.window, entries);
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.vocab.clear();
        self.targets.clear();
        for (window, entries) in &self.windows {
            for entry in entries {
                let reference = self.vocab.insert(&entry.text, entry.kind, &self.pack);
                debug_assert_eq!(reference.0 as usize, self.targets.len());
                self.targets.push((*window, entry.element));
            }
        }
        self.matcher.reset();
        self.active = false;
        self.last_partial = None;
    }

    pub fn reset(&mut self) {
        self.matcher.reset();
        self.active = false;
        self.last_partial = None;
    }

    pub(crate) fn revise(&mut self, partial: &str) -> FastFeedResult {
        self.matcher
            .revise(partial, &self.pack, &self.vocab, &self.registry);
        if self.last_partial.as_deref() == Some(partial) {
            return FastFeedResult::Keep;
        }
        self.last_partial = Some(partial.to_owned());
        let current = self
            .matcher
            .last()
            .cloned()
            .filter(|found| found.unambiguous);
        let hit = current.and_then(|found| self.build_hit(found, partial));
        match hit {
            Some(hit) => {
                self.active = true;
                FastFeedResult::Match(hit)
            }
            None => {
                let retracted = self.active;
                self.active = false;
                if retracted {
                    FastFeedResult::Retracted
                } else {
                    FastFeedResult::Keep
                }
            }
        }
    }

    fn build_hit(&self, found: Match, partial: &str) -> Option<FastHit> {
        let command = *self.commands.get(&found.command.0)?;
        let prefix_len = trailing_word_len(partial);
        let complete = !found.early || ends_with_boundary(partial);
        match command {
            FastCommand::ClickTarget => {
                let reference = found.target?;
                let (window, element) = *self.targets.get(reference.0 as usize)?;
                Some(FastHit {
                    action: Action::Click { element: element.0 },
                    window,
                    command: found.command,
                    early: found.early,
                    prefix_len,
                    complete,
                })
            }
            FastCommand::ClickNumber => {
                let number = found.number?;
                let window = self.window_with_element(number)?;
                Some(FastHit {
                    action: Action::Click { element: number },
                    window,
                    command: found.command,
                    early: found.early,
                    prefix_len,
                    complete,
                })
            }
            FastCommand::TypeText => {
                let text = found.text?;
                if text.trim().is_empty() {
                    return None;
                }
                Some(FastHit {
                    action: Action::Type { element: 0, text },
                    window: 0,
                    command: found.command,
                    early: false,
                    prefix_len: 0,
                    complete: true,
                })
            }
            FastCommand::Point => {
                let query = found.text?;
                if query.trim().is_empty() {
                    return None;
                }
                Some(FastHit {
                    action: Action::Point { query },
                    window: 0,
                    command: found.command,
                    early: false,
                    prefix_len: 0,
                    complete: true,
                })
            }
        }
    }

    pub fn feed(&mut self, partial: &str) -> Option<FastHit> {
        match self.revise(partial) {
            FastFeedResult::Match(hit) => Some(hit),
            FastFeedResult::Keep | FastFeedResult::Retracted => None,
        }
    }

    fn window_with_element(&self, element: u32) -> Option<u64> {
        self.windows.iter().find_map(|(window, entries)| {
            entries
                .iter()
                .any(|entry| entry.element.0 == element)
                .then_some(*window)
        })
    }
}

fn ends_with_boundary(partial: &str) -> bool {
    partial
        .chars()
        .last()
        .is_some_and(|c| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
}

fn trailing_word_len(partial: &str) -> usize {
    partial
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '\'' || *c == '\u{2019}')
        .count()
}
