use crate::{Color, Glyph, Motion, Node, Size, part::{Slot, part}, theme::{Drawn, icon_font, scale}, words::{drawn, paint}};
use std::rc::Rc;

pub struct Icon { slot: Slot, drawn: Drawn, size: Size, color: Color, motion: Option<Motion>, turned: bool, rests: bool }
part!(Icon);

impl Icon {
    #[track_caller]
    fn drawn(drawn: Drawn) -> Self { Self { slot: Slot::new("Icon"), drawn, size: crate::size::ICON, color: crate::color::TEXT, motion: None, turned: false, rests: false } }
    #[track_caller]
    pub fn new(g: Glyph) -> Self { Self::drawn(g.drawn()) }
    #[track_caller]
    pub fn glyph(text: impl Into<Rc<str>>) -> Self { Self::drawn(Drawn::Glyph(text.into())) }
    pub fn size(mut self, s: Size) -> Self { self.size = s; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn turned(mut self, on: bool) -> Self { self.turned = on; self }
    pub fn resting(mut self) -> Self { self.rests = true; self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = Some(m); self }
}

impl<S> From<Icon> for Node<S> {
    fn from(i: Icon) -> Self {
        let px = i.size.px();
        let dyed = |e| paint(e, &i.slot.place(), i.color, i.motion);
        let e = match i.drawn {
            Drawn::Svg(svg) => dyed(rune::icon(svg, px)),
            Drawn::Glyph(g) => {
                let (scale, font) = (scale(), icon_font(px));
                let font = font.lh((font.line_px() * scale).round() / scale);
                let [left, top, right, bottom] = drawn(&g, font, scale);
                let fit = |ink: f32| {
                    let side = (px * scale).round();
                    let [a, b] = [side, side + 1.0].map(|s| { let at = (s - ink) / 2.0; (s / scale, at.round() / scale, (at - at.round()).abs()) });
                    if b.2 + 0.1 < a.2 { b } else { a }
                };
                let ((mut wide, mut x, _), (mut high, mut y, _)) = (fit(left + right), fit(top + bottom));
                if i.rests { high = (px * scale).round() / scale; y = high - bottom.round() / scale; wide = (right - left).ceil() / scale; x = -left.round() / scale }
                crate::part::el().size(wide, high).paint_contained_self().items_start().justify_start().child(dyed(rune::text(g).font(font).nowrap().offset(x, y)))
            }
        };
        let e = if i.turned { e.rotate(std::f32::consts::PI) } else { e };
        Node::wrap(i.slot, e)
    }
}
