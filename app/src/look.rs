use rune::{Color, El, LineCap, LineJoin, Shape, StrokeStyle, TextStyle, col, el, row, text};

pub const GAP: f32 = 8.0;
pub const PAD: f32 = 16.0;
pub const SPACE: f32 = 24.0;
pub const COLUMN: f32 = 680.0;
pub const NARROW: f32 = 520.0;
pub const BODY: TextStyle = TextStyle::new(16.0, 500.0).lh(24.0);
pub const SMALL: TextStyle = TextStyle::new(14.0, 500.0).lh(20.0);
pub const TITLE: TextStyle = TextStyle::new(16.0, 600.0).lh(24.0);

pub struct Scheme { pub top: u32, pub low: u32, pub spot: u32, pub dark: u32, pub pill: u32 }
pub const VIOLET: Scheme = Scheme { top: 0xf2b4ff, low: 0x9168ff, spot: 0x6242fa, dark: 0x1a0349, pill: 0xf3e6ff };

pub struct Look { pub bg: Color, pub ink: Color, pub mine: Color, pub on: Color, pub field: Color, pub tray: Color, pub spot: Color, pub shade: Color }

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let (a, b) = (a.to_oklab(), b.to_oklab());
    Color::from_oklab(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
}

impl Look {
    pub fn new(s: &Scheme, dark: bool) -> Look {
        let [low, spot, ink, pill] = [s.low, s.spot, s.dark, s.pill].map(Color::srgb);
        let bg = if dark { mix(Color::srgb(0x0e0d11), ink, 0.48) } else { mix(Color::WHITE, pill, 0.42) };
        let field = if dark { pill } else { mix(pill, low, 0.20) };
        Look {
            bg, on: ink, field, spot,
            ink: if dark { mix(Color::WHITE, pill, 0.70) } else { ink },
            mine: if dark { mix(bg, low, 0.34) } else { mix(Color::WHITE, low, 0.24) },
            tray: mix(field, low, 0.24),
            shade: if dark { Color::srgba(0x00000057) } else { Color::srgba(0x1a034929) },
        }
    }
}

pub fn words(s: impl Into<String>, style: TextStyle, c: Color) -> El { text(s.into()).font(style).color(c) }

pub fn button(key: &str, label: &str, fill: Color, ink: Color, look: &Look) -> El {
    row().key(key.to_string()).role("button").h(32.0).px(PAD).gap(GAP).radius(16.0).center().focusable(true).focus_ring(2.0, 2.0, look.spot).fill(fill).hover(ink.alpha(0.10)).press(ink.alpha(0.16)).child(words(label, SMALL, ink))
}

pub fn quiet(key: &str, label: &str, on: Color, look: &Look) -> El { button(key, label, on.alpha(0.10), on, look) }
pub fn full(key: &str, label: &str, on: Color, over: Color, look: &Look) -> El { button(key, label, on, over, look) }

pub fn bubble(s: &str, fill: Color, ink: Color) -> El {
    col().max_w(480.0).py(GAP).px(PAD).radius(20.0).fill(fill).child(words(s.trim(), BODY, ink).wrap().selectable(true))
}

pub fn icon(d: &[&str], ink: Color) -> El {
    let style = StrokeStyle::new().with_cap(LineCap::Round).with_join(LineJoin::Round);
    el().size(16.0, 16.0).shape(d.iter().fold(Shape::new(), |s, d| s.stroke_svg_styled(d, 1.6, &style, ink)))
}

pub const MODEL: &[&str] = &["M8 1.8 9.6 6.4 14.2 8 9.6 9.6 8 14.2 6.4 9.6 1.8 8 6.4 6.4Z"];
pub const JOBS: &[&str] = &["M1.8 8a6.2 6.2 0 1 0 12.4 0a6.2 6.2 0 1 0 -12.4 0Z", "M8 4.6V8l2.3 1.5"];
pub const COMPUTER: &[&str] = &["M3.6 2.6h8.8a1.8 1.8 0 0 1 1.8 1.8v4.6a1.8 1.8 0 0 1 -1.8 1.8h-8.8a1.8 1.8 0 0 1 -1.8 -1.8v-4.6a1.8 1.8 0 0 1 1.8 -1.8Z", "M8 10.8v2.8M5.2 13.6h5.6"];
pub const MIC: &[&str] = &["M8 1.8a2.2 2.2 0 0 1 2.2 2.2v3.6a2.2 2.2 0 0 1 -4.4 0V4A2.2 2.2 0 0 1 8 1.8Z", "M3.4 7.4a4.6 4.6 0 0 0 9.2 0M8 12v2.2"];
pub const PRIVATE: &[&str] = &["M4.4 7.2h7.2a1.6 1.6 0 0 1 1.6 1.6v3.6a1.6 1.6 0 0 1 -1.6 1.6h-7.2a1.6 1.6 0 0 1 -1.6 -1.6v-3.6a1.6 1.6 0 0 1 1.6 -1.6Z", "M5 7.2V5a3 3 0 0 1 6 0v2.2"];
