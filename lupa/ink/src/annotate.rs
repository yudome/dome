use crate::stroke::{Point, Rect, Stroke};
use lupa_core::ids::AgentId;

const STEP_NS: u64 = 8_000_000;
const CIRCLE_SEGMENTS: usize = 64;
const HEAD_ANGLE: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Annotation {
    Circle { bounds: Rect },
    Arrow { from: (f32, f32), to: (f32, f32) },
    Underline { bounds: Rect },
}

impl Annotation {
    pub fn stroke(&self, id: u64, agent: AgentId) -> Stroke {
        let xy: Vec<(f32, f32)> = match *self {
            Annotation::Circle { bounds } => {
                let cx = bounds.x + bounds.w * 0.5;
                let cy = bounds.y + bounds.h * 0.5;
                let rx = bounds.w * 0.5;
                let ry = bounds.h * 0.5;
                (0..=CIRCLE_SEGMENTS)
                    .map(|i| {
                        let a = std::f32::consts::TAU * i as f32 / CIRCLE_SEGMENTS as f32;
                        (cx + rx * a.cos(), cy + ry * a.sin())
                    })
                    .collect()
            }
            Annotation::Arrow { from, to } => {
                let dx = to.0 - from.0;
                let dy = to.1 - from.1;
                let len = dx.hypot(dy);
                if len <= f32::EPSILON {
                    vec![from, to]
                } else {
                    let h = (len * 0.25).clamp(2.0, 24.0).min(len * 0.4);
                    let ux = dx / len;
                    let uy = dy / len;
                    let (s, c) = HEAD_ANGLE.sin_cos();
                    let wing = |sign: f32| {
                        let wx = -(ux * c - sign * uy * s) * h;
                        let wy = -(sign * ux * s + uy * c) * h;
                        (to.0 + wx, to.1 + wy)
                    };
                    let left = wing(-1.0);
                    let right = wing(1.0);
                    vec![from, to, left, to, right]
                }
            }
            Annotation::Underline { bounds } => {
                let y = bounds.y + bounds.h;
                vec![(bounds.x, y), (bounds.x + bounds.w, y)]
            }
        };
        Stroke {
            id,
            agent: Some(agent),
            points: xy
                .iter()
                .enumerate()
                .map(|(i, &(x, y))| Point {
                    x,
                    y,
                    t_ns: i as u64 * STEP_NS,
                    pressure: 1.0,
                })
                .collect(),
        }
    }
}
