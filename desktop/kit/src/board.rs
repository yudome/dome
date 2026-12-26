use crate::{Motion, Node, part::{Slot, el, part}, theme::{scale, whole}};

pub struct Board<S> { slot: Slot, kids: Vec<Node<S>> }
part!(Board<S>);

impl<S> Default for Board<S> { #[track_caller] fn default() -> Self { Self::new() } }

impl<S> Board<S> {
    #[track_caller]
    pub fn new() -> Self { Self { slot: Slot::new("Board"), kids: vec![] } }
    pub fn at(mut self, x: f32, y: f32, child: impl Into<Node<S>>) -> Self { self.kids.push(Node::new(el().absolute(near(x), near(y)).child(child.into().0))); self }
    pub fn over(mut self, room: [f32; 4], child: impl Into<Node<S>>) -> Self { self.kids.push(Node::new(seat(room).child(child.into().0))); self }
    pub fn glides(mut self, key: impl Into<String>, room: [f32; 4], m: Motion, child: impl Into<Node<S>>) -> Self { self.kids.push(Node::new(m.moves_alone(seat(room).key(key.into())).child(child.into().0))); self }
}

fn near(v: f32) -> f32 { (v * scale() + 0.5).floor() / scale() }

fn seat([x, y, w, h]: [f32; 4]) -> rune::El { el().items_stretch().absolute(near(x), near(y)).w(whole(w)).h(whole(h)) }

impl<S> From<Board<S>> for Node<S> { fn from(b: Board<S>) -> Self { Node::new(b.slot.put(el()).children(b.kids.into_iter().map(|k| k.0))) } }
