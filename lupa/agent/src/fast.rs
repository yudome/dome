use std::collections::{BTreeMap, HashMap};

use lupa_core::ids::ElementId;
use lupa_intents::{
    ArgSpec, Command, CommandId, LanguagePack, Match, Matcher, Phrase, Registry, Source, VocabKind,
    Vocabulary,
};
use lupa_mind::{Action, ScrollDirection};
use serde_json::{Value, json};

use crate::types::Observation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastCommand {
    ClickTarget,
    ClickNumber,
    TypeText,
    Point,
    OpenApp,
    Workspace,
    Scroll,
    PlayPause,
    NextTrack,
    PreviousTrack,
    Mute,
    Unmute,
    VolumeUp,
    VolumeDown,
}

#[derive(Clone, Copy, Debug)]
pub struct AppCommand {
    pub id: CommandId,
    pub key: &'static str,
    pub label: &'static str,
    pub arg: ArgSpec,
    pub kind: Option<FastCommand>,
    pub tool: bool,
    pub icon: Option<&'static str>,
}

pub const APP_COMMANDS: &[AppCommand] = &[
    AppCommand {
        id: CommandId(1),
        key: "click",
        label: "Click",
        arg: ArgSpec::Target,
        kind: Some(FastCommand::ClickTarget),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(2),
        key: "press",
        label: "Press",
        arg: ArgSpec::Number,
        kind: Some(FastCommand::ClickNumber),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(3),
        key: "type",
        label: "Type",
        arg: ArgSpec::Text,
        kind: Some(FastCommand::TypeText),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(4),
        key: "point",
        label: "Point",
        arg: ArgSpec::Text,
        kind: Some(FastCommand::Point),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(5),
        key: "draw",
        label: "Draw",
        arg: ArgSpec::None,
        kind: None,
        tool: true,
        icon: Some("nf-md-pencil"),
    },
    AppCommand {
        id: CommandId(6),
        key: "open",
        label: "Open",
        arg: ArgSpec::Text,
        kind: Some(FastCommand::OpenApp),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(7),
        key: "workspace",
        label: "Workspace",
        arg: ArgSpec::Number,
        kind: Some(FastCommand::Workspace),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(8),
        key: "scroll",
        label: "Scroll",
        arg: ArgSpec::Text,
        kind: Some(FastCommand::Scroll),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(9),
        key: "play",
        label: "Play/Pause",
        arg: ArgSpec::None,
        kind: Some(FastCommand::PlayPause),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(10),
        key: "next",
        label: "Next Track",
        arg: ArgSpec::None,
        kind: Some(FastCommand::NextTrack),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(11),
        key: "previous",
        label: "Previous Track",
        arg: ArgSpec::None,
        kind: Some(FastCommand::PreviousTrack),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(12),
        key: "mute",
        label: "Mute",
        arg: ArgSpec::None,
        kind: Some(FastCommand::Mute),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(13),
        key: "unmute",
        label: "Unmute",
        arg: ArgSpec::None,
        kind: Some(FastCommand::Unmute),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(14),
        key: "volume-up",
        label: "Volume Up",
        arg: ArgSpec::None,
        kind: Some(FastCommand::VolumeUp),
        tool: false,
        icon: None,
    },
    AppCommand {
        id: CommandId(15),
        key: "volume-down",
        label: "Volume Down",
        arg: ArgSpec::None,
        kind: Some(FastCommand::VolumeDown),
        tool: false,
        icon: None,
    },
];

pub fn register_app_commands(
    mut register: impl FnMut(CommandId, &'static str, ArgSpec, FastCommand),
) {
    for command in APP_COMMANDS {
        if let Some(kind) = command.kind {
            register(command.id, command.key, command.arg, kind);
        }
    }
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
            FastCommand::OpenApp => {
                let app = found.text?;
                let app = app.trim();
                if app.is_empty() {
                    return None;
                }
                Some(FastHit {
                    action: daemon_action("apps.open", json!({ "open": app })),
                    window: 0,
                    command: found.command,
                    early: false,
                    prefix_len: 0,
                    complete: true,
                })
            }
            FastCommand::Workspace => {
                let number = found.number?;
                Some(FastHit {
                    action: daemon_action("workspaces.focus", json!({ "focus": number })),
                    window: 0,
                    command: found.command,
                    early: false,
                    prefix_len: 0,
                    complete: true,
                })
            }
            FastCommand::Scroll => {
                let text = found.text?;
                let (direction, amount) = self.parse_scroll(&text)?;
                Some(FastHit {
                    action: Action::Scroll {
                        element: 0,
                        direction,
                        amount,
                    },
                    window: 0,
                    command: found.command,
                    early: false,
                    prefix_len: 0,
                    complete: true,
                })
            }
            FastCommand::PlayPause => Some(fixed_daemon_hit(
                found.command,
                "media.playPause",
                json!({}),
            )),
            FastCommand::NextTrack => Some(fixed_daemon_hit(
                found.command,
                "media.next",
                json!({}),
            )),
            FastCommand::PreviousTrack => Some(fixed_daemon_hit(
                found.command,
                "media.previous",
                json!({}),
            )),
            FastCommand::Mute => Some(fixed_daemon_hit(
                found.command,
                "audio.mute",
                json!({ "id": 0, "muted": true }),
            )),
            FastCommand::Unmute => Some(fixed_daemon_hit(
                found.command,
                "audio.mute",
                json!({ "id": 0, "muted": false }),
            )),
            FastCommand::VolumeUp => Some(fixed_daemon_hit(
                found.command,
                "audio.step",
                json!({ "step": 0.1 }),
            )),
            FastCommand::VolumeDown => Some(fixed_daemon_hit(
                found.command,
                "audio.step",
                json!({ "step": -0.1 }),
            )),
        }
    }

    fn parse_scroll(&self, text: &str) -> Option<(ScrollDirection, u32)> {
        let mut words = text.split_whitespace();
        let direction = match words.next()?.to_ascii_lowercase().as_str() {
            "up" => ScrollDirection::Up,
            "down" => ScrollDirection::Down,
            "left" => ScrollDirection::Left,
            "right" => ScrollDirection::Right,
            _ => return None,
        };
        let amount = match words.next() {
            Some(word) => self
                .pack
                .number_value(&word.to_ascii_lowercase())
                .filter(|amount| *amount > 0)?,
            None => 3,
        };
        if words.next().is_some() {
            return None;
        }
        Some((direction, amount))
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

fn daemon_action(name: &str, args: Value) -> Action {
    Action::Daemon {
        name: name.to_owned(),
        args: args.to_string(),
    }
}

fn fixed_daemon_hit(command: CommandId, name: &str, args: Value) -> FastHit {
    FastHit {
        action: daemon_action(name, args),
        window: 0,
        command,
        early: false,
        prefix_len: 0,
        complete: true,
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
