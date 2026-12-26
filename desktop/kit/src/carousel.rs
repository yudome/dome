use crate::{Choice, Color, Line, Motion, Node, Size, act::Held, color, glide::{self, Slide}, line, motion, part::{Slot, el, part}, slider::rolled};
use rune::{Cursor, El, Tx};
use std::cell::Cell;

type Face<S> = Box<dyn Fn(usize) -> Node<S>>;

pub struct Carousel<S> { slot: Slot, choice: Choice<S>, tile: (Size, Size), face: Face<S>, over: Option<Face<S>>, shade: Color, ring: (Line, Color), motion: Motion }
part!(Carousel<S>);

const MOST: usize = 7;
const SPREAD: f32 = 3.4;
const SMALL: f32 = 0.35;
const TILT: f32 = 40.0;
const EYE: f32 = 1024.0;
const DARKEST: f32 = 0.8;

impl<S: 'static> Carousel<S> {
    #[track_caller]
    pub fn new(choice: Choice<S>, face: impl Fn(usize) -> Node<S> + 'static) -> Self {
        Self { slot: Slot::new("Carousel"), choice, tile: (crate::size::TILE, crate::size::TILE), face: Box::new(face), over: None, shade: color::SURFACE, ring: (line::THICK, color::TEXT), motion: motion::SMOOTH }
    }
    pub fn tile(mut self, width: Size, height: Size) -> Self { self.tile = (width, height); self }
    pub fn over(mut self, f: impl Fn(usize) -> Node<S> + 'static) -> Self { self.over = Some(Box::new(f)); self }
    pub fn shade(mut self, c: Color) -> Self { self.shade = c; self }
    pub fn ring(mut self, l: Line, c: Color) -> Self { self.ring = (l, c); self }
    pub fn motion(mut self, m: Motion) -> Self { self.motion = m; self }
}

struct Reel { slide: Slide, goal: Cell<Option<i64>> }

impl glide::Moves for Reel {
    fn wake(&self, clock: f64) -> Option<std::time::Duration> { self.slide.wake(clock) }
    fn redraws(&self) -> bool { self.slide.redraws() }
}

fn nearest(goal: i64, chosen: usize, count: usize) -> i64 {
    let count = count.max(1) as i64;
    let ahead = (chosen as i64 - goal).rem_euclid(count);
    goal + if ahead * 2 > count { ahead - count } else { ahead }
}

fn away(i: usize, at: f32, count: usize) -> Option<f32> {
    let (count, shown) = (count as f32, count.min(MOST) as f32);
    let d = (i as f32 - at + shown / 2.0).rem_euclid(count) - shown / 2.0;
    (d < shown / 2.0).then_some(d * 2.0 / shown)
}

impl<S: 'static> From<Carousel<S>> for Node<S> {
    fn from(c: Carousel<S>) -> Self {
        let (count, chosen) = (c.choice.count, c.choice.chosen.unwrap_or(0));
        let place = c.slot.place();
        let steps = c.choice.clone();
        let reel = glide::kept(&format!("{place} reel {}", c.choice.name), || Reel { slide: Slide::new(), goal: Cell::new(None) });
        let goal = reel.goal.get().map_or(chosen as i64, |goal| nearest(goal, chosen, count));
        reel.goal.set(Some(goal));
        let at = reel.slide.glide(goal as f32, c.motion.plays());
        glide::drawn(reel);
        let (wide, tall) = (c.tile.0.px(), c.tile.1.px());
        let mut near: Vec<(usize, f32)> = (0..count).filter_map(|i| Some((i, away(i, at, count)?))).collect();
        near.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()).then(a.0.cmp(&b.0)));
        let tiles = near.into_iter().map(|(i, far)| {
            let small = 1.0 - (1.0 - SMALL) * far.abs();
            let choice = c.choice.clone();
            let full = || el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
            let mut e: El = el().key(format!("tile {i}")).w(wide).h(tall).cursor(Cursor::Pointer).child(full().items_stretch().clip_corners([0.0; 4]).child((c.face)(i).0))
                .child(full().fill(c.shade.paint().alpha(((1.0 - small) * 3.0).min(DARKEST))));
            if i == chosen { e = e.child(full().border(c.ring.0.px(), c.ring.1.paint())) }
            if let Some(over) = &c.over { e = e.child(full().items_stretch().child(over(i).0)) }
            let turned = motion::NONE.moves(e).scale(small).scale_motion(rune::Spring::NONE).rotate_y(-far * TILT.to_radians()).rotate_y_motion(rune::Spring::NONE).perspective(EYE)
                .on_press(move |h: &mut Held<S>, tx: &mut Tx| h.run(tx, |s, act| if choice.chosen == Some(i) { choice.open(s, i, act) } else { choice.choose(s, i, act) }));
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).items_center().justify_center().child(motion::NONE.moves(el().offset(wide * SPREAD / 2.0 * far, 0.0)).child(turned))
        });
        let e = el().on_wheel(move |h: &mut Held<S>, w, tx: &mut Tx| {
            let by = rolled(&place, &w);
            if by != 0.0 && count > 0 { h.run(tx, |s, act| steps.choose(s, (chosen as i64 + by.signum() as i64).rem_euclid(count as i64) as usize, act)) }
            true
        }).children(tiles);
        Node::new(c.slot.put(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortest_way_round_is_taken() {
        assert_eq!((nearest(0, 8, 9), nearest(-1, 0, 9), nearest(8, 0, 9), nearest(3, 5, 9)), (-1, 0, 9, 5));
    }

    #[test]
    fn seven_tiles_stand_around_the_chosen_one() {
        let seen: Vec<_> = (0..9).filter_map(|i| Some((i, away(i, 0.0, 9)?))).collect();
        assert_eq!(seen.iter().map(|t| t.0).collect::<Vec<_>>(), [0, 1, 2, 3, 6, 7, 8]);
        assert!((seen[6].1 + 2.0 / 7.0).abs() < 1e-5 && seen[0].1 == 0.0);
        assert_eq!(away(1, 0.0, 2), Some(-1.0));
    }
}
