use crate::{Lupa, screen::Screen};
use rune::{Drag, El, Phase, PhysicalInput, PhysicalKeyCode, PointerButton, PointerEvent, Tx, WheelEvent, dom_code};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const KEYS: &[(u16, &str)] = &[
    (1, "Escape"), (2, "Digit1"), (3, "Digit2"), (4, "Digit3"), (5, "Digit4"), (6, "Digit5"), (7, "Digit6"), (8, "Digit7"), (9, "Digit8"), (10, "Digit9"), (11, "Digit0"), (12, "Minus"), (13, "Equal"), (14, "Backspace"), (15, "Tab"),
    (16, "KeyQ"), (17, "KeyW"), (18, "KeyE"), (19, "KeyR"), (20, "KeyT"), (21, "KeyY"), (22, "KeyU"), (23, "KeyI"), (24, "KeyO"), (25, "KeyP"), (26, "BracketLeft"), (27, "BracketRight"), (28, "Enter"), (29, "ControlLeft"),
    (30, "KeyA"), (31, "KeyS"), (32, "KeyD"), (33, "KeyF"), (34, "KeyG"), (35, "KeyH"), (36, "KeyJ"), (37, "KeyK"), (38, "KeyL"), (39, "Semicolon"), (40, "Quote"), (41, "Backquote"), (42, "ShiftLeft"), (43, "Backslash"),
    (44, "KeyZ"), (45, "KeyX"), (46, "KeyC"), (47, "KeyV"), (48, "KeyB"), (49, "KeyN"), (50, "KeyM"), (51, "Comma"), (52, "Period"), (53, "Slash"), (54, "ShiftRight"), (55, "NumpadMultiply"), (56, "AltLeft"), (57, "Space"), (58, "CapsLock"),
    (59, "F1"), (60, "F2"), (61, "F3"), (62, "F4"), (63, "F5"), (64, "F6"), (65, "F7"), (66, "F8"), (67, "F9"), (68, "F10"), (69, "NumLock"), (70, "ScrollLock"),
    (71, "Numpad7"), (72, "Numpad8"), (73, "Numpad9"), (74, "NumpadSubtract"), (75, "Numpad4"), (76, "Numpad5"), (77, "Numpad6"), (78, "NumpadAdd"), (79, "Numpad1"), (80, "Numpad2"), (81, "Numpad3"), (82, "Numpad0"), (83, "NumpadDecimal"),
    (86, "IntlBackslash"), (87, "F11"), (88, "F12"), (89, "IntlRo"), (92, "Convert"), (93, "KanaMode"), (94, "NonConvert"), (96, "NumpadEnter"), (97, "ControlRight"), (98, "NumpadDivide"), (99, "PrintScreen"), (100, "AltRight"),
    (102, "Home"), (103, "ArrowUp"), (104, "PageUp"), (105, "ArrowLeft"), (106, "ArrowRight"), (107, "End"), (108, "ArrowDown"), (109, "PageDown"), (110, "Insert"), (111, "Delete"),
    (117, "NumpadEqual"), (119, "Pause"), (121, "NumpadComma"), (122, "Lang1"), (123, "Lang2"), (124, "IntlYen"), (125, "MetaLeft"), (126, "MetaRight"), (127, "ContextMenu"),
    (183, "F13"), (184, "F14"), (185, "F15"), (186, "F16"), (187, "F17"), (188, "F18"), (189, "F19"), (190, "F20"), (191, "F21"), (192, "F22"), (193, "F23"), (194, "F24"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command { #[default] Ctrl, Super }

pub fn code(key: PhysicalKeyCode, command: Command) -> Option<u16> {
    let name = dom_code(key)?;
    let name = match (cfg!(target_os = "macos") && command == Command::Ctrl, name) { (true, "MetaLeft") => "ControlLeft", (true, "MetaRight") => "ControlRight", (true, "ControlLeft") => "MetaLeft", (true, "ControlRight") => "MetaRight", _ => name };
    KEYS.iter().find(|k| k.1 == name).map(|k| k.0)
}

fn button(b: PointerButton) -> Option<u16> { Some(match b { PointerButton::Primary => 0x110, PointerButton::Secondary => 0x111, PointerButton::Middle => 0x112, PointerButton::Back => 0x113, PointerButton::Forward => 0x114, _ => return None }) }

pub fn place(x: f32, y: f32, w: f32, h: f32, size: [u32; 2]) -> Option<[f64; 2]> {
    let (w, h, pw, ph) = (f64::from(w), f64::from(h), f64::from(size[0]), f64::from(size[1]));
    if w <= 0.0 || h <= 0.0 || pw == 0.0 || ph == 0.0 { return None }
    let by = (w / pw).min(h / ph);
    let at = |v: f32, all: f64, shown: f64| ((f64::from(v) - (all - shown) / 2.0) / shown).clamp(0.0, 1.0);
    Some([at(x, w, pw * by), at(y, h, ph * by)])
}

#[derive(Default)]
pub struct Hands { pub on: bool, pub command: Command, pub trouble: String, keys: BTreeSet<u16>, buttons: BTreeSet<u16> }

impl Hands {
    pub fn press(&mut self, code: u16, down: bool) -> Option<Value> {
        let news = if down { self.keys.insert(code) } else { self.keys.remove(&code) };
        news.then(|| json!({"input": {"key": [code, down]}}))
    }

    pub fn click(&mut self, code: u16, down: bool) -> Option<Value> {
        let news = if down { self.buttons.insert(code) } else { self.buttons.remove(&code) };
        news.then(|| json!({"input": {"button": [code, down]}}))
    }

    pub fn let_go(&mut self) -> Option<Value> {
        let held = !self.keys.is_empty() || !self.buttons.is_empty();
        self.keys.clear();
        self.buttons.clear();
        held.then(|| json!({"input": {"release": true}}))
    }
}

impl Lupa {
    pub fn control(&mut self, on: bool) {
        if self.screen.hands.on == on { return }
        self.let_go();
        self.screen.hands.trouble.clear();
        self.screen.hands.on = on;
        let output = self.screen.output.clone();
        self.say(json!({"input": if on { json!({"take": output}) } else { Value::Null }}));
    }

    pub fn told_input(&mut self, v: &Value) { if let Some(why) = v["trouble"].as_str() { self.screen.hands = Hands { command: self.screen.hands.command, trouble: why.into(), ..Default::default() } } }

    pub fn let_go(&mut self) { if let Some(v) = self.screen.hands.let_go() { self.say(v) } }

    fn point(&mut self, x: f32, y: f32, w: f32, h: f32) { if let Some(at) = place(x, y, w, h, self.screen.size) { self.say(json!({"input": {"move": at}})) } }

    fn key(&mut self, e: &PhysicalInput) -> bool {
        match e {
            PhysicalInput::Key { key, pressed, .. } => { if let Some(v) = code(*key, self.screen.hands.command).and_then(|c| self.screen.hands.press(c, *pressed)) { self.say(v) } true }
            PhysicalInput::FocusLost => { self.let_go(); false }
            PhysicalInput::Modifiers(_) => false,
        }
    }
}

pub fn hold(picture: El, v: &Screen) -> El {
    if !v.hands.on { return picture.on_pointer_move_local(|s: &mut crate::Dome, e: PointerEvent, tx: &mut Tx| if !s.moved([e.x, e.y, e.w, e.h]) { tx.live_only() }) }
    picture.focusable(true)
        .pointer_buttons([PointerButton::Secondary, PointerButton::Middle, PointerButton::Back, PointerButton::Forward])
        .on_physical_input(|s: &mut crate::Dome, e, _| s.key(e))
        .on_focus_lost(|s: &mut crate::Dome, _| s.let_go())
        .on_pointer_move_local(|s: &mut crate::Dome, e: PointerEvent, tx: &mut Tx| { s.point(e.x, e.y, e.w, e.h); if !s.moved([e.x, e.y, e.w, e.h]) { tx.live_only() } })
        .on_drag(|s: &mut crate::Dome, d: &mut Drag, tx: &mut Tx| {
            s.point(d.x, d.y, d.w, d.h);
            let Some(b) = button(tx.button()) else { return };
            let v = match d.phase { Phase::Down => s.screen.hands.click(b, true), Phase::Up => s.screen.hands.click(b, false), Phase::Move => None };
            if let Some(v) = v { s.say(v) }
        })
        .on_wheel(|s: &mut crate::Dome, e: WheelEvent, tx: &mut Tx| { s.say(json!({"input": {"wheel": [-e.dx, -e.dy]}})); tx.live_only(); true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_name_is_one_rune_knows_and_no_code_is_twice() {
        for (n, name) in KEYS { assert!(rune::physical_key_from_dom(name).is_some(), "{n} {name}") }
        let codes: BTreeSet<_> = KEYS.iter().map(|k| k.0).collect();
        assert_eq!(codes.len(), KEYS.len());
        assert_eq!(code(PhysicalKeyCode::KeyA, Command::Ctrl), Some(30));
        assert_eq!(code(PhysicalKeyCode::SuperLeft, Command::Super), Some(125));
        assert_eq!(code(PhysicalKeyCode::SuperLeft, Command::Ctrl), Some(if cfg!(target_os = "macos") { 29 } else { 125 }));
    }

    #[test]
    fn a_held_key_goes_down_once_and_everything_is_let_go() {
        let mut h = Hands::default();
        assert!(h.press(30, true).is_some());
        assert!(h.press(30, true).is_none(), "the PC repeats held keys itself");
        assert!(h.press(31, false).is_none(), "a key it never saw go down");
        assert!(h.click(0x110, true).is_some());
        assert_eq!(h.let_go(), Some(json!({"input": {"release": true}})));
        assert_eq!(h.let_go(), None);
        assert!(h.press(30, false).is_none());
    }

    #[test]
    fn the_pointer_lands_right_beside_black_bars() {
        assert_eq!(place(500.0, 100.0, 1000.0, 1000.0, [1000, 500]), Some([0.5, 0.0]));
        assert_eq!(place(500.0, 500.0, 1000.0, 1000.0, [1000, 500]), Some([0.5, 0.5]));
        assert_eq!(place(1000.0, 750.0, 1000.0, 1000.0, [1000, 500]), Some([1.0, 1.0]));
        assert_eq!(place(1.0, 1.0, 10.0, 10.0, [0, 0]), None);
    }
}
