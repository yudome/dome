part!(Box<S>);
part!(Press<S>);
part!(Text);

pub struct Meter(u32);

impl<S> From<Meter> for Node<S> {
    fn from(m: Meter) -> Self {
        Box::row().gap(space::SMALL).child(Icon::new(icon::CHECK)).child(Text::new("Level")).child(Box::row().fill().child(Text::new(m.0.to_string())).child(Text::new("%"))).child(Press::new("More", Box::row().child(Text::new("More")))).into()
    }
}

pub fn spread(all: &[f32], room: f32, gap: f32) -> Vec<f32> {
    let used: f32 = all.iter().sum::<f32>() + gap * all.len().saturating_sub(1) as f32;
    let spare = (room - used).max(0.0) / all.len().max(1) as f32;
    let mut at = 0.0;
    all.iter().map(|w| { let here = at; at += w + spare + gap; here.round() }).collect()
}
