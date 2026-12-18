use std::fmt;

use lupa_eyes::WaitCondition;
use lupa_hands::batch::{Batch, Button};
use lupa_hands::motion::Point;
use lupa_mind::{
    Action, Backend, CancelToken, DaemonCatalog, ParseError, Token, Usage,
    build_request_with_window_and_daemon,
};

use crate::types::{Config, Observation};

#[derive(Debug)]
pub enum ThinkError {
    Backend(lupa_mind::Error),
    Parse(ParseError),
}

impl fmt::Display for ThinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend(error) => write!(f, "backend: {error}"),
            Self::Parse(error) => write!(f, "parse: {error}"),
        }
    }
}

impl std::error::Error for ThinkError {}

pub fn think<B: Backend + ?Sized>(
    backend: &B,
    observation: &Observation,
    request: &str,
    cancel: CancelToken,
) -> Result<(Action, Usage), ThinkError> {
    think_with_catalog(backend, observation, request, cancel, None)
}

pub fn think_with_catalog<B: Backend + ?Sized>(
    backend: &B,
    observation: &Observation,
    request: &str,
    cancel: CancelToken,
    catalog: Option<&DaemonCatalog>,
) -> Result<(Action, Usage), ThinkError> {
    let mut req = build_request_with_window_and_daemon(
        &observation.scene,
        request,
        &observation.window_title,
        &observation.window_app,
        catalog,
    );
    req.cancel = cancel;
    if backend.accepts_images() {
        req.image = observation.image.as_deref().cloned();
    }
    let mut output = String::new();
    let usage = backend
        .complete(&req, &mut |Token(chunk)| output.push_str(&chunk))
        .map_err(ThinkError::Backend)?;
    let action = Action::parse_with_catalog(&output, catalog).map_err(ThinkError::Parse)?;
    Ok((action, usage))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActError {
    UnknownElement(u32),
    Key(String),
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownElement(id) => write!(f, "unknown element #{id}"),
            Self::Key(message) => write!(f, "key error: {message}"),
        }
    }
}

impl std::error::Error for ActError {}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Verify {
    None,
    NextFrame,
    Condition(WaitCondition),
}

pub(crate) fn verify_for(action: &Action) -> Verify {
    match action {
        Action::Click { .. } | Action::Type { .. } | Action::Key { .. } | Action::Scroll { .. } => {
            Verify::NextFrame
        }
        Action::WaitText { text } => Verify::Condition(WaitCondition::TextAppears(text.clone())),
        Action::Delegate { .. }
        | Action::Say { .. }
        | Action::Point { .. }
        | Action::Open { .. }
        | Action::Daemon { .. }
        | Action::Tool { .. }
        | Action::WatchClick { .. }
        | Action::WatchType { .. }
        | Action::Done => Verify::None,
    }
}

pub(crate) fn condition_matches(observation: &Observation, condition: &WaitCondition) -> bool {
    match condition {
        WaitCondition::TextAppears(text) => text_present(observation, text),
        WaitCondition::TextDisappears(text) => !text_present(observation, text),
        WaitCondition::RegionChanges(rect) => observation
            .changed
            .iter()
            .any(|changed| changed.intersects(rect)),
    }
}

fn text_present(observation: &Observation, text: &str) -> bool {
    let needle = text.to_lowercase();
    if observation
        .scene
        .screen_text
        .to_lowercase()
        .contains(&needle)
    {
        return true;
    }
    observation.elements.iter().any(|element| {
        element
            .label()
            .is_some_and(|label| label.to_lowercase().contains(&needle))
    })
}

pub fn action_to_batch(
    action: &Action,
    observation: &Observation,
    config: &Config,
) -> Result<Option<Batch>, ActError> {
    let preset = config.motion;
    let wait_ms = config.verify_timeout_ms;
    let batch = match action {
        Action::Click { element } => {
            let center = center_of(observation, *element)?;
            Batch::new()
                .move_to(center, preset)
                .click(Button::Left)
                .wait_for_change(wait_ms)
        }
        Action::Type { element, text } => {
            let center = center_of(observation, *element)?;
            Batch::new()
                .move_to(center, preset)
                .click(Button::Left)
                .type_text(text)
                .wait_for_change(wait_ms)
        }
        Action::Key { modifiers, key } => {
            let mut chord = modifiers.join("+");
            if !chord.is_empty() {
                chord.push('+');
            }
            chord.push_str(key);
            Batch::new()
                .key(&chord)
                .map_err(|error| ActError::Key(error.to_string()))?
                .wait_for_change(wait_ms)
        }
        Action::Scroll {
            element,
            direction,
            amount,
        } => {
            let center = center_of(observation, *element)?;
            let amount = *amount as f32;
            let (dx, dy) = match direction {
                lupa_mind::ScrollDirection::Up => (0.0, amount),
                lupa_mind::ScrollDirection::Down => (0.0, -amount),
                lupa_mind::ScrollDirection::Left => (-amount, 0.0),
                lupa_mind::ScrollDirection::Right => (amount, 0.0),
            };
            Batch::new()
                .move_to(center, preset)
                .scroll(dx, dy)
                .wait_for_change(wait_ms)
        }
        Action::WaitText { .. }
        | Action::Delegate { .. }
        | Action::Say { .. }
        | Action::Point { .. }
        | Action::Open { .. }
        | Action::Daemon { .. }
        | Action::Tool { .. }
        | Action::WatchClick { .. }
        | Action::WatchType { .. }
        | Action::Done => {
            return Ok(None);
        }
    };
    Ok(Some(batch))
}

fn center_of(observation: &Observation, element: u32) -> Result<Point, ActError> {
    let el = observation
        .elements
        .iter()
        .find(|el| el.id.0 == element)
        .ok_or(ActError::UnknownElement(element))?;
    Ok(Point::new(
        el.rect.x as f32 + el.rect.w as f32 / 2.0,
        el.rect.y as f32 + el.rect.h as f32 / 2.0,
    ))
}
