use crate::{Box, Choice, Node, Part, Press, Size, Space, act::Held, blame, color, line, part::{Slot, part}, radius, size, space, theme, tip};
use rune::{El, GrowthSpec, ScrollSpec, Tx};
use crate::part::col;

type Row<S> = std::boxed::Box<dyn Fn(&S, usize) -> Node<S>>;

pub struct List<S> { slot: Slot, choice: Choice<S>, row: Row<S>, tall: Size, gap: Space }
part!(List<S>);

pub struct Grid<S> { slot: Slot, choice: Choice<S>, row: Row<S>, cell: (Size, Size), gap: Space }
part!(Grid<S>);

impl<S: 'static> List<S> {
    #[track_caller]
    pub fn new(choice: Choice<S>, row: impl Fn(&S, usize) -> Node<S> + 'static) -> Self {
        Self { slot: Slot::new("List"), choice, row: std::boxed::Box::new(row), tall: size::ROW, gap: space::NONE }
    }
    pub fn row_height(mut self, s: Size) -> Self { self.tall = s; self }
    pub fn gap(mut self, s: Space) -> Self { self.gap = s; self }
}

impl<S: 'static> Grid<S> {
    #[track_caller]
    pub fn new(choice: Choice<S>, cell: impl Fn(&S, usize) -> Node<S> + 'static) -> Self {
        Self { slot: Slot::new("Grid"), choice, row: std::boxed::Box::new(cell), cell: (size::TILE, size::TILE), gap: space::SMALL }
    }
    pub fn cell(mut self, width: Size, height: Size) -> Self { self.cell = (width, height); self }
    pub fn gap(mut self, s: Space) -> Self { self.gap = s; self }
}

fn build<S: 'static>(choice: Choice<S>, row: Row<S>, dress: impl Fn(Box<S>) -> Box<S> + 'static) -> impl Fn(&Held<S>, usize) -> El + 'static {
    let (scale, owner) = (theme::scale(), tip::owner());
    move |held, i| {
        theme::set_scale(scale);
        tip::own(owner.clone());
        blame::later(|| {
            let on = choice.chosen == Some(i);
            let inside = dress(Box::row().radius(radius::MEDIUM).color(if on { color::RAISED } else { color::CLEAR }).child(row(held.state.get(), i)));
            let choice = choice.clone();
            Node::from(Press::item("option", inside).selected(on).on_press(move |s, act| choice.press(s, i, act))).0
        })
    }
}

fn frame<S: 'static>(slot: Slot, choice: Choice<S>, rows: El) -> Node<S> {
    let e = col().items_stretch().scroll(ScrollSpec { stick_bottom: false }).shrink().role("listbox").label(choice.name.clone()).focusable(true).focus_ring(line::THICK.px(), -line::THICK.px(), color::FOCUS.paint()).radius(radius::MEDIUM.px());
    let e = e.on_key(move |h: &mut Held<S>, k, tx: &mut Tx| choice.steer(h, &k.key, false, tx));
    Node::new(slot.put(e.child(rows)))
}

impl<S: 'static> From<List<S>> for Node<S> {
    fn from(l: List<S>) -> Self {
        let (tall, keys) = (l.tall, l.choice.clone());
        let rows = build(l.choice.clone(), l.row, move |b| b.fill_width().height(tall).pad_x(space::SMALL));
        let e = col().key("rows").items_stretch().growth(GrowthSpec::default()).gap(l.gap.px()).virtual_rows(l.choice.count, tall.px(), move |h: &Held<S>, i| keys.key_of(h.state.get(), i), rows);
        let slot = l.slot.keyed(l.choice.scope());
        frame(slot, l.choice, e)
    }
}

impl<S: 'static> From<Grid<S>> for Node<S> {
    fn from(g: Grid<S>) -> Self {
        let ((w, h), keys) = (g.cell, g.choice.clone());
        let rows = build(g.choice.clone(), g.row, move |b| b.width(w).height(h).center());
        let e = col().key("rows").gap(g.gap.px()).virtual_grid(g.choice.count, (w.px(), h.px()), move |s: &Held<S>, i| keys.key_of(s.state.get(), i), rows).virtual_grid_cols(g.choice.columns);
        let slot = g.slot.keyed(g.choice.scope());
        frame(slot, g.choice, e)
    }
}
