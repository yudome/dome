use crate::{Color, Glyph, Node, Size, part::{Slot, part}, theme::{Drawn, icon_font}, words::seat};
use std::rc::Rc;

pub struct Icon { slot: Slot, drawn: Drawn, size: Size, color: Option<Color> }
part!(Icon);

impl Icon {
    #[track_caller]
    fn drawn(drawn: Drawn) -> Self { Self { slot: Slot::new("Icon"), drawn, size: crate::size::ICON, color: None } }
    #[track_caller]
    pub fn new(g: Glyph) -> Self { Self::drawn(g.drawn()) }
    #[track_caller]
    pub fn glyph(text: impl Into<Rc<str>>) -> Self { Self::drawn(Drawn::Glyph(text.into())) }
    pub fn size(mut self, s: Size) -> Self { self.size = s; self }
    pub fn color(mut self, c: Color) -> Self { self.color = Some(c); self }
}

impl<S> From<Icon> for Node<S> {
    fn from(i: Icon) -> Self {
        let px = i.size.px();
        let mut e = match i.drawn {
            Drawn::Svg(svg) => rune::icon(svg, px),
            Drawn::Glyph(g) => {
                let (font, [x, y]) = seat(&g, icon_font(px), false);
                rune::el().size(px, px).items_center().justify_center().child(rune::text(g).font(font).nowrap().offset(x, y))
            }
        };
        if let Some(c) = i.color { e = e.color(c.paint()) }
        Node::wrap(i.slot, e)
    }
}
