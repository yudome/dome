use lupa_eyes::ElementKind;
use lupa_mind::Action;

use crate::{Observation, classify};

#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Act(Action),
    Wait,
    Replan,
    Done,
}

#[derive(Default)]
pub(crate) struct Reflex {
    previous: Option<(String, lupa_eyes::Rect)>,
}

impl Reflex {
    pub fn next(&mut self, rule: &Action, obs: &Observation, request: &str, remaining_ms: u64) -> Decision {
        if remaining_ms == 0 {
            return Decision::Done;
        }
        let (prefix, destination) = match rule {
            Action::WatchClick { prefix } => (prefix.trim(), None),
            Action::WatchType { element, prefix } => {
                let Some(field) = obs.elements.iter().find(|e| e.id.0 == *element) else {
                    return Decision::Replan;
                };
                let blank_input = !obs.changed.is_empty()
                    && matches!(field.kind, ElementKind::Button | ElementKind::Text)
                    && field.label().is_none()
                    && field.rect.w >= field.rect.h.saturating_mul(4);
                if field.kind != ElementKind::Field && !blank_input {
                    return Decision::Replan;
                }
                (prefix.trim(), Some(field))
            }
            _ => return Decision::Replan,
        };
        let mut matches = obs.elements.iter().filter_map(|e| {
            let label = e.label()?.trim();
            let suffix = label.get(prefix.len()..)?;
            let role = match destination {
                None => matches!(e.kind, ElementKind::Button | ElementKind::Icon),
                Some(field) if !obs.changed.is_empty() => {
                    e.kind != ElementKind::Field && !e.rect.intersects(&field.rect)
                }
                Some(_) => e.kind == ElementKind::Text || (!prefix.is_empty() && e.kind == ElementKind::Button),
            };
            (role && label[..prefix.len()].eq_ignore_ascii_case(prefix)
                && (prefix.is_empty() || suffix.is_empty() || suffix.starts_with(char::is_whitespace)))
                .then_some((e, label, suffix.trim()))
        });
        let Some((source, label, text)) = matches.next() else {
            return Decision::Replan;
        };
        let action = if let Some(field) = destination {
            if matches.next().is_some() || text.is_empty() || text.len() > 512 || text.chars().any(char::is_control) {
                return Decision::Replan;
            }
            Action::Type { element: field.id.0, text: text.to_owned() }
        } else {
            Action::Click { element: source.id.0 }
        };
        if self.previous.as_ref().is_some_and(|(old, rect)| old == label && (destination.is_some() || *rect == source.rect)) {
            return Decision::Wait;
        }
        if classify(&action, obs, request).requires_confirm(false) {
            return Decision::Replan;
        }
        self.previous = Some((label.to_owned(), source.rect));
        Decision::Act(action)
    }
}
