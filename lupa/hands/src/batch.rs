use lupa_core::ids::AgentId;
use lupa_core::proto::{InputOp, op};

use crate::keys::{Chord, KeyError, parse_chord, parse_key};
use crate::motion::{Curve, Point, Preset, Stepper};

pub const DEFAULT_REFRESH_HZ: f32 = 120.0;
pub const DEFAULT_TARGET_WIDTH: f32 = 24.0;
pub const FLAG_PASTE: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Button {
    pub fn code(self) -> u16 {
        match self {
            Self::Left => 0x110,
            Self::Right => 0x111,
            Self::Middle => 0x112,
            Self::Back => 0x116,
            Self::Forward => 0x115,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Move { to: Point, preset: Preset },
    Click(Button),
    Double(Button),
    Drag { from: Point, to: Point, preset: Preset },
    Scroll { dx: f32, dy: f32 },
    Key(Chord),
    KeyDown(u16),
    KeyUp(u16),
    Text(String),
    WaitForChange { timeout_ms: u32 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    ops: Vec<Op>,
}

impl Batch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn move_to(mut self, to: Point, preset: Preset) -> Self {
        self.ops.push(Op::Move { to, preset });
        self
    }

    pub fn click(mut self, button: Button) -> Self {
        self.ops.push(Op::Click(button));
        self
    }

    pub fn double(mut self, button: Button) -> Self {
        self.ops.push(Op::Double(button));
        self
    }

    pub fn drag(mut self, from: Point, to: Point, preset: Preset) -> Self {
        self.ops.push(Op::Drag { from, to, preset });
        self
    }

    pub fn scroll(mut self, dx: f32, dy: f32) -> Self {
        self.ops.push(Op::Scroll { dx, dy });
        self
    }

    pub fn key(mut self, chord: &str) -> Result<Self, KeyError> {
        let chord = parse_chord(chord)?;
        self.ops.push(Op::Key(chord));
        Ok(self)
    }

    pub fn key_down(mut self, name: &str) -> Result<Self, KeyError> {
        let code = parse_key(name)?;
        self.ops.push(Op::KeyDown(code));
        Ok(self)
    }

    pub fn key_up(mut self, name: &str) -> Result<Self, KeyError> {
        let code = parse_key(name)?;
        self.ops.push(Op::KeyUp(code));
        Ok(self)
    }

    pub fn type_text(mut self, text: &str) -> Self {
        self.ops.push(Op::Text(text.to_owned()));
        self
    }

    pub fn wait_for_change(mut self, timeout_ms: u32) -> Self {
        self.ops.push(Op::WaitForChange { timeout_ms });
        self
    }

    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    pub fn emit<S: OpSink>(&self, start: Point, target_width: f32, refresh_hz: f32, sink: &mut S) {
        let mut cursor = start;
        let mut clock_ms = 0.0f32;
        for op in &self.ops {
            match op {
                Op::Move { to, preset } => {
                    let stepper =
                        Stepper::new(cursor, *to, target_width, Curve::new(*preset), refresh_hz);
                    let duration = stepper.duration_ms();
                    for sample in stepper {
                        sink.move_to(sample.pos.x, sample.pos.y, clock_ms + sample.at_ms);
                    }
                    clock_ms += duration;
                    cursor = *to;
                }
                Op::Click(button) => {
                    sink.button(*button, true, clock_ms);
                    sink.button(*button, false, clock_ms);
                }
                Op::Double(button) => {
                    for _ in 0..2 {
                        sink.button(*button, true, clock_ms);
                        sink.button(*button, false, clock_ms);
                    }
                }
                Op::Drag { from, to, preset } => {
                    sink.move_to(from.x, from.y, clock_ms);
                    sink.button(Button::Left, true, clock_ms);
                    let stepper =
                        Stepper::new(*from, *to, target_width, Curve::new(*preset), refresh_hz);
                    let duration = stepper.duration_ms();
                    for sample in stepper {
                        sink.move_to(sample.pos.x, sample.pos.y, clock_ms + sample.at_ms);
                    }
                    clock_ms += duration;
                    sink.button(Button::Left, false, clock_ms);
                    cursor = *to;
                }
                Op::Scroll { dx, dy } => sink.scroll(*dx, *dy, clock_ms),
                Op::Key(chord) => {
                    for code in chord.codes() {
                        sink.key(code, true, clock_ms);
                    }
                    sink.key(chord.key, true, clock_ms);
                    sink.key(chord.key, false, clock_ms);
                    for code in chord.codes().rev() {
                        sink.key(code, false, clock_ms);
                    }
                }
                Op::KeyDown(code) => sink.key(*code, true, clock_ms),
                Op::KeyUp(code) => sink.key(*code, false, clock_ms),
                Op::Text(text) => sink.paste(text, clock_ms),
                Op::WaitForChange { timeout_ms } => {
                    sink.wait_for_change(*timeout_ms, clock_ms);
                }
            }
        }
    }

    pub fn encode(&self, agent: AgentId, window: u64, out: &mut impl Extend<InputOp>) {
        self.encode_from(Point::new(0.0, 0.0), agent, window, out);
    }

    pub fn encode_from(
        &self,
        start: Point,
        agent: AgentId,
        window: u64,
        out: &mut impl Extend<InputOp>,
    ) {
        let mut sink = WireSink {
            agent,
            window,
            out,
            cursor: start,
        };
        self.emit(start, DEFAULT_TARGET_WIDTH, DEFAULT_REFRESH_HZ, &mut sink);
    }
}

pub trait OpSink {
    fn move_to(&mut self, x: f32, y: f32, at_ms: f32);
    fn button(&mut self, button: Button, down: bool, at_ms: f32);
    fn scroll(&mut self, dx: f32, dy: f32, at_ms: f32);
    fn key(&mut self, code: u16, down: bool, at_ms: f32);
    fn paste(&mut self, text: &str, at_ms: f32);
    fn wait_for_change(&mut self, timeout_ms: u32, at_ms: f32);
}

struct WireSink<'a, E> {
    agent: AgentId,
    window: u64,
    out: &'a mut E,
    cursor: Point,
}

fn ns(at_ms: f32) -> u64 {
    (at_ms.max(0.0) as f64 * 1_000_000.0).round() as u64
}

fn base(kind: u32, agent: AgentId, window: u64, at_ms: f32) -> InputOp {
    InputOp {
        kind,
        agent,
        flags: 0,
        window,
        timestamp_ns: ns(at_ms),
        x: 0.0,
        y: 0.0,
        code: 0,
        reserved: 0,
        payload: [0; 24],
    }
}

impl<E: Extend<InputOp>> OpSink for WireSink<'_, E> {
    fn move_to(&mut self, x: f32, y: f32, at_ms: f32) {
        let mut op = base(op::MOVE, self.agent, self.window, at_ms);
        op.x = x;
        op.y = y;
        self.cursor = Point::new(x, y);
        self.out.extend([op]);
    }

    fn button(&mut self, button: Button, down: bool, at_ms: f32) {
        let kind = if down { op::BUTTON_DOWN } else { op::BUTTON_UP };
        let mut op = base(kind, self.agent, self.window, at_ms);
        op.code = u32::from(button.code());
        op.x = self.cursor.x;
        op.y = self.cursor.y;
        self.out.extend([op]);
    }

    fn scroll(&mut self, dx: f32, dy: f32, at_ms: f32) {
        let mut op = base(op::SCROLL, self.agent, self.window, at_ms);
        op.x = dx;
        op.y = dy;
        self.out.extend([op]);
    }

    fn key(&mut self, code: u16, down: bool, at_ms: f32) {
        let kind = if down { op::KEY_DOWN } else { op::KEY_UP };
        let mut op = base(kind, self.agent, self.window, at_ms);
        op.code = u32::from(code);
        self.out.extend([op]);
    }

    fn paste(&mut self, text: &str, at_ms: f32) {
        let mut rest = text;
        while !rest.is_empty() {
            let mut len = rest.len().min(24);
            while len > 0 && !rest.is_char_boundary(len) {
                len -= 1;
            }
            if len == 0 {
                break;
            }
            let mut op = base(op::TEXT, self.agent, self.window, at_ms);
            op.flags = FLAG_PASTE;
            op.reserved = len as u32;
            op.payload[..len].copy_from_slice(&rest.as_bytes()[..len]);
            self.out.extend([op]);
            rest = &rest[len..];
        }
        let barrier = base(op::BARRIER, self.agent, self.window, at_ms);
        self.out.extend([barrier]);
    }

    fn wait_for_change(&mut self, timeout_ms: u32, at_ms: f32) {
        let mut op = base(op::WAIT, self.agent, self.window, at_ms);
        op.code = timeout_ms;
        self.out.extend([op]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Mods;

    #[derive(Clone, Debug, PartialEq)]
    enum Event {
        Move(f32, f32, f32),
        Button(Button, bool, f32),
        Scroll(f32, f32, f32),
        Key(u16, bool, f32),
        Paste(String, f32),
        Wait(u32, f32),
    }

    #[derive(Default)]
    struct RecordingSink {
        events: Vec<Event>,
    }

    impl OpSink for RecordingSink {
        fn move_to(&mut self, x: f32, y: f32, at_ms: f32) {
            self.events.push(Event::Move(x, y, at_ms));
        }

        fn button(&mut self, button: Button, down: bool, at_ms: f32) {
            self.events.push(Event::Button(button, down, at_ms));
        }

        fn scroll(&mut self, dx: f32, dy: f32, at_ms: f32) {
            self.events.push(Event::Scroll(dx, dy, at_ms));
        }

        fn key(&mut self, code: u16, down: bool, at_ms: f32) {
            self.events.push(Event::Key(code, down, at_ms));
        }

        fn paste(&mut self, text: &str, at_ms: f32) {
            self.events.push(Event::Paste(text.to_owned(), at_ms));
        }

        fn wait_for_change(&mut self, timeout_ms: u32, at_ms: f32) {
            self.events.push(Event::Wait(timeout_ms, at_ms));
        }
    }

    #[test]
    fn builder_records_sequence() {
        let batch = Batch::new()
            .move_to(Point::new(1.0, 2.0), Preset::Fast)
            .click(Button::Left)
            .double(Button::Right)
            .drag(Point::new(3.0, 4.0), Point::new(5.0, 6.0), Preset::Fast)
            .scroll(0.0, -3.0)
            .key("ctrl+shift+t")
            .unwrap()
            .key_down("shift")
            .unwrap()
            .key_up("shift")
            .unwrap()
            .type_text("hi")
            .wait_for_change(250);
        assert_eq!(batch.ops().len(), 10);
        assert_eq!(
            batch.ops()[0],
            Op::Move {
                to: Point::new(1.0, 2.0),
                preset: Preset::Fast
            }
        );
        assert_eq!(batch.ops()[1], Op::Click(Button::Left));
        assert_eq!(batch.ops()[2], Op::Double(Button::Right));
        assert_eq!(
            batch.ops()[3],
            Op::Drag {
                from: Point::new(3.0, 4.0),
                to: Point::new(5.0, 6.0),
                preset: Preset::Fast
            }
        );
        assert_eq!(batch.ops()[4], Op::Scroll { dx: 0.0, dy: -3.0 });
        assert_eq!(
            batch.ops()[5],
            Op::Key(Chord::with_mods(20, Mods(Mods::CTRL | Mods::SHIFT)))
        );
        assert_eq!(batch.ops()[6], Op::KeyDown(42));
        assert_eq!(batch.ops()[7], Op::KeyUp(42));
        assert_eq!(batch.ops()[8], Op::Text("hi".to_owned()));
        assert_eq!(batch.ops()[9], Op::WaitForChange { timeout_ms: 250 });
    }

    #[test]
    fn builder_propagates_key_errors() {
        assert_eq!(Batch::new().key("ctrl+").unwrap_err(), KeyError::Empty);
        assert_eq!(
            Batch::new().key_down("nope").unwrap_err(),
            KeyError::UnknownKey("nope".to_owned())
        );
        assert_eq!(
            Batch::new().key("hyper+x").unwrap_err(),
            KeyError::NotModifier("hyper".to_owned())
        );
        assert_eq!(
            Batch::new().key_up("hyper").unwrap_err(),
            KeyError::UnknownKey("hyper".to_owned())
        );
    }

    #[test]
    fn emit_move_endpoints_clock_and_click() {
        let from = Point::new(10.0, 20.0);
        let to = Point::new(310.0, 220.0);
        let batch = Batch::new().move_to(to, Preset::Fast).click(Button::Left);
        let mut sink = RecordingSink::default();
        batch.emit(from, 24.0, 120.0, &mut sink);
        let moves: Vec<&Event> = sink
            .events
            .iter()
            .filter(|event| matches!(event, Event::Move(..)))
            .collect();
        assert!(moves.len() > 3);
        assert_eq!(*moves.first().unwrap(), &Event::Move(from.x, from.y, 0.0));
        let last = *moves.last().unwrap();
        let Event::Move(x, y, end_at) = last else {
            panic!("last move");
        };
        assert_eq!((*x, *y), (to.x, to.y));
        let mut previous = -1.0;
        for event in &moves {
            let Event::Move(_, _, at) = event else {
                panic!("move");
            };
            assert!(*at > previous);
            previous = *at;
        }
        let tail = &sink.events[sink.events.len() - 2..];
        assert!(tail[0].at() >= *end_at);
        assert_eq!(tail[0].button_state(), Some((Button::Left, true)));
        assert_eq!(tail[1].button_state(), Some((Button::Left, false)));
    }

    impl Event {
        fn at(&self) -> f32 {
            match self {
                Self::Move(_, _, at)
                | Self::Button(_, _, at)
                | Self::Scroll(_, _, at)
                | Self::Key(_, _, at)
                | Self::Paste(_, at)
                | Self::Wait(_, at) => *at,
            }
        }

        fn button_state(&self) -> Option<(Button, bool)> {
            match self {
                Self::Button(button, down, _) => Some((*button, *down)),
                _ => None,
            }
        }
    }

    #[test]
    fn emit_instant_is_single_move() {
        let target = Point::new(99.0, 88.0);
        let batch = Batch::new().move_to(target, Preset::Instant);
        let mut sink = RecordingSink::default();
        batch.emit(Point::new(1.0, 1.0), 24.0, 120.0, &mut sink);
        assert_eq!(sink.events, vec![Event::Move(99.0, 88.0, 0.0)]);
    }

    #[test]
    fn emit_double_is_four_button_events() {
        let batch = Batch::new().double(Button::Right);
        let mut sink = RecordingSink::default();
        batch.emit(Point::default(), 24.0, 120.0, &mut sink);
        assert_eq!(
            sink.events,
            vec![
                Event::Button(Button::Right, true, 0.0),
                Event::Button(Button::Right, false, 0.0),
                Event::Button(Button::Right, true, 0.0),
                Event::Button(Button::Right, false, 0.0),
            ]
        );
    }

    #[test]
    fn emit_drag_presses_moves_releases() {
        let from = Point::new(10.0, 10.0);
        let to = Point::new(110.0, 60.0);
        let batch = Batch::new().drag(from, to, Preset::Fast);
        let mut sink = RecordingSink::default();
        batch.emit(Point::new(500.0, 500.0), 24.0, 120.0, &mut sink);
        assert_eq!(sink.events.first().unwrap(), &Event::Move(10.0, 10.0, 0.0));
        assert_eq!(sink.events[1], Event::Button(Button::Left, true, 0.0));
        let release = sink.events.last().unwrap();
        assert_eq!(release.button_state(), Some((Button::Left, false)));
        let moves: Vec<&Event> = sink
            .events
            .iter()
            .filter(|event| matches!(event, Event::Move(..)))
            .collect();
        assert!(moves.len() > 3);
        let Event::Move(x, y, _) = moves.last().unwrap() else {
            panic!("last move");
        };
        assert_eq!((*x, *y), (to.x, to.y));
    }

    #[test]
    fn emit_key_chord_press_release_order() {
        let batch = Batch::new().key("ctrl+shift+t").unwrap();
        let mut sink = RecordingSink::default();
        batch.emit(Point::default(), 24.0, 120.0, &mut sink);
        let pressed: Vec<(u16, bool)> = sink
            .events
            .iter()
            .map(|event| match event {
                Event::Key(code, down, _) => (*code, *down),
                _ => panic!("key event"),
            })
            .collect();
        assert_eq!(
            pressed,
            vec![
                (29, true),
                (42, true),
                (20, true),
                (20, false),
                (42, false),
                (29, false),
            ]
        );
    }

    #[test]
    fn emit_held_keys() {
        let batch = Batch::new()
            .key_down("w")
            .unwrap()
            .key_up("w")
            .unwrap()
            .key_down("ctrl")
            .unwrap()
            .key_up("ctrl")
            .unwrap();
        let mut sink = RecordingSink::default();
        batch.emit(Point::default(), 24.0, 120.0, &mut sink);
        assert_eq!(
            sink.events,
            vec![
                Event::Key(17, true, 0.0),
                Event::Key(17, false, 0.0),
                Event::Key(29, true, 0.0),
                Event::Key(29, false, 0.0),
            ]
        );
    }

    #[test]
    fn emit_type_text_goes_through_compositor_text() {
        let batch = Batch::new().type_text("A!").type_text("caf\u{e9}");
        let mut sink = RecordingSink::default();
        batch.emit(Point::default(), 24.0, 120.0, &mut sink);
        assert_eq!(
            sink.events,
            vec![
                Event::Paste("A!".to_owned(), 0.0),
                Event::Paste("caf\u{e9}".to_owned(), 0.0),
            ]
        );
    }

    #[test]
    fn emit_scroll_and_wait() {
        let batch = Batch::new().scroll(1.5, -2.5).wait_for_change(500);
        let mut sink = RecordingSink::default();
        batch.emit(Point::default(), 24.0, 120.0, &mut sink);
        assert_eq!(
            sink.events,
            vec![Event::Scroll(1.5, -2.5, 0.0), Event::Wait(500, 0.0)]
        );
    }

    #[test]
    fn encode_instant_fields() {
        let batch = Batch::new()
            .move_to(Point::new(100.0, 50.0), Preset::Instant)
            .click(Button::Left);
        let mut ops = Vec::new();
        batch.encode_from(Point::new(5.0, 5.0), AgentId(7), 0xABCD, &mut ops);
        assert_eq!(ops.len(), 3);
        assert_eq!(ops[0].kind, op::MOVE);
        assert_eq!(ops[0].agent, AgentId(7));
        assert_eq!(ops[0].window, 0xABCD);
        assert_eq!((ops[0].x, ops[0].y), (100.0, 50.0));
        assert_eq!(ops[0].timestamp_ns, 0);
        assert_eq!(ops[1].kind, op::BUTTON_DOWN);
        assert_eq!(ops[1].code, u32::from(Button::Left.code()));
        assert_eq!((ops[1].x, ops[1].y), (100.0, 50.0));
        assert_eq!(ops[1].timestamp_ns, 0);
        assert_eq!(ops[2].kind, op::BUTTON_UP);
        assert_eq!(ops[2].code, u32::from(Button::Left.code()));
    }

    #[test]
    fn encode_motion_monotonic_and_clocked() {
        let target = Point::new(500.0, 300.0);
        let batch = Batch::new()
            .move_to(target, Preset::Balanced)
            .click(Button::Left);
        let mut ops = Vec::new();
        batch.encode_from(Point::new(100.0, 100.0), AgentId(1), 9, &mut ops);
        let moves: Vec<&InputOp> = ops.iter().filter(|op| op.kind == op::MOVE).collect();
        assert!(moves.len() > 10);
        assert_eq!(
            (moves.first().unwrap().x, moves.first().unwrap().y),
            (100.0, 100.0)
        );
        assert_eq!(moves.first().unwrap().timestamp_ns, 0);
        let last = moves.last().unwrap();
        assert_eq!((last.x, last.y), (target.x, target.y));
        for pair in moves.windows(2) {
            assert!(pair[1].timestamp_ns > pair[0].timestamp_ns);
            assert!(pair[1].x >= pair[0].x);
            assert!(pair[1].y >= pair[0].y);
        }
        let down = ops
            .iter()
            .rev()
            .find(|op| op.kind == op::BUTTON_DOWN)
            .unwrap();
        assert!(down.timestamp_ns >= last.timestamp_ns);
    }

    #[test]
    fn encode_key_and_ascii_text() {
        let batch = Batch::new().key("ctrl+c").unwrap().type_text("Ab");
        let mut ops = Vec::new();
        batch.encode(AgentId(2), 4, &mut ops);
        let codes: Vec<(u32, u32)> = ops.iter().map(|op| (op.kind, op.code)).collect();
        assert_eq!(
            codes,
            vec![
                (op::KEY_DOWN, 29),
                (op::KEY_DOWN, 46),
                (op::KEY_UP, 46),
                (op::KEY_UP, 29),
                (op::TEXT, 0),
                (op::BARRIER, 0),
            ]
        );
        assert_eq!(ops[4].reserved, 2);
        assert_eq!(&ops[4].payload[..2], b"Ab");
    }

    #[test]
    fn encode_paste_small_text() {
        let batch = Batch::new().type_text("\u{e9}");
        let mut ops = Vec::new();
        batch.encode(AgentId(1), 1, &mut ops);
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].kind, op::TEXT);
        assert_eq!(ops[0].flags, FLAG_PASTE);
        assert_eq!(ops[0].reserved, 2);
        assert_eq!(&ops[0].payload[..2], &[0xC3, 0xA9]);
        assert_eq!(ops[1].kind, op::BARRIER);
    }

    #[test]
    fn encode_paste_long_text_chunks() {
        let text = "\u{e9}".repeat(30);
        let batch = Batch::new().type_text(&text);
        let mut ops = Vec::new();
        batch.encode(AgentId(1), 1, &mut ops);
        let chunks: Vec<&InputOp> = ops.iter().filter(|op| op.kind == op::TEXT).collect();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].reserved, 24);
        assert_eq!(chunks[1].reserved, 24);
        assert_eq!(chunks[2].reserved, 12);
        let mut bytes = Vec::new();
        for chunk in &chunks {
            bytes.extend_from_slice(&chunk.payload[..chunk.reserved as usize]);
            assert_eq!(chunk.flags, FLAG_PASTE);
        }
        assert_eq!(bytes, text.as_bytes());
        assert_eq!(ops.last().unwrap().kind, op::BARRIER);
    }

    #[test]
    fn encode_scroll_and_wait() {
        let batch = Batch::new().scroll(2.0, -3.0).wait_for_change(750);
        let mut ops = Vec::new();
        batch.encode(AgentId(3), 5, &mut ops);
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].kind, op::SCROLL);
        assert_eq!((ops[0].x, ops[0].y), (2.0, -3.0));
        assert_eq!(ops[1].kind, op::WAIT);
        assert_eq!(ops[1].code, 750);
        assert_eq!(ops[1].agent, AgentId(3));
        assert_eq!(ops[1].window, 5);
    }

    #[test]
    fn encode_drag_emits_press_and_release() {
        let batch = Batch::new().drag(Point::new(0.0, 0.0), Point::new(50.0, 0.0), Preset::Balanced);
        let mut ops = Vec::new();
        batch.encode(AgentId(1), 1, &mut ops);
        let down = ops
            .iter()
            .position(|op| op.kind == op::BUTTON_DOWN)
            .unwrap();
        let up = ops.iter().position(|op| op.kind == op::BUTTON_UP).unwrap();
        assert!(down < up);
        assert_eq!(ops[down].code, u32::from(Button::Left.code()));
        assert!(ops[down].timestamp_ns == 0);
        assert!(ops[up].timestamp_ns > 0);
        assert_eq!(ops[up].x, 50.0);
        assert_eq!(ops[up].y, 0.0);
    }

    #[test]
    fn drag_preset_controls_motion_duration() {
        let from = Point::new(0.0, 0.0);
        let to = Point::new(50.0, 0.0);
        let emit = |preset| {
            let batch = Batch::new().drag(from, to, preset);
            let mut sink = RecordingSink::default();
            batch.emit(from, 24.0, 120.0, &mut sink);
            sink.events
        };
        let instant = emit(Preset::Instant);
        let fast = emit(Preset::Fast);
        let balanced = emit(Preset::Balanced);
        let instant_moves: Vec<&Event> = instant
            .iter()
            .filter(|event| matches!(event, Event::Move(..)))
            .collect();
        assert_eq!(instant_moves.len(), 2);
        assert_eq!(*instant_moves[0], Event::Move(from.x, from.y, 0.0));
        assert_eq!(*instant_moves[1], Event::Move(to.x, to.y, 0.0));
        assert!(instant.iter().all(|event| event.at() == 0.0));
        let duration = |events: &[Event]| match events.last().unwrap() {
            Event::Button(Button::Left, false, at) => *at,
            other => panic!("unexpected last event: {other:?}"),
        };
        assert!(duration(&fast) > 0.0);
        assert!(duration(&balanced) > duration(&fast));
    }
}
