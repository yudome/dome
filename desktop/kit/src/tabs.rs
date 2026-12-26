use crate::{Act, Box, Glyph, Icon, Node, Part, Press, Text, act::{Held, first}, color, line, part::{Slot, part}, radius, size, space, text};
use rune::{FocusGroupAxis, FocusGroupMove, Tx};
use crate::part::{col, el, row};
use std::rc::Rc;

type Pick<S> = Rc<dyn Fn(&mut S, usize, &mut Act)>;
type Run<S> = std::boxed::Box<dyn Fn(&mut S, &mut Act)>;

pub struct Tabs<S> { slot: Slot, name: String, chosen: usize, tabs: Vec<(Option<Glyph>, String)>, choose: Option<Pick<S>> }
part!(Tabs<S>);

impl<S: 'static> Tabs<S> {
    #[track_caller]
    pub fn new(name: impl Into<String>, chosen: usize) -> Self { Self { slot: Slot::new("Tabs"), name: name.into(), chosen, tabs: vec![], choose: None } }
    pub fn tab(mut self, name: impl Into<String>) -> Self { self.tabs.push((None, name.into())); self }
    pub fn icon_tab(mut self, icon: Glyph, name: impl Into<String>) -> Self { self.tabs.push((Some(icon), name.into())); self }
    pub fn on_choose(mut self, f: impl Fn(&mut S, usize, &mut Act) + 'static) -> Self { self.choose = Some(Rc::new(f)); self }
}

impl<S: 'static> From<Tabs<S>> for Node<S> {
    fn from(t: Tabs<S>) -> Self {
        let key = |i: usize| format!("tab-{}-{i}", t.name);
        let mut e = row().gap(space::TINY.px()).role("tablist").label(t.name.clone()).focus_group().focus_group_axis(FocusGroupAxis::Horizontal).focus_group_active(key(t.chosen));
        for (i, (icon, name)) in t.tabs.into_iter().enumerate() {
            let on = i == t.chosen;
            let mut inside = Box::row().height(size::CONTROL).pad_x(space::MEDIUM).gap(space::SMALL).center().radius(radius::MEDIUM).color(if on { color::RAISED } else { color::CLEAR });
            let ink = if on { color::TEXT } else { color::MUTED };
            if let Some(g) = icon { inside = inside.child(Icon::new(g).color(ink)) }
            let mut p = Press::item("tab", inside.child(Text::new(name).color(ink))).key(key(i)).stop().selected(on);
            if let Some(f) = t.choose.clone() { p = p.on_press(move |s, act| f(s, i, act)) }
            e = e.child(Node::from(p).0);
        }
        if let Some(f) = t.choose { e = e.on_focus_group_move(move |h: &mut Held<S>, to: FocusGroupMove, tx: &mut Tx| h.run(tx, |s, act| f(s, to.index, act))) }
        Node::new(t.slot.put(e))
    }
}

pub struct Item<S> { name: String, icon: Option<Glyph>, keys: String, off: bool, danger: bool, pick: Option<Run<S>> }

impl<S: 'static> Item<S> {
    pub fn new(name: impl Into<String>) -> Self { Self { name: name.into(), icon: None, keys: String::new(), off: false, danger: false, pick: None } }
    pub fn icon(mut self, g: Glyph) -> Self { self.icon = Some(g); self }
    pub fn keys(mut self, keys: impl Into<String>) -> Self { self.keys = keys.into(); self }
    pub fn off(mut self, off: bool) -> Self { self.off = off; self }
    pub fn danger(mut self) -> Self { self.danger = true; self }
    pub fn on_pick(mut self, f: impl Fn(&mut S, &mut Act) + 'static) -> Self { self.pick = Some(std::boxed::Box::new(f)); self }
}

pub struct Menu<S> { slot: Slot, name: String, items: Vec<Option<Item<S>>>, focus: bool }
part!(Menu<S>);

impl<S: 'static> Menu<S> {
    #[track_caller]
    pub fn new(name: impl Into<String>) -> Self { Self { slot: Slot::new("Menu"), name: name.into(), items: vec![], focus: false } }
    pub fn item(mut self, i: Item<S>) -> Self { self.items.push(Some(i)); self }
    pub fn line(mut self) -> Self { self.items.push(None); self }
    pub fn focused(mut self) -> Self { self.focus = true; self }
}

impl<S: 'static> From<Menu<S>> for Node<S> {
    fn from(m: Menu<S>) -> Self {
        let key = |i: usize| format!("menu-{}-{i}", m.name);
        if m.focus && let Some(i) = m.items.iter().position(|i| i.as_ref().is_some_and(|i| !i.off)) { first(&key(i)) }
        let mut e = col().items_stretch().role("menu").label(m.name.clone()).focus_group().focus_group_wrap(true);
        for (n, item) in m.items.into_iter().enumerate() {
            let Some(i) = item else { e = e.child(el().py(space::TINY.px()).child(el().h(line::HAIR.px()).w_full().fill(color::RULE.paint()))); continue };
            let ink = if i.danger { color::DANGER } else { color::TEXT };
            let mut inside = Box::row().fill_width().height(size::CONTROL).pad_x(space::SMALL).gap(space::SMALL).radius(radius::MEDIUM);
            if let Some(g) = i.icon { inside = inside.child(Icon::new(g).color(ink)) }
            inside = inside.child(Text::new(i.name).color(ink).grow());
            if !i.keys.is_empty() { inside = inside.child(Text::new(i.keys).style(text::CAPTION).color(color::MUTED)) }
            let mut p = Press::item("menuitem", inside).key(key(n)).stop().off(i.off);
            if let Some(f) = i.pick { p = p.on_press(f) }
            e = e.child(Node::from(p).0);
        }
        Node::new(m.slot.put(e))
    }
}
