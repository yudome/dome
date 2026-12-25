use kit::{Box, Icon, Part, Stage};

kit::theme!("moves.toml");

fn middle(turned: bool, wide: f32, high: f32, scale: f32) -> Option<[f32; 2]> {
    let mut s = Stage::new((), (wide, high), scale, move |_, _| Box::<()>::row().center().fill().color(color::BACKGROUND).child(Icon::glyph(">").turned(turned)).into());
    let shot = s.shot()?;
    let base = shot.at(0, 0)[0] as f32;
    let (mut sum, mut at) = (0.0, [0.0; 2]);
    for y in 0..shot.height { for x in 0..shot.width {
        let ink = (shot.at(x, y)[0] as f32 - base).abs();
        sum += ink;
        at[0] += ink * (x as f32 + 0.5);
        at[1] += ink * (y as f32 + 0.5);
    } }
    assert!(sum > 0.0, "nothing is drawn");
    Some([at[0] / sum - shot.width as f32 / 2.0, at[1] / sum - shot.height as f32 / 2.0])
}

#[test]
fn a_turned_icon_stays_where_it_was() {
    for scale in [1.0, 1.25, 1.5, 2.0] { for (wide, high) in [(60.0, 40.0), (61.0, 40.0), (60.0, 41.0), (61.0, 41.0)] {
        let (Some(plain), Some(turned)) = (middle(false, wide, high, scale), middle(true, wide, high, scale)) else { return };
        let off = [plain[0] + turned[0], plain[1] + turned[1]];
        assert!(turned[1].abs() <= 0.8 && off[1].abs() <= 1.05, "{scale} {wide}x{high}: plain {plain:.2?} turned {turned:.2?}");
    } }
}
