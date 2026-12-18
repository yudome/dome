use lupa_agent::{
    APP_COMMANDS, ElementInfo, FastPath, Observation, register_app_commands,
};
use lupa_core::ids::ElementId;
use lupa_eyes::{ElementKind, Rect};
use lupa_mind::{Action, ScrollDirection};
use serde_json::json;

use super::{Skip, SuiteOutput, SuiteResult};
use crate::dataset::intents::{self, PhraseCase, TARGETS};

fn daemon_action(name: &str, args: serde_json::Value) -> Action {
    Action::Daemon {
        name: name.to_owned(),
        args: args.to_string(),
    }
}

fn scroll_action(text: &str) -> Option<Action> {
    let mut words = text.split_whitespace();
    let direction = match words.next()?.to_ascii_lowercase().as_str() {
        "up" => ScrollDirection::Up,
        "down" => ScrollDirection::Down,
        "left" => ScrollDirection::Left,
        "right" => ScrollDirection::Right,
        _ => return None,
    };
    let amount = match words.next() {
        Some(word) => word.parse::<u32>().ok().filter(|amount| *amount > 0)?,
        None => 3,
    };
    if words.next().is_some() {
        return None;
    }
    Some(Action::Scroll {
        element: 0,
        direction,
        amount,
    })
}

fn expected_action(case: &PhraseCase) -> Option<Action> {
    match case.command.as_str() {
        "click" => {
            let target = case.target.as_deref()?;
            let index = TARGETS.iter().position(|item| *item == target)?;
            Some(Action::Click {
                element: 1000 + index as u32,
            })
        }
        "press" => Some(Action::Click {
            element: case.number?,
        }),
        "type" => Some(Action::Type {
            element: 0,
            text: case.text.clone()?,
        }),
        "point" => Some(Action::Point {
            query: case.text.clone()?,
        }),
        "open" => Some(daemon_action(
            "apps.open",
            json!({ "open": case.text.clone()? }),
        )),
        "scroll" => scroll_action(case.text.as_deref()?),
        "workspace" => Some(daemon_action(
            "workspaces.focus",
            json!({ "focus": case.number? }),
        )),
        "play" => Some(daemon_action("media.playPause", json!({}))),
        "next" => Some(daemon_action("media.next", json!({}))),
        "previous" => Some(daemon_action("media.previous", json!({}))),
        "mute" => Some(daemon_action(
            "audio.mute",
            json!({ "id": 0, "muted": true }),
        )),
        "unmute" => Some(daemon_action(
            "audio.mute",
            json!({ "id": 0, "muted": false }),
        )),
        "volume-up" => Some(daemon_action("audio.step", json!({ "step": 0.1 }))),
        "volume-down" => Some(daemon_action("audio.step", json!({ "step": -0.1 }))),
        _ => None,
    }
}

pub fn run() -> SuiteResult {
    let cases = intents::ensure().map_err(|e| Skip::new(format!("intents dataset: {e}")))?;
    let mut fast = FastPath::new();
    register_app_commands(|id, key, arg, kind| fast.register_command(id, key, arg, kind));
    let mut elements = Vec::new();
    for (index, target) in TARGETS.iter().enumerate() {
        elements.push(ElementInfo {
            id: ElementId(1000 + index as u32),
            rect: Rect::new(0, 0, 1, 1),
            kind: ElementKind::Text,
            text: Some((*target).to_string()),
            icon_label: None,
        });
    }
    for number in 0..=100u32 {
        elements.push(ElementInfo {
            id: ElementId(number),
            rect: Rect::new(0, 0, 1, 1),
            kind: ElementKind::Text,
            text: Some(format!("#{number}")),
            icon_label: None,
        });
    }
    fast.update_observation(&Observation {
        window: 1,
        window_title: String::new(),
        window_app: String::new(),
        scene: lupa_mind::Scene::default(),
        elements,
        changed: Vec::new(),
        image: None,
        focused_composer: false,
        frame_revision: None,
    });
    let mut correct = 0usize;
    let mut clean_correct = 0usize;
    let mut clean_total = 0usize;
    let mut noisy_correct = 0usize;
    let mut noisy_total = 0usize;
    let mut misses: Vec<String> = Vec::new();
    for case in &cases {
        let expected_id = APP_COMMANDS
            .iter()
            .find(|command| command.kind.is_some() && command.key == case.command)
            .map(|command| command.id)
            .ok_or_else(|| Skip::new(format!("unknown command {}", case.command)))?;
        fast.reset();
        let ok = match fast.feed(&case.utterance) {
            Some(hit) => {
                hit.command == expected_id && Some(hit.action) == expected_action(case)
            }
            None => false,
        };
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
