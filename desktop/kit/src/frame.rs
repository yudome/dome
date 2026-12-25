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
    pub fn no_border(mut self) -> Self { self.line = None; self }
    pub fn radius(mut self, r: Radius) -> Self { self.radius = r; self }
    pub fn shadow(mut self, s: Shadow) -> Self { self.shadow = Some(s); self }
    pub fn no_shadow(mut self) -> Self { self.shadow = None; self }
}

impl<S> From<Frame<S>> for Node<S> {
    fn from(f: Frame<S>) -> Self {
        let mut b = f.inside.color(f.color).radius(f.radius).clip();
        if let Some((w, top, bottom)) = f.line { b = b.border_down(w, top, bottom) }
        if let Some(s) = f.shadow { b = b.shadow(s) }
        let (inner, e) = b.split();
        Node::new(f.slot.put(inner.put(e)))
    }
}
