use crate::{At, Bar, Overlay, Popup, Screen, Side, Stand, surface::{Set, Spare, along, spare}, theme};

pub(crate) struct Spot { pub(crate) side: Side, pub(crate) margin: f32, pub(crate) at: At, pub(crate) inset: f32 }

pub(crate) type Mark = Option<(Side, (f32, f32))>;

pub(crate) fn room<S>(set: &Set<S>, s: &Screen, upright: bool) -> f32 {
    theme::set_scale(s.scale);
    let taken: f32 = set.bars.iter().filter(|b| b.reserve && set.side(b).upright() != upright).map(|b| b.thick.px()).sum();
    if upright { s.height - taken } else { s.width - taken }
}

pub(crate) fn popup<S>(set: &Set<S>, p: &Popup<S>, s: &Screen, mark: Mark, stand: Stand, size: (f32, f32)) -> Spot {
    theme::set_scale(s.scale);
    let gap = p.gap.px();
    let edges = p.edges.map_or((gap, gap), |(a, b)| (a.px(), b.px()));
    let (side, item, at) = mark.map_or_else(|| {
        let side = set.bars.first().map_or(Side::Top, |b| set.side(b));
        (side, (0.0, room(set, s, side.upright())), p.at)
    }, |(side, item)| (side, item, p.at));
    if let Stand::Screen(x, y) = stand {
        let [left, top, _, bottom] = spare(p.framed, None);
        let taken = |side: Side| set.bars.iter().filter(|b| b.reserve && set.side(b) == side).map(|b| b.thick.px()).sum::<f32>();
        let (side, margin) = match y {
            At::End => (Side::Bottom, gap - bottom),
            At::Start => (Side::Top, gap - top),
            At::Middle => (Side::Top, ((s.height - size.1) / 2.0).round() - top),
        };
        let inset = match x {
            None => along(p.at, item, size.0, room(set, s, false), edges),
            Some(x) => along(x, (0.0, s.width), size.0, s.width, (gap, gap)) - taken(Side::Left),
        };
        return Spot { side, margin: margin - taken(side), at: At::Start, inset: inset - left }
    }
    let whole = (0.0, room(set, s, side.upright()));
    let (item, at) = match stand { Stand::Bar => (whole, At::Middle), Stand::End => (whole, At::End), _ => (item, at) };
    let own = if side.upright() { size.1 } else { size.0 };
    let [left, top, right, bottom] = spare(p.framed, Some((side, p.gap)));
    let (near, start) = match side { Side::Top => (top, left), Side::Bottom => (bottom, left), Side::Left => (left, top), Side::Right => (right, top) };
    Spot { side, margin: gap - near, at: At::Start, inset: along(at, item, own, room(set, s, side.upright()), edges) - start }
}

pub(crate) fn most<S>(set: &Set<S>, p: &Popup<S>, s: &Screen, mark: Mark, stand: Stand) -> Option<(Side, (f32, f32))> {
    if p.quiet || matches!(stand, Stand::Screen(_, At::Middle)) { return None }
    let at = popup(set, p, s, mark, stand, (0.0, 0.0));
    let upright = at.side.upright();
    let deep = (room(set, s, !upright) - at.margin).floor();
    let long = if p.spread { room(set, s, upright) } else { 0.0 };
    (p.spread || !upright).then_some((at.side, if upright { (deep, long) } else { (long, deep) }))
}

pub(crate) fn around([left, top, right, bottom]: Spare, (w, h): (f32, f32)) -> (f32, f32) { (w + left + right, h + top + bottom) }

pub(crate) fn overlay<S>(set: &Set<S>, o: &Overlay<S>, s: &Screen, size: (f32, f32)) -> Spot {
    theme::set_scale(s.scale);
    let (gap, [spare, ..]) = (o.gap.px(), spare(o.framed, None));
    let (side, margin) = match o.y {
        At::Start => (Side::Top, gap),
        At::End => (Side::Bottom, gap),
        At::Middle => (Side::Top, ((room(set, s, true) - size.1) / 2.0).max(gap).round()),
    };
    Spot { side, margin: margin - spare, at: o.x, inset: if o.x == At::Middle { 0.0 } else { gap - spare } }
}

pub(crate) fn bars<S>(set: &Set<S>, s: &Screen) -> (Vec<(&'static Bar<S>, Rect)>, Rect) {
    theme::set_scale(s.scale);
    let whole = Rect { x: 0.0, y: 0.0, w: s.width, h: s.height };
    let mut free = whole;
    let all = set.bars.iter().map(|b| {
        let thick = b.thick.px();
        let at = if b.reserve { free } else { whole }.strip(set.side(b), thick);
        if b.reserve { free = free.less(set.side(b), thick) }
        (*b, at)
    }).collect();
    (all, free)
}

pub(crate) fn tip(on: Rect, beside: bool, (w, h): (f32, f32), s: &Screen, gap: f32) -> (f32, f32) {
    let middle = |start: f32, long: f32, own: f32, room: f32| (start + (long - own) / 2.0).min(room - own - gap).max(gap).round();
    let away = |start: f32, long: f32, own: f32, room: f32| if start + long + 2.0 * gap + own <= room { start + long + gap } else { (start - gap - own).max(gap) }.round();
    if beside { (away(on.x, on.w, w, s.width), middle(on.y, on.h, h, s.height)) } else { (middle(on.x, on.w, w, s.width), away(on.y, on.h, h, s.height)) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect { pub(crate) x: f32, pub(crate) y: f32, pub(crate) w: f32, pub(crate) h: f32 }

impl Rect {
    pub(crate) fn strip(self, side: Side, thick: f32) -> Rect {
        match side {
            Side::Top => Rect { h: thick, ..self },
            Side::Bottom => Rect { y: self.y + self.h - thick, h: thick, ..self },
            Side::Left => Rect { w: thick, ..self },
            Side::Right => Rect { x: self.x + self.w - thick, w: thick, ..self },
        }
    }
    pub(crate) fn less(self, side: Side, thick: f32) -> Rect {
        match side {
            Side::Top => Rect { y: self.y + thick, h: self.h - thick, ..self },
            Side::Bottom => Rect { h: self.h - thick, ..self },
            Side::Left => Rect { x: self.x + thick, w: self.w - thick, ..self },
            Side::Right => Rect { w: self.w - thick, ..self },
        }
    }
    pub(crate) fn put(self, spot: &Spot, (w, h): (f32, f32)) -> (f32, f32) {
        let run = |start: f32, long: f32, own: f32| match spot.at { At::Start => start + spot.inset, At::Middle => start + ((long - own) / 2.0).round(), At::End => start + long - own - spot.inset };
        match spot.side {
            Side::Top => (run(self.x, self.w, w), self.y + spot.margin),
            Side::Bottom => (run(self.x, self.w, w), self.y + self.h - h - spot.margin),
            Side::Left => (self.x + spot.margin, run(self.y, self.h, h)),
            Side::Right => (self.x + self.w - w - spot.margin, run(self.y, self.h, h)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_lands_on_its_side_of_the_free_room() {
        let free = Rect { x: 0.0, y: 0.0, w: 1000.0, h: 600.0 }.less(Side::Top, 32.0).less(Side::Left, 40.0);
        assert_eq!(free, Rect { x: 40.0, y: 32.0, w: 960.0, h: 568.0 });
        let at = |side, at, inset| free.put(&Spot { side, margin: 8.0, at, inset }, (200.0, 100.0));
        assert_eq!(at(Side::Top, At::Start, 10.0), (50.0, 40.0));
        assert_eq!(at(Side::Bottom, At::End, 10.0), (790.0, 492.0));
        assert_eq!(at(Side::Top, At::Middle, 0.0), (420.0, 40.0));
        assert_eq!(at(Side::Right, At::Start, 0.0), (792.0, 32.0));
    }

    #[test]
    fn a_tip_goes_below_its_item_or_where_there_is_room() {
        let s = Screen { name: "a".into(), x: 0.0, y: 0.0, width: 1000.0, height: 600.0, scale: 1.0 };
        let on = |x, y| Rect { x, y, w: 40.0, h: 32.0 };
        assert_eq!(tip(on(480.0, 0.0), false, (100.0, 20.0), &s, 4.0), (450.0, 36.0));
        assert_eq!(tip(on(0.0, 0.0), false, (100.0, 20.0), &s, 4.0), (4.0, 36.0));
        assert_eq!(tip(on(480.0, 568.0), false, (100.0, 20.0), &s, 4.0), (450.0, 544.0));
        assert_eq!(tip(on(0.0, 100.0), true, (100.0, 20.0), &s, 4.0), (44.0, 106.0));
        assert_eq!(tip(on(960.0, 100.0), true, (100.0, 20.0), &s, 4.0), (856.0, 106.0));
    }
}
