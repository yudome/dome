use kit_theme::{IconLook, MotionLook, ShadowLook, TextLook, Theme};
use rune::{ShaderSpec, text::{IconSource, OwnedIcon}};
use std::{cell::{Cell, RefCell}, collections::HashMap, path::Path, rc::Rc};

macro_rules! tokens {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(pub(crate) u16);
        impl $name { #[doc(hidden)] pub const fn named(at: u16) -> Self { Self(at) } }
    )*};
}
tokens!(Space, Radius, Line, Alpha, Style, Motion, Shadow, Glyph, Effect);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color { at: u16, alpha: Option<Alpha>, seen: Option<[u8; 3]> }

impl Color {
    #[doc(hidden)]
    pub const fn named(at: u16) -> Self { Self { at, alpha: None, seen: None } }
    /// A colour that is itself the thing shown, such as a swatch of another theme.
    pub const fn sample(rgb: [u8; 3]) -> Self { Self { at: 0, alpha: None, seen: Some(rgb) } }
    fn rgba(self) -> [u8; 4] { self.seen.map_or_else(|| look(|t| t.color[self.at as usize]), |[r, g, b]| [r, g, b, 255]) }
    pub const fn at(self, alpha: Alpha) -> Self { Self { alpha: Some(alpha), ..self } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Size { at: u16, times: u16 }

impl Size {
    #[doc(hidden)]
    pub const fn named(at: u16) -> Self { Self { at, times: 1 } }
    pub const fn times(self, n: u16) -> Self { Self { times: self.times * n, ..self } }
}

#[derive(Clone, Copy, Debug)]
pub struct Source { pub path: &'static str, pub text: &'static str, files: &'static [(&'static str, &'static str)] }

impl Source {
    #[doc(hidden)]
    pub const fn new(path: &'static str, text: &'static str, files: &'static [(&'static str, &'static str)]) -> Self { Self { path, text, files } }

    fn packed(&self, name: &str) -> Result<String, String> {
        self.files.iter().find(|(n, _)| *n == name).map(|(_, body)| body.to_string()).ok_or_else(|| format!("no file {name}"))
    }
}

#[derive(Clone)]
pub(crate) enum Drawn { Svg(IconSource), Glyph(Rc<str>) }

struct Live { theme: Theme, icons: Vec<Drawn>, effects: Vec<ShaderSpec>, families: HashMap<String, rune::tok::Family> }

impl Live {
    fn new(theme: Theme) -> Result<Live, String> {
        let icons = theme.icon.iter().enumerate().map(|(i, look)| match look {
            IconLook::Svg(body) => OwnedIcon::from_restricted_svg(format!("theme-{i}"), body).map(|o| Drawn::Svg(o.into())).map_err(|e| format!("icon {i}: {e:?}")),
            IconLook::Glyph(g) => Ok(Drawn::Glyph(g.as_str().into())),
        }).collect::<Result<_, _>>()?;
        let effects = theme.effect.iter().enumerate().map(|(i, body)| check(body).map(|()| ShaderSpec::new(body.as_str())).map_err(|e| format!("effect.{}: {e}", theme.names().nth(11).unwrap().1[i]))).collect::<Result<_, _>>()?;
        let families = theme.text.iter().map(|t| &t.font).chain([&theme.icon_font]).map(|f| (f.clone(), if f == "monospace" { rune::tok::Family::SystemMono } else { rune::tok::Family::intern(f) })).collect();
        Ok(Live { theme, icons, effects, families })
    }
}

fn check(body: &str) -> Result<(), String> {
    let ours = format!("{}\n", rune::ELEMENT_SHADER_PRELUDE_WGSL);
    let skip = ours.lines().count() as u32;
    rune_wgsl::parse_and_validate(&(ours + body)).map(|_| ()).map_err(|e| match e.span { Some(s) if s.line > skip => format!("line {}: {}", s.line - skip, e.message), _ => e.message })
}

fn base() -> Theme { Theme::read(None, crate::BASE.text, &|n| crate::BASE.packed(n)).expect("the base theme was read by the build") }

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::new(base()).expect("the base icons were read by the build")); }

thread_local! { static OWN: RefCell<Theme> = RefCell::new(base()); static DRESS: RefCell<String> = const { RefCell::new(String::new()) }; }

thread_local! { static SCALE: Cell<f32> = const { Cell::new(1.0) }; }

pub(crate) fn scale() -> f32 { SCALE.get() }
pub(crate) fn set_scale(scale: f32) { SCALE.set(scale) }
pub(crate) fn whole(points: f32) -> f32 { (points * scale()).round() / scale() }

pub fn set(source: &Source) -> Result<(), String> {
    let own = Theme::read(Some(&base()), source.text, &|n| source.packed(n))?;
    let next = Live::new(own.clone())?;
    LIVE.with(|l| *l.borrow_mut() = next);
    OWN.set(own);
    DRESS.set(String::new());
    Ok(())
}

pub(crate) fn dress(text: &str) -> Result<bool, String> {
    if DRESS.with(|d| *d.borrow() == text) { return Ok(false) }
    worn(&OWN.with(|o| o.borrow().clone()), text)?;
    DRESS.set(text.into());
    Ok(true)
}

fn worn(own: &Theme, text: &str) -> Result<(), String> { swap(Theme::read(Some(own), text, &|n| Err(format!("no file {n}")))?) }

fn change(own: Theme) -> Result<(), String> {
    LIVE.with(|l| own.same_names(&l.borrow().theme))?;
    worn(&own, &DRESS.with(|d| d.borrow().clone()))?;
    OWN.set(own);
    Ok(())
}

pub fn reload(path: &Path) -> Result<(), String> { change(Theme::open(path, Some(&base()))?) }

pub(crate) fn refresh(own: Option<&Source>) -> Result<(), String> {
    let first = Path::new(crate::BASE.path);
    let base = if first.is_file() { Theme::open(first, None)? } else { base() };
    change(match own { Some(own) => Theme::open(Path::new(own.path), Some(&base))?, None => base })
}

fn swap(theme: Theme) -> Result<(), String> {
    LIVE.with(|l| theme.same_names(&l.borrow().theme))?;
    let next = Live::new(theme)?;
    LIVE.with(|l| *l.borrow_mut() = next);
    Ok(())
}

pub fn name() -> String { look(|t| t.name.clone()) }

fn look<R>(f: impl FnOnce(&Theme) -> R) -> R { LIVE.with(|l| f(&l.borrow().theme)) }

fn paint([r, g, b, a]: [u8; 4]) -> rune::Color { rune::Color::srgba_u8(r, g, b, a) }

macro_rules! pick {
    ($token:ident, $section:ident, $fit:expr) => { impl $token { pub(crate) fn px(self) -> f32 { $fit(look(|t| t.$section[self.0 as usize])) } } };
}
pick!(Space, space, whole);
pick!(Radius, radius, |v| v);
pick!(Line, line, |v: f32| if v == 0.0 { 0.0 } else { (v * scale()).floor().max(1.0) / scale() });
pick!(Alpha, alpha, |v| v);

impl Size { pub(crate) fn px(self) -> f32 { whole(look(|t| t.size[self.at as usize])) * f32::from(self.times) } }

impl Color {
    pub(crate) fn seen(self) -> [f32; 4] {
        let [r, g, b, a] = self.rgba().map(|c| f32::from(c) / 255.0);
        [r, g, b, a * self.alpha.map_or(1.0, Alpha::px)]
    }
    pub(crate) fn paint(self) -> rune::Color {
        let c = paint(self.rgba());
        self.alpha.map_or(c, |a| c.alpha(c.a * a.px()))
    }
}

impl Motion {
    pub(crate) fn spring(self) -> rune::Spring {
        let MotionLook { ms, bounce, .. } = look(|t| t.motion[self.0 as usize]);
        rune::Spring { duration: (ms / 1000.0).max(rune::Spring::NONE.duration), bounce }
    }
    pub(crate) fn curve(self) -> Option<rune::Curve> {
        let MotionLook { ms, curve, .. } = look(|t| t.motion[self.0 as usize]);
        curve.map(|[a, b, c, d]| rune::Curve::tween(ms / 1000.0, rune::Easing::cubic(a, b, c, d)))
    }
    pub(crate) fn plays(self) -> rune::Curve { self.curve().unwrap_or_else(|| self.spring().into()) }
    pub(crate) fn moves(self, e: rune::El) -> rune::El {
        let e = e.motion(self.spring());
        match self.curve() { Some(c) => e.opacity_motion(c).offset_motion(c).frame_motion(c), None => e }
    }
    pub(crate) fn moves_alone(self, e: rune::El) -> rune::El {
        let plays = self.plays();
        e.motion(rune::Spring::NONE).opacity_motion(plays).offset_motion(plays).frame_motion(plays)
    }
    pub(crate) fn comes(self, e: rune::El, how: rune::Transition) -> rune::El {
        let s = self.spring();
        let e = e.transition(how.springs(rune::SpringPair { enter: s, exit: s }));
        match self.curve() { Some(c) => e.transition_motion(c, c), None => e }
    }
}

impl Shadow {
    pub(crate) fn drop(self) -> (f32, f32, rune::Color) {
        let ShadowLook { y, blur, color } = look(|t| t.shadow[self.0 as usize]);
        (y, blur, paint(color))
    }
}

impl Style {
    pub(crate) fn font(self) -> rune::tok::TextStyle {
        LIVE.with(|l| {
            let live = l.borrow();
            let TextLook { font, size, weight, line, spacing, tabular, italic } = &live.theme.text[self.0 as usize];
            let mut s = rune::tok::TextStyle::new(*size, *weight).lh(size * line).tracking(*spacing).family(live.families[font]);
            if *tabular { s = s.features("\"tnum\"") }
            if *italic { s = s.italic() }
            s
        })
    }
}

impl Effect {
    pub(crate) fn spec(self) -> ShaderSpec { LIVE.with(|l| l.borrow().effects[self.0 as usize].clone()) }
}

impl Glyph {
    pub(crate) fn drawn(self) -> Drawn { LIVE.with(|l| l.borrow().icons[self.0 as usize].clone()) }
}

pub(crate) fn icon_font(size: f32) -> rune::tok::TextStyle {
    LIVE.with(|l| {
        let live = l.borrow();
        rune::tok::TextStyle::new(size, 400.0).lh(size).family(live.families[&live.theme.icon_font])
    })
}
