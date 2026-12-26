use crate::{Box, Color, Line, Node, Radius, Shadow, Space, color, line, part::{Slot, part}, radius, shadow, space};

pub struct Frame<S> { slot: Slot, inside: Box<S>, color: Color, line: Option<(Line, Color, Color)>, radius: Radius, shadow: Option<Shadow> }
part!(Frame<S>);

impl<S> Frame<S> {
    #[track_caller]
    pub fn new(inside: impl Into<Node<S>>) -> Self {
        Self { slot: Slot::new("Frame"), inside: Box::column().child(inside).pad(space::PANEL), color: color::SURFACE, line: Some((line::FRAME, color::FRAME_TOP, color::FRAME_BOTTOM)), radius: radius::FRAME, shadow: Some(shadow::POPUP) }
    }
    pub fn pad(mut self, s: Space) -> Self { self.inside = self.inside.pad(s); self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn border(mut self, width: Line, top: Color, bottom: Color) -> Self { self.line = Some((width, top, bottom)); self }
    pub fn line(mut self, width: Line) -> Self { if let Some(l) = &mut self.line { l.0 = width } self }
    pub fn no_border(mut self) -> Self { self.line = None; self }
    pub fn radius(mut self, r: Radius) -> Self { self.radius = r; self }
    pub fn shadow(mut self, s: Shadow) -> Self { self.shadow = Some(s); self }
    pub fn no_shadow(mut self) -> Self { self.shadow = None; self }
}

impl<S> From<Frame<S>> for Node<S> {
    fn from(f: Frame<S>) -> Self {
        let thinner = f.line.map_or(0.0, |l| line::FRAME.px() - l.0.px());
        let mut b = f.inside.less(thinner).color(f.color).radius(f.radius).clip();
        if let Some((w, top, bottom)) = f.line { b = b.border_down(w, top, bottom) }
        let edge = line::FRAME_EDGE.px();
        if let Some(s) = f.shadow && edge <= 0.0 { b = b.shadow(s) }
        let (inner, e) = b.split();
        let e = inner.put(e);
        if edge <= 0.0 { return Node::new(f.slot.put(e)) }
        let mut outer = Box::<S>::column().color(color::FRAME_EDGE).radius(f.radius);
        if let Some(s) = f.shadow { outer = outer.shadow(s) }
        let (slot, outer) = outer.split();
        Node::new(f.slot.put(slot.put(outer.padding(edge).child(e))))
    }
}
