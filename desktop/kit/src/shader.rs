use crate::{Color, Effect, Node, Picture, part::{Slot, part}};
use rune::{El, ElementShader, Pixels, ShaderPending, el};

pub struct Shader { slot: Slot, effect: Effect, values: Vec<[f32; 4]>, pixels: Vec<Pixels>, moving: bool, over: Option<El> }
part!(Shader);

impl Shader {
    #[track_caller]
    pub fn new(effect: Effect) -> Self { Self { slot: Slot::new("Shader"), effect, values: vec![], pixels: vec![], moving: false, over: None } }
    #[track_caller]
    pub fn over<S>(effect: Effect, inside: impl Into<Node<S>>) -> Self { Self { over: Some(inside.into().0), ..Self::new(effect) } }
    pub fn values(mut self, v: [f32; 4]) -> Self { self.values.push(v); self }
    pub fn color(self, c: Color) -> Self { let c = c.paint(); self.values([c.r, c.g, c.b, c.a]) }
    pub fn picture(self, p: &Picture) -> Self { self.pixels(p.pixels()) }
    pub(crate) fn pixels(mut self, p: &Pixels) -> Self { self.pixels.push(p.clone()); self }
    pub fn moving(mut self) -> Self { self.moving = true; self }
}

impl<S> From<Shader> for Node<S> {
    fn from(s: Shader) -> Self {
        let shader = ElementShader::new(s.effect.spec()).clock(s.moving).pending(ShaderPending::Hidden);
        let shader = s.pixels.iter().fold(s.values.into_iter().fold(shader, ElementShader::uniform_vec4), ElementShader::texture);
        let e = match s.over { Some(inside) => el().items_stretch().child(inside), None => el().fill(rune::Color::WHITE) };
        Node::new(s.slot.put(e.shader(shader)))
    }
}
