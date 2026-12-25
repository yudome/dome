use crate::{Color, Line, Node, color, line, part::{Slot, part}};
use rune::{LineCap, Shape, canvas_with};

#[derive(Clone, Copy, PartialEq)]
enum Look { Line, Filled, Bars }

pub struct Graph { slot: Slot, name: String, values: Vec<f32>, range: Option<(f32, f32)>, look: Look, color: Color, line: Line }
part!(Graph);

impl Graph {
    #[track_caller]
    pub fn new(name: impl Into<String>, values: impl Into<Vec<f32>>) -> Self { Self { slot: Slot::new("Graph"), name: name.into(), values: values.into(), range: None, look: Look::Line, color: color::ACCENT, line: line::THICK } }
    pub fn range(mut self, low: f32, high: f32) -> Self { self.range = Some((low, high)); self }
    pub fn filled(mut self) -> Self { self.look = Look::Filled; self }
    pub fn bars(mut self) -> Self { self.look = Look::Bars; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn line(mut self, l: Line) -> Self { self.line = l; self }
}

fn shares(values: &[f32], range: Option<(f32, f32)>) -> Vec<f32> {
    let (low, high) = range.unwrap_or_else(|| (0.0, values.iter().copied().filter(|v| v.is_finite()).fold(0.0, f32::max)));
    values.iter().map(|v| if high > low && v.is_finite() { ((v - low) / (high - low)).clamp(0.0, 1.0) } else { 0.0 }).collect()
}

fn draw(all: &[f32], look: Look, [w, h]: [f32; 2], scale: f32, thick: f32, ink: rune::Color) -> Shape {
    if all.is_empty() { return Shape::new() }
    if look == Look::Bars {
        let each = w / all.len() as f32;
        let snap = |v: f32| (v * scale).round() / scale;
        return all.iter().enumerate().fold(Shape::new(), |s, (i, v)| {
            let (from, to) = (snap(i as f32 * each), snap((i + 1) as f32 * each));
            let gap = if (to - from) * scale >= 3.0 { 1.0 / scale } else { 0.0 };
            let tall = snap(v * h);
            s.rect([from, h - tall, to - from - gap, tall], ink)
        });
    }
    let (room, edge) = (h - thick, thick / 2.0);
    let mut line: Vec<[f32; 2]> = all.iter().enumerate().map(|(i, v)| [edge + (w - thick) * i as f32 / (all.len() - 1).max(1) as f32, edge + room * (1.0 - v)]).collect();
    if line.len() == 1 { line.push([w - edge, line[0][1]]) }
    let mut shape = Shape::new();
    if look == Look::Filled {
        let mut under = line.clone();
        under.extend([[w - edge, h], [edge, h]]);
        shape = shape.fill(under, ink.alpha(ink.a * 0.25));
    }
    shape.stroke_with(line, false, thick, LineCap::Round, ink)
}

impl<S> From<Graph> for Node<S> {
    fn from(g: Graph) -> Self {
        let (all, look, thick, ink) = (shares(&g.values, g.range), g.look, g.line.px(), g.color.paint());
        Node::new(g.slot.put(canvas_with(move |size, scale| draw(&all, look, size, scale, thick, ink)).label(g.name)))
    }
}

#[cfg(test)]
mod tests {
    use super::shares;

    #[test]
    fn values_become_shares_of_their_range() {
        assert_eq!(shares(&[0.0, 5.0, 10.0], None), [0.0, 0.5, 1.0]);
        assert_eq!(shares(&[-1.0, 20.0, f32::NAN], Some((0.0, 10.0))), [0.0, 1.0, 0.0]);
        assert_eq!(shares(&[0.0, 0.0], None), [0.0, 0.0]);
    }
}
