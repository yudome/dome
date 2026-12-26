use crate::{Act, Box, Color, Key, Node, Part, Place, Radius, Stroke, Style, color, line, act::{Held, first, swapped}, part::{Slot, part}, radius, size, space, text, words::seat};
use rune::{Align, CaretStyle, SelectionStyle, Tx, edit::{SecretInput, TextEdit}};
use std::sync::atomic::{AtomicU64, Ordering};

fn fresh() -> u64 { static NEXT: AtomicU64 = AtomicU64::new(0); NEXT.fetch_add(1, Ordering::Relaxed) }

pub struct Field(TextEdit, u64);

impl Default for Field { fn default() -> Self { Self::new("") } }

impl Field {
    pub fn new(text: &str) -> Self { Self(TextEdit::new(text), fresh()) }
    pub fn text(&self) -> &str { &self.0.text }
    pub fn set(&mut self, text: &str) { self.0.replace_text(text) }
    pub fn clear(&mut self) { self.set("") }
    pub fn select_all(&mut self) { let end = self.0.text.len(); self.0.set_selection(0, end) }
    pub fn at_end(&self) -> bool { self.0.focused && self.0.range() == (self.0.text.len(), self.0.text.len()) }
    fn edit<S: 'static>(&self, get: impl for<'a> Fn(&'a mut S) -> &'a mut Field + 'static) -> rune::El {
        rune::text_input(&self.0, text::BODY.font()).single_line().on_edit(move |s: &mut Held<S>| &mut get(s.state.get_mut()).0)
    }
}

pub struct Secret(SecretInput, u64);

impl Default for Secret { fn default() -> Self { Self(SecretInput::default(), fresh()) } }

impl Secret {
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn count(&self) -> usize { self.0.char_count() }
    pub fn clear(&mut self) { self.0.clear() }
    pub fn read<R>(&self, f: impl FnOnce(&str) -> R) -> R { self.0.expose_secret(f) }
    fn edit<S: 'static>(&self, get: impl for<'a> Fn(&'a mut S) -> &'a mut Secret + 'static) -> rune::El {
        rune::secret_input(&self.0, text::BODY.font()).on_secret_edit(move |s: &mut Held<S>| &mut get(s.state.get_mut()).0)
    }
}

type Handler<S> = std::boxed::Box<dyn Fn(&mut S, &mut Act)>;
type Steer<S> = std::boxed::Box<dyn Fn(&mut Held<S>, &Key, &mut Tx) -> bool>;
type Keys<S> = std::boxed::Box<dyn Fn(&mut S, &Stroke, &mut Act) -> bool>;

pub struct Input<S: 'static> { slot: Slot, name: String, model: u64, held: bool, edit: rune::El, hint: String, style: Style, color: Color, bare: bool, corner: Radius, start: Option<Node<S>>, end: Option<Node<S>>, change: Option<Handler<S>>, submit: Option<Handler<S>>, leave: Option<Handler<S>>, keys: Option<Keys<S>>, steer: Option<Steer<S>>, typed: String, ghost: String, inks: [Color; 4], focus: bool, id: Option<String>, across: Place }
part!(Input<S>);

impl<S: 'static> Input<S> {
    #[track_caller]
    fn with(name: String, model: u64, held: bool, edit: rune::El) -> Self {
        Self { slot: Slot::new("Input").least(size::CONTROL.times(3)), name, model, held, edit, hint: String::new(), style: text::BODY, color: color::TEXT, bare: false, corner: radius::MEDIUM, start: None, end: None, change: None, submit: None, leave: None, keys: None, steer: None, typed: String::new(), ghost: String::new(), inks: [color::MUTED, color::CARET, color::SELECTION, color::SELECTED], focus: false, id: None, across: Place::Start }
    }
    #[track_caller]
    pub fn new(name: impl Into<String>, field: &Field, get: impl for<'a> Fn(&'a mut S) -> &'a mut Field + 'static) -> Self {
        Self { typed: field.0.text.clone(), ..Self::with(name.into(), field.1, field.0.focused, field.edit(get)) }
    }
    #[track_caller]
    pub fn secret(name: impl Into<String>, field: &Secret, get: impl for<'a> Fn(&'a mut S) -> &'a mut Secret + 'static) -> Self {
        Self::with(name.into(), field.1, field.0.is_focused(), field.edit(get))
    }
    pub fn field_key(mut self, key: impl Into<String>) -> Self { self.id = Some(key.into()); self }
    pub fn hint(mut self, hint: impl Into<String>) -> Self { self.hint = hint.into(); self }
    pub fn style(mut self, s: Style) -> Self { self.style = s; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn inked(mut self, ink: Color, back: Color) -> Self { self.color = ink; self.inks = [ink, ink, ink, back]; self }
    pub fn bare(mut self) -> Self { self.bare = true; self }
    pub fn radius(mut self, r: Radius) -> Self { self.corner = r; self }
    pub fn start(mut self, n: impl Into<Node<S>>) -> Self { self.start = Some(n.into()); self }
    pub fn end(mut self, n: impl Into<Node<S>>) -> Self { self.end = Some(n.into()); self }
    pub(crate) fn steer(mut self, f: impl Fn(&mut Held<S>, &Key, &mut Tx) -> bool + 'static) -> Self { self.steer = Some(std::boxed::Box::new(f)); self }
    pub fn across(mut self, p: Place) -> Self { self.across = p; self }
    pub fn focused(mut self) -> Self { self.focus = true; self }
    pub fn on_change(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.change = Some(std::boxed::Box::new(f)); self }
    pub fn on_submit(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.submit = Some(std::boxed::Box::new(f)); self }
    pub fn on_leave(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.leave = Some(std::boxed::Box::new(f)); self }
    pub fn on_key(self, f: impl Fn(&mut S, &Key, &mut Act) -> bool + 'static) -> Self { self.on_stroke(move |s, k, act| f(s, &k.key, act)) }
    pub fn on_stroke(mut self, f: impl Fn(&mut S, &Stroke, &mut Act) -> bool + 'static) -> Self { self.keys = Some(std::boxed::Box::new(f)); self }
    pub fn ghost(mut self, rest: impl Into<String>) -> Self { self.ghost = rest.into(); self }
}

impl<S: 'static> From<Input<S>> for Node<S> {
    fn from(i: Input<S>) -> Self {
        let (font, up) = seat("H", i.style.font(), true);
        let asks = swapped(&i.name, i.model, i.held, i.focus);
        let key = i.id.unwrap_or_else(|| if i.focus { "first-focus".into() } else { format!("input-{}", i.name) });
        if i.focus { first(&key) }
        let mut e = i.edit.label(i.name).font(font).color(i.color.paint()).caret_color(i.inks[1].paint()).caret_style(CaretStyle::new().width(line::CARET.px())).selection_style(SelectionStyle::new(i.inks[2].paint()).ink(i.inks[3].paint())).placeholder(i.hint, i.inks[0].paint()).grow(1.0).shrink().offset(0.0, up[1]);
        e = e.key(key.clone());
        e = match i.across { Place::End => e.align(Align::End), Place::Middle => e.align(Align::Center), _ => e };
        if i.bare { e = e.cursor(rune::Cursor::Default) }
        if asks { e = e.on_mount_any(move |tx| tx.focus_when_shown(key.as_str(), false)) }
        let ghost = (!i.ghost.is_empty()).then(|| {
            let after = rune::text::measure(&i.typed, &[], font, None).0;
            crate::part::row().items_center().clip_corners([0.0; 4]).pin(Some(after), Some(0.0), Some(0.0), Some(0.0)).child(rune::text(i.ghost).font(font).nowrap().color(color::DIM.paint()).offset(0.0, up[1]))
        });
        let change = i.change;
        e = e.on_input_change(move |s: &mut Held<S>, tx: &mut Tx| s.run(tx, |s, act| if let Some(f) = &change { f(s, act) }));
        if let Some(f) = i.submit { e = e.on_submit(move |s: &mut Held<S>, tx: &mut Tx| s.run(tx, |s, act| f(s, act))) }
        if let Some(f) = i.leave { e = e.on_focus_change(move |s: &mut Held<S>, on, tx: &mut Tx| if !on { s.run(tx, |s, act| f(s, act)) }) }
        let (keys, steer, keeps) = (i.keys, i.steer, i.focus);
        e = e.on_input_key(move |s: &mut Held<S>, k, tx| steer.as_ref().is_some_and(|f| f(s, &k.key, tx)) || keys.as_ref().is_some_and(|f| s.run(tx, |s, act| f(s, &Stroke::of(k), act))) || k.key == Key::Escape && (s.shut(tx) || keeps));
        let mut b = Box::row().gap(space::SMALL);
        if let Some(n) = i.start { b = b.child(n) }
        b = b.child(Node::new(crate::part::row().key(format!("model-{}", i.model)).items_center().grow(1.0).shrink().child(e).children(ghost)));
        if let Some(n) = i.end { b = b.child(n) }
        if !i.bare { b = b.height(size::CONTROL).pad_x(space::MEDIUM).color(color::RAISED).border(line::HAIR, color::RULE).radius(i.corner) }
        let (inner, frame) = b.split();
        let frame = inner.put(frame);
        Node::new(i.slot.put(if i.bare { frame } else { frame.focus_within_ring(line::THICK.px(), 0.0, color::FOCUS.paint()) }))
    }
}
