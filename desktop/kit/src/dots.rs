use crate::{Color, Motion, Node, Size, Space, Style, glide, part::{Slot, el, part, row}, theme::scale, words::{drawn, seat}};
use rune::El;

pub struct Dots { slot: Slot, count: usize, words: Option<String>, room: Size, dot: Size, gap: Space, high: Size, caret: Option<(Size, Motion)>, style: Style, color: Color, picked: Option<(Color, Color)>, grow: Motion, shrink: Motion, glide: Motion, ink: Motion }
part!(Dots);

impl Dots {
    #[track_caller]
    pub fn new(count: usize, dot: Size, gap: Space, room: Size) -> Self {
        Self { slot: Slot::new("Dots"), count, words: None, room, dot, gap, high: dot.times(2), caret: None, style: crate::text::BODY, color: crate::color::TEXT, picked: None, grow: crate::motion::QUICK, shrink: crate::motion::QUICK, glide: crate::motion::QUICK, ink: crate::motion::QUICK }
    }
    pub fn high(mut self, s: Size) -> Self { self.high = s; self }
    pub fn readable(mut self, words: impl Into<String>, style: Style) -> Self { self.words = Some(words.into()); self.style = style; self }
    pub fn caret(mut self, wide: Size, blink: Motion) -> Self { self.caret = Some((wide, blink)); self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn picked(mut self, back: Color, ink: Color) -> Self { self.picked = Some((back, ink)); self }
    pub fn pops(mut self, grow: Motion, shrink: Motion) -> Self { self.grow = grow; self.shrink = shrink; self }
    pub fn motion(mut self, glide: Motion, ink: Motion) -> Self { self.glide = glide; self.ink = ink; self }
}

fn whole(v: f32) -> f32 { (v * scale()).round() / scale() }

fn middle(high: f32, own: f32) -> f32 { whole((high - own) / 2.0) }

impl<S> From<Dots> for Node<S> {
    fn from(d: Dots) -> Self {
        let (dot, gap, high) = (d.dot.px(), d.gap.px(), d.high.px());
        let step = dot + gap;
        let most = ((d.room.px() - dot) / step).floor().max(0.0) as usize + 1;
        let count = d.count.min(most);
        let ink = d.picked.map_or(d.color, |p| p.1);
        let place = d.slot.place();
        let font = seat("H", d.style.font(), true).0;
        let wide = match &d.words {
            Some(words) => whole(rune::text::measure(words, &[], font, None).0),
            None => (count as f32 * step - gap).max(0.0),
        };
        let start = whole(-wide / 2.0);
        let glide = d.glide.plays();
        let slides = |e: El, x: f32| if d.words.is_some() { e.offset(x, 0.0) } else { e.offset(x, 0.0).offset_motion(glide) };
        let mut kids = vec![];
        if let Some((back, _)) = d.picked && wide > 0.0 { kids.push(el().absolute(start - gap, 0.0).w(wide + 2.0 * gap).h(high).fill(back.paint())) }
        match &d.words {
            Some(words) => {
                let [_, top, _, bottom] = drawn("H", font, scale());
                kids.push(el().absolute(start, whole((high * scale() - top - bottom) / 2.0 / scale())).child(rune::text(words.clone()).font(font).nowrap().color(ink.paint())))
            }
            None => {
                let marks = (0..most).map(|n| {
                    let on = n < count;
                    el().size(dot, dot).key(format!("{place} dot {n}")).radius(dot / 2.0).fill(ink.paint()).live_fill(glide::color(&format!("{place} dot {n}"), ink.paint(), d.ink.plays()))
                        .scale(if on { 1.0 } else { 0.0 }).scale_motion(if on { d.grow } else { d.shrink }.plays())
                        .opacity(if on { 1.0 } else { 0.0 }).opacity_motion(d.glide.plays())
                });
                kids.push(slides(row().absolute(0.0, middle(high, dot)).gap(gap).key(format!("{place} dots")).children(marks), start))
            }
        }
        if let Some((width, blink)) = d.caret && d.picked.is_none() {
            let every = blink.spring().duration;
            let lit = glide::kept(&format!("{place} blink {every}"), || glide::Blink::new(every));
            glide::drawn(lit.clone());
            let after = if d.words.is_none() && wide > 0.0 { gap } else { 0.0 };
            let caret = el().w(width.px()).h(high).fill(d.color.paint()).live_opacity(&lit.lit);
            kids.push(slides(glide::starts(el().absolute(after, 0.0).key(format!("{place} caret"))).child(caret), start + wide));
        }
        Node::new(d.slot.put(row().w(d.room.px()).h(high).justify_center().child(el().w(0.0).h(high).children(kids))))
    }
}
