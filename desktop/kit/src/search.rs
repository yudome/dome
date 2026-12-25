use crate::{Act, Box, Choice, Field, Icon, Input, Key, Node, Part, Press, act::Held, color, icon, part::{Slot, part}, radius, size};
use std::rc::Rc;

type Handler<S> = Rc<dyn Fn(&mut S, &mut Act)>;

pub struct Search<S: 'static> { slot: Slot, input: Input<S>, filled: bool, clear: Rc<dyn Fn(&mut S)>, change: Option<Handler<S>>, choice: Option<Choice<S>> }
part!(Search<S>);

impl<S: 'static> Search<S> {
    #[track_caller]
    pub fn new(name: impl Into<String>, field: &Field, get: impl for<'a> Fn(&'a mut S) -> &'a mut Field + Clone + 'static) -> Self {
        let own = get.clone();
        Self { slot: Slot::new("Search"), input: Input::new(name, field, get), filled: !field.text().is_empty(), clear: Rc::new(move |s| own(s).clear()), change: None, choice: None }
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self { self.input = self.input.hint(hint); self }
    pub fn focused(mut self) -> Self { self.input = self.input.focused(); self }
    pub fn on_change(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.change = Some(Rc::new(f)); self }
    pub fn steers(mut self, c: &Choice<S>) -> Self { self.choice = Some(c.clone()); self }
}

impl<S: 'static> From<Search<S>> for Node<S> {
    fn from(s: Search<S>) -> Self {
        let (clear, change, filled) = (s.clear, s.change.clone(), s.filled);
        let empty: Handler<S> = Rc::new(move |st, act| { clear(st); if let Some(f) = &change { f(st, act) } });
        let by_key = empty.clone();
        let mut input = s.input.start(Icon::new(icon::SEARCH).color(color::MUTED)).on_key(move |st, k, act| { let mine = filled && *k == Key::Escape; if mine { by_key(st, act) } mine });
        if let Some(f) = s.change { input = input.on_change(move |st, act| f(st, act)) }
        if let Some(c) = s.choice { input = input.steer(move |h: &mut Held<S>, k, tx| c.steer(h, k, true, tx)) }
        if filled { input = input.end(Press::new("Clear", Box::row().center().square(size::ICON_LARGE).radius(radius::SMALL).child(Icon::new(icon::CLOSE).color(color::MUTED))).on_press(move |st, act| empty(st, act))) }
        let n: Node<S> = input.into();
        Node::new(s.slot.put(n.0))
    }
}
