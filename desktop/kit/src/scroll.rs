use crate::{Node, Space, part::{Slot, part}};
use rune::{ScrollSpec, col, row};

pub struct Scroll<S> { slot: Slot, inside: Node<S>, across: bool, to_end: bool, fade: Option<Space> }
part!(Scroll<S>);

impl<S> Scroll<S> {
    #[track_caller]
    pub fn down(inside: impl Into<Node<S>>) -> Self { Self { slot: Slot::new("Scroll"), inside: inside.into(), across: false, to_end: false, fade: None } }
    #[track_caller]
    pub fn across(inside: impl Into<Node<S>>) -> Self { Self { across: true, ..Self::down(inside) } }
    pub fn stay_at_end(mut self) -> Self { self.to_end = true; self }
    pub fn fade(mut self, width: Space) -> Self { self.fade = Some(width); self }
}

impl<S> From<Scroll<S>> for Node<S> {
    fn from(s: Scroll<S>) -> Self {
        let mut e = if s.across { row().items_stretch().scroll_x().scroll_x_wheel(true) } else { col().items_stretch().scroll(ScrollSpec { stick_bottom: s.to_end }) };
        if let Some(f) = s.fade { e = e.scroll_edge_fade(f.px()) }
        Node::new(s.slot.put(e.shrink()).child(s.inside.0))
    }
}
