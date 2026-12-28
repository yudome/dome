use serde::Deserialize;
use std::{collections::{BTreeMap, HashMap}, sync::LazyLock};
use rune::{Color, El, FillRule, LineCap, LineJoin, Shape, StrokeStyle, TextStyle, col, el, row, text};

pub const GAP: f32 = 8.0;
pub const PAD: f32 = 16.0;
pub const SPACE: f32 = 24.0;
pub const COLUMN: f32 = 680.0;
pub const NARROW: f32 = 520.0;
pub const BODY: TextStyle = TextStyle::new(16.0, 500.0).lh(24.0);
pub const SMALL: TextStyle = TextStyle::new(14.0, 500.0).lh(20.0);
pub const TITLE: TextStyle = TextStyle::new(16.0, 600.0).lh(24.0);

pub struct Scheme { pub low: u32, pub spot: u32, pub dark: u32, pub pill: u32 }
pub const VIOLET: Scheme = Scheme { low: 0x9168ff, spot: 0x6242fa, dark: 0x1a0349, pill: 0xf3e6ff };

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

pub fn bubble(s: &str, fill: Color, ink: Color, corners: [f32; 4]) -> El {
    col().max_w(480.0).py(GAP).px(PAD).corners(corners).fill(fill).child(words(s.trim(), BODY, ink).wrap_anywhere().selectable(true))
}

pub fn icon(d: &[&str], ink: Color) -> El {
    let style = StrokeStyle::new().with_cap(LineCap::Round).with_join(LineJoin::Round);
    el().size(16.0, 16.0).shape(d.iter().fold(Shape::new(), |s, d| s.stroke_svg_styled(d, 1.6, &style, ink)))
}

pub fn pointer() -> El {
    let d = "M2 1.4v11.2l2.9-2.5 1.9 4.1 2-.9-1.9-4h3.9Z";
    let style = StrokeStyle::new().with_join(LineJoin::Round);
    el().size(16.0, 16.0).shape(Shape::new().fill_svg_with(d, FillRule::NonZero, Color::srgb(0)).stroke_svg_styled(d, 1.0, &style, Color::srgb(0xffffff)))
}

pub const JOBS: &[&str] = &["M1.8 8a6.2 6.2 0 1 0 12.4 0a6.2 6.2 0 1 0 -12.4 0Z", "M8 4.6V8l2.3 1.5"];
pub const COMPUTER: &[&str] = &["M3.6 2.6h8.8a1.8 1.8 0 0 1 1.8 1.8v4.6a1.8 1.8 0 0 1 -1.8 1.8h-8.8a1.8 1.8 0 0 1 -1.8 -1.8v-4.6a1.8 1.8 0 0 1 1.8 -1.8Z", "M8 10.8v2.8M5.2 13.6h5.6"];
pub const MIC: &[&str] = &["M8 1.8a2.2 2.2 0 0 1 2.2 2.2v3.6a2.2 2.2 0 0 1 -4.4 0V4A2.2 2.2 0 0 1 8 1.8Z", "M3.4 7.4a4.6 4.6 0 0 0 9.2 0M8 12v2.2"];

#[derive(Deserialize)]
struct Logo { w: f32, h: f32, even: bool, d: String }

fn data<T: serde::de::DeserializeOwned>(s: &str) -> T { serde_json::from_str(s).expect("icons are valid") }

static LOGOS: LazyLock<BTreeMap<String, Logo>> = LazyLock::new(|| data(include_str!("../icons/logos.json")));
static MAKERS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    data::<BTreeMap<String, Vec<String>>>(include_str!("../icons/makers.json")).into_iter().flat_map(|(maker, all)| all.into_iter().map(move |f| (f, maker.clone()))).collect()
});

fn logo(by: &str) -> Option<&'static Logo> {
    std::iter::successors(Some(by), |b| b.rsplit_once('-').map(|b| b.0)).find_map(|b| LOGOS.get(b))
}

pub fn known(by: &str) -> bool { logo(by).is_some() }

pub fn brand(by: &str, name: &str, ink: Color) -> El {
    if by == "local" { return icon(COMPUTER, ink) }
    match logo(by) {
        Some(l) => el().size(16.0, 16.0).shape(Shape::new().view_box(l.w, l.h).fill_svg_with(&l.d, if l.even { FillRule::EvenOdd } else { FillRule::NonZero }, ink)),
        None => row().size(16.0, 16.0).radius(8.0).center().fill(ink.alpha(0.16)).child(words(name.chars().next().unwrap_or('?').to_uppercase().to_string(), TextStyle::new(10.0, 700.0), ink)),
    }
}

fn maker(name: &str) -> &'static str {
    name.to_lowercase().split(|c: char| !c.is_ascii_alphabetic()).find_map(|w| MAKERS.get(w)).map_or("", |m| m)
}

pub fn mark(name: &str, ink: Color) -> El { brand(maker(name), name, ink) }

#[cfg(test)]
mod tests {
    #[test]
    fn every_logo_and_maker_is_found() {
        for by in ["openai", "chatgpt", "anthropic", "opencode-go", "google-vertex", "openrouter", "mistral", "xai", "moonshotai-cn", "github-copilot", "amazon-bedrock", "azure", "meta", "zai-coding-plan"] { assert!(super::known(by), "{by}") }
        assert!(!super::known("someone-new"));
        assert!(super::LOGOS.values().all(|l| l.d.len() > 10 && l.w > 0.0 && l.h > 0.0));
        for m in super::MAKERS.values() { assert!(super::LOGOS.contains_key(m), "{m}") }
        for (name, by) in [("Qwen4 Max", "qwen"), ("Muse Spark 1.3", "meta"), ("opencode/DeepSeek V4.1", "deepseek"), ("o3 mini", "openai"), ("Hy4 Flash", "tencent"), ("GLM-5.3 (Mistral AI)", "zai"), ("Shy Fox", "")] { assert_eq!(super::maker(name), by, "{name}") }
    }
}
