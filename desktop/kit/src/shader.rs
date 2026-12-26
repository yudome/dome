use crate::{Color, Effect, Motion, Node, Picture, glide::{self, Beat, Lane}, part::{Slot, part}};
use rune::{El, ElementShader, Pixels, ShaderPending};
use crate::part::el;

enum Value { Fixed([f32; 4]), Lane(u64, Vec<([f32; 4], Motion)>), From([f32; 4], u64, Vec<([f32; 4], Motion)>), Beat(Motion) }

pub struct Shader { slot: Slot, effect: Effect, values: Vec<Value>, pixels: Vec<Pixels>, moving: bool, over: Option<El> }
part!(Shader);

impl Shader {
    #[track_caller]
    pub fn new(effect: Effect) -> Self { Self { slot: Slot::new("Shader"), effect, values: vec![], pixels: vec![], moving: false, over: None } }
    #[track_caller]
    pub fn over<S>(effect: Effect, inside: impl Into<Node<S>>) -> Self { Self { over: Some(inside.into().0), ..Self::new(effect) } }
    pub fn values(mut self, v: [f32; 4]) -> Self { self.values.push(Value::Fixed(v)); self }
    pub fn color(self, c: Color) -> Self { self.values(four(c)) }
    pub fn eased(self, v: [f32; 4], m: Motion) -> Self { let id = v.iter().fold(7, |id: u64, n| id.wrapping_mul(1_099_511_628_211) ^ u64::from(n.to_bits())); self.play(id, vec![(v, m)]) }
    pub fn eased_color(self, c: Color, m: Motion) -> Self { self.eased(four(c), m) }
    pub fn play(mut self, id: u64, steps: Vec<([f32; 4], Motion)>) -> Self { self.values.push(Value::Lane(id, steps)); self }
    pub fn play_from(mut self, from: [f32; 4], id: u64, steps: Vec<([f32; 4], Motion)>) -> Self { self.values.push(Value::From(from, id, steps)); self }
    pub fn beat(mut self, every: Motion) -> Self { self.values.push(Value::Beat(every)); self }
    pub fn picture(self, p: &Picture) -> Self { self.pixels(p.pixels()) }
    pub(crate) fn pixels(mut self, p: &Pixels) -> Self { self.pixels.push(p.clone()); self }
    pub fn moving(mut self) -> Self { self.moving = true; self }
}

fn four(c: Color) -> [f32; 4] { c.seen() }

impl<S> From<Shader> for Node<S> {
    fn from(s: Shader) -> Self {
        let shader = ElementShader::new(s.effect.spec()).clock(s.moving).pending(ShaderPending::Hidden);
        let key = s.slot.place();
        let mut starts = false;
        let shader = s.values.into_iter().enumerate().fold(shader, |shader, (i, v)| match v {
            Value::Fixed(v) => shader.uniform_vec4(v),
            Value::Lane(..) | Value::From(..) => {
                let lane = glide::kept(&format!("{key} lane {i}"), Lane::new);
                let (id, steps) = match v { Value::From(from, id, steps) => { lane.start(from); (id, steps) } Value::Lane(id, steps) => (id, steps), _ => unreachable!() };
                lane.play(id, steps.into_iter().map(|(v, m)| (v, m.plays())).collect());
                glide::drawn(lane.clone());
                shader.live_vec4(&lane.now)
            }
            Value::Beat(every) => {
                let every = every.spring().duration;
                let beat = glide::kept(&format!("{key} beat {i} {every}"), || Beat::new(every));
                glide::drawn(beat.clone());
                starts = true;
                shader.live_vec4(&beat.now)
            }
        });
        let shader = s.pixels.iter().fold(shader, ElementShader::texture);
        let mut e = match s.over { Some(inside) => el().items_stretch().child(inside), None => el().fill(rune::Color::WHITE) };
        if starts { e = glide::starts(e) }
        Node::new(s.slot.put(e.shader(shader)))
    }
}
