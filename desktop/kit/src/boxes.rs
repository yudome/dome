use crate::{level::Frame, Color, Line, Motion, Node, glide, Radius, Shadow, Space, part::{Slot, part}};
use rune::El;
use crate::part::{col, el, row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place { Start, Middle, End, Stretch, Apart }

#[derive(Clone, Copy, PartialEq)]
enum Flow { Row, Column, Layers }

pub struct Box<S> {
    slot: Slot,
    flow: Flow,
    kids: Vec<Node<S>>,
    gap: Option<Space>,
    pad: [Option<Space>; 4],
    along: Place,
    across: Place,
    fill: Option<Color>,
    fade_to: Option<Color>,
    line: Option<(Line, Color, Color)>,
    radius: [Option<Radius>; 4],
    shadow: Option<Shadow>,
    clip: bool,
    less: f32,
    motion: Option<Motion>,
    shake: Option<(u64, Space, Motion)>,
}
part!(Box<S>);

impl<S> Box<S> {
    #[track_caller]
    fn new(flow: Flow, across: Place) -> Self {
        Self { slot: Slot::new("Box"), flow, kids: vec![], gap: None, pad: [None; 4], along: Place::Start, across, fill: None, fade_to: None, line: None, radius: [None; 4], shadow: None, clip: false, less: 0.0, motion: None, shake: None }
    }
    #[track_caller]
    pub fn row() -> Self { Self::new(Flow::Row, Place::Middle) }
    #[track_caller]
    pub fn column() -> Self { Self::new(Flow::Column, Place::Stretch) }
    #[track_caller]
    pub fn layers() -> Self { Self { along: Place::Middle, ..Self::new(Flow::Layers, Place::Middle) } }

    #[track_caller]
    pub fn around(before: impl Into<Node<S>>, middle: impl Into<Node<S>>, after: impl Into<Node<S>>) -> Self {
        let half = |along, inside: Node<S>| Node::new(place(row().grow(1.0).flex_basis(0.0), along, Place::Stretch).child(inside.0));
        Self::row().child(half(Place::End, before.into())).child(middle).child(Node::new(half(Place::Start, after.into()).0.pr(0.5 / crate::theme::scale())))
    }

    pub fn child(mut self, c: impl Into<Node<S>>) -> Self { self.kids.push(c.into()); self }
    pub fn children<C: Into<Node<S>>>(mut self, all: impl IntoIterator<Item = C>) -> Self { self.kids.extend(all.into_iter().map(Into::into)); self }
    pub fn gap(mut self, s: Space) -> Self { self.gap = Some(s); self }
    pub fn pad(mut self, s: Space) -> Self { self.pad = [Some(s); 4]; self }
    pub fn pad_x(mut self, s: Space) -> Self { self.pad[1] = Some(s); self.pad[3] = Some(s); self }
    pub fn pad_y(mut self, s: Space) -> Self { self.pad[0] = Some(s); self.pad[2] = Some(s); self }
    pub fn pad_top(mut self, s: Space) -> Self { self.pad[0] = Some(s); self }
    pub fn pad_right(mut self, s: Space) -> Self { self.pad[1] = Some(s); self }
    pub fn pad_bottom(mut self, s: Space) -> Self { self.pad[2] = Some(s); self }
    pub fn pad_left(mut self, s: Space) -> Self { self.pad[3] = Some(s); self }
    pub fn along(mut self, p: Place) -> Self { self.along = p; self }
    pub fn across(mut self, p: Place) -> Self { self.across = p; self }
    pub fn center(self) -> Self { self.along(Place::Middle).across(Place::Middle) }
    pub fn color(mut self, c: Color) -> Self { self.fill = Some(c); self }
    pub fn color_down(mut self, top: Color, bottom: Color) -> Self { self.fill = Some(top); self.fade_to = Some(bottom); self }
    pub fn border(mut self, width: Line, c: Color) -> Self { self.line = Some((width, c, c)); self }
    pub fn border_down(mut self, width: Line, top: Color, bottom: Color) -> Self { self.line = Some((width, top, bottom)); self }
    pub fn radius(mut self, r: Radius) -> Self { self.radius = [Some(r); 4]; self }
    pub fn radius_top(mut self, r: Radius) -> Self { self.radius[0] = Some(r); self.radius[1] = Some(r); self }
    pub fn radius_bottom(mut self, r: Radius) -> Self { self.radius[2] = Some(r); self.radius[3] = Some(r); self }
    pub fn shadow(mut self, s: Shadow) -> Self { self.shadow = Some(s); self }
    pub fn clip(mut self) -> Self { self.clip = true; self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = Some(m); self }

    pub fn shake(mut self, turn: u64, by: Space, m: Motion) -> Self { self.shake = Some((turn, by, m)); self }

    pub(crate) fn corners(&self) -> [f32; 4] { self.radius.map(|r| r.map_or(0.0, Radius::px)) }

    pub(crate) fn less(mut self, px: f32) -> Self { self.less = px; self }
    pub(crate) fn split(mut self) -> (Slot, El) {
        self.slot.frame = Some(Frame { painted: self.fill.is_some() || self.line.is_some(), along: self.along == Place::Middle, across: self.across == Place::Middle, column: self.flow == Flow::Column, layers: self.flow == Flow::Layers });
        let corners = self.corners();
        let mut e = match self.flow { Flow::Column => col(), _ => row() };
        if self.flow == Flow::Layers {
            let mut kids = self.kids.into_iter();
            e = e.items_stretch();
            let along_with = |wrap: El, child: &El| match child.key_ref() { Some(key) => { let key = format!("layer {key}"); wrap.key(key) } None => wrap };
            if let Some(first) = kids.next() { e = e.child(place(along_with(row().grow(1.0).shrink(), &first.0), self.along, self.across).child(first.0)) }
            e = e.children(kids.map(|k| place(along_with(row().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)), &k.0), self.along, self.across).child(k.0)));
        } else {
            e = place(e, self.along, self.across).children(self.kids.into_iter().map(|k| k.0));
        }
        if let Some(g) = self.gap { e = e.gap(g.px()) }
        let [t, r, b, l] = self.pad.map(|p| p.map_or(0.0, |p| (p.px() - self.less).max(0.0)));
        if [t, r, b, l] != [0.0; 4] { e = e.pt(t).pr(r).pb(b).pl(l) }
        match (self.fill, self.fade_to) {
            (Some(a), Some(b)) => e = e.linear_gradient(std::f32::consts::PI, [(0.0, a.paint()), (1.0, b.paint())]),
            (Some(c), None) => {
                e = e.fill(c.paint());
                if let Some(curve) = self.motion.map(Motion::plays) { e = e.live_fill(glide::color(&self.slot.place(), c.paint(), curve)) }
            }
            _ => {}
        }
        if corners != [0.0; 4] { e = if corners == [corners[0]; 4] { e.radius(corners[0]) } else { e.corners(corners) } }
        if let Some((w, a, b)) = self.line { e = if a == b { e.border(w.px(), a.paint()) } else { e.border_gradient(w.px(), a.paint(), b.paint()) } }
        if self.clip { e = e.clip_corners(corners) }
        if let Some(s) = self.shadow {
            let (y, blur, c) = s.drop();
            if self.clip { e = row().items_stretch().corners(corners).child(e.w_full().shrink()) }
            e = e.shadow(y, blur, c);
        }
        if let Some(m) = self.motion { e = m.moves_alone(e) }
        if let Some((turn, by, m)) = self.shake {
            let shake = glide::kept(&format!("{} shake", self.slot.place()), glide::Shake::new);
            shake.turn(turn, by.px(), m.plays());
            glide::drawn(shake.clone());
            e = e.live_offset(&shake.now);
        }
        (self.slot, e)
    }
}

fn place(e: El, along: Place, across: Place) -> El {
    let e = match along { Place::Start | Place::Stretch => e.justify_start(), Place::Middle => e.justify_center(), Place::End => e.justify_end(), Place::Apart => e.justify_between() };
    match across { Place::Start => e.items_start(), Place::Middle => e.items_center(), Place::End => e.items_end(), Place::Stretch | Place::Apart => e.items_stretch() }
}

impl<S> From<Box<S>> for Node<S> {
    fn from(b: Box<S>) -> Self { let (slot, e) = b.split(); Node::new(slot.put(e)) }
}

impl<S> Node<S> {
    pub(crate) fn wrap(slot: Slot, inside: El) -> Self { Node::new(slot.put(el().items_center().justify_center()).child(inside)) }
}
