use std::{collections::HashMap, path::Path};
use toml::{Table, Value};

pub const SECTIONS: [&str; 12] = ["font", "color", "space", "size", "radius", "line", "alpha", "text", "motion", "shadow", "icon", "effect"];

#[derive(Clone, Debug, PartialEq)]
pub struct TextLook { pub font: String, pub size: f32, pub weight: f32, pub line: f32, pub spacing: f32, pub tabular: bool, pub italic: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionLook { pub ms: f32, pub bounce: f32, pub curve: Option<[f32; 4]> }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLook { pub y: f32, pub blur: f32, pub color: [u8; 4] }

#[derive(Clone, Debug, PartialEq)]
pub enum IconLook { Svg(String), Glyph(String) }

type Entries = Vec<(String, Value)>;

#[derive(Clone, Debug, Default)]
pub struct Theme {
    pub name: String,
    pub color: Vec<[u8; 4]>,
    pub space: Vec<f32>,
    pub size: Vec<f32>,
    pub radius: Vec<f32>,
    pub line: Vec<f32>,
    pub alpha: Vec<f32>,
    pub text: Vec<TextLook>,
    pub motion: Vec<MotionLook>,
    pub shadow: Vec<ShadowLook>,
    pub icon: Vec<IconLook>,
    pub effect: Vec<String>,
    pub icon_font: String,
    raw: Vec<Entries>,
}

pub type Files<'a> = &'a dyn Fn(&str) -> Result<String, String>;

pub fn folder(dir: &Path) -> impl Fn(&str) -> Result<String, String> + '_ {
    move |name| std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{}: {e}", dir.join(name).display()))
}

fn far(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (last + usize::from(x != *y)).min(row[j] + 1).min(row[j + 1] + 1);
            last = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

pub fn nearest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    known.into_iter().map(|k| (far(name, k), k)).min().filter(|(d, k)| *d <= 1 + k.len() / 3).map(|(_, k)| k)
}

fn unknown<'a>(place: &str, name: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    match nearest(name, known) {
        Some(k) => format!("unknown name `{name}` in {place}, did you mean `{k}`?"),
        None => format!("unknown name `{name}` in {place}"),
    }
}

fn number(at: &str, v: &Value) -> Result<f32, String> {
    v.as_float().or(v.as_integer().map(|i| i as f64)).map(|n| n as f32).filter(|n| n.is_finite()).ok_or_else(|| format!("{at} must be a number"))
}

fn length(at: &str, v: &Value) -> Result<f32, String> {
    number(at, v).and_then(|n| if n >= 0.0 { Ok(n) } else { Err(format!("{at} must not be negative")) })
}

struct Fields<'a> { at: String, table: &'a Table }

impl<'a> Fields<'a> {
    fn new(at: String, v: &'a Value, known: &[&str]) -> Result<Self, String> {
        let table = v.as_table().ok_or_else(|| format!("{at} must be a table of {}", known.join(", ")))?;
        match table.keys().find(|k| !known.contains(&k.as_str())) {
            Some(k) => Err(unknown(&at, k, known.iter().copied())),
            None => Ok(Fields { at, table }),
        }
    }
    fn number(&self, key: &str, or: Option<f32>) -> Result<f32, String> {
        match (self.table.get(key), or) {
            (Some(v), _) => number(&format!("{}.{key}", self.at), v),
            (None, Some(n)) => Ok(n),
            (None, None) => Err(format!("{} needs `{key}`", self.at)),
        }
    }
    fn length(&self, key: &str, or: Option<f32>) -> Result<f32, String> {
        self.number(key, or).and_then(|n| length(&format!("{}.{key}", self.at), &Value::Float(n.into())))
    }
    fn curve(&self, key: &str) -> Result<Option<[f32; 4]>, String> {
        let Some(v) = self.table.get(key) else { return Ok(None) };
        let at = format!("{}.{key}", self.at);
        let all = v.as_array().ok_or_else(|| format!("{at} must be four numbers"))?.iter().map(|n| number(&at, n)).collect::<Result<Vec<_>, _>>()?;
        let curve: [f32; 4] = all.try_into().map_err(|_| format!("{at} must be four numbers"))?;
        if [curve[0], curve[2]].iter().any(|x| !(0.0..=1.0).contains(x)) { return Err(format!("{at}: the first and third number go from 0 to 1")) }
        Ok(Some(curve))
    }
    fn flag(&self, key: &str) -> Result<bool, String> {
        self.table.get(key).map_or(Ok(false), |v| v.as_bool().ok_or_else(|| format!("{}.{key} must be true or false", self.at)))
    }
    fn word(&self, key: &str, or: &'a str) -> Result<&'a str, String> {
        self.table.get(key).map_or(Ok(or), |v| v.as_str().ok_or_else(|| format!("{}.{key} must be text", self.at)))
    }
}

fn hex(s: &str) -> Option<[u8; 4]> {
    let s = s.strip_prefix('#')?;
    if !s.is_ascii() || !matches!(s.len(), 6 | 8) { return None }
    let part = |i: usize| s.get(i..i + 2).map_or(Some(255), |p| u8::from_str_radix(p, 16).ok());
    Some([part(0)?, part(2)?, part(4)?, part(6)?])
}

fn color(at: &str, text: &str, all: &HashMap<&str, &str>, depth: usize) -> Result<[u8; 4], String> {
    let (base, share) = match text.trim().rsplit_once(' ') {
        Some((base, p)) => {
            let n = p.strip_suffix('%').and_then(|n| n.parse::<f32>().ok()).filter(|n| (0.0..=100.0).contains(n));
            (base.trim(), n.ok_or_else(|| format!("{at}: `{p}` is not a percentage"))? / 100.0)
        }
        None => (text.trim(), 1.0),
    };
    let mut c = if base.starts_with('#') {
        hex(base).ok_or_else(|| format!("{at}: `{base}` is not #rrggbb or #rrggbbaa"))?
    } else {
        let next = all.get(base).ok_or_else(|| unknown(at, base, all.keys().copied()))?;
        if depth == 0 { return Err(format!("{at} points back to itself")) }
        color(at, next, all, depth - 1)?
    };
    c[3] = (f32::from(c[3]) * share).round() as u8;
    Ok(c)
}

impl Theme {
    pub fn open(path: &Path, base: Option<&Theme>) -> Result<Theme, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Theme::read(base, &text, &folder(path.parent().unwrap_or(Path::new(".")))).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn read(base: Option<&Theme>, text: &str, files: Files) -> Result<Theme, String> {
        let table: Table = text.parse().map_err(|e| format!("{e}"))?;
        let empty = Table::new();
        let sub = |t: &'_ Table, k: &str| t.get(k).map_or(Ok(None), |v| v.as_table().cloned().map(Some).ok_or_else(|| format!("`{k}` must be a section")));
        if let Some(k) = table.keys().find(|k| !SECTIONS.contains(&k.as_str()) && !["name", "new"].contains(&k.as_str())) {
            return Err(unknown("the theme", k, SECTIONS.into_iter().chain(["name", "new"])));
        }
        let new = sub(&table, "new")?.unwrap_or_else(|| empty.clone());
        if let Some(k) = new.keys().find(|k| !SECTIONS.contains(&k.as_str())) { return Err(unknown("[new]", k, SECTIONS)) }
        let mut raw: Vec<Entries> = vec![];
        for (i, section) in SECTIONS.into_iter().enumerate() {
            let mut all = base.map_or_else(Vec::new, |b| b.raw[i].clone());
            for (k, v) in sub(&table, section)?.unwrap_or_default() {
                match all.iter_mut().find(|e| e.0 == k) {
                    Some(e) => e.1 = v,
                    None if base.is_none() => all.push((k, v)),
                    None => return Err(format!("{}; a name of your own goes in [new.{section}]", unknown(&format!("[{section}]"), &k, all.iter().map(|e| e.0.as_str())))),
                }
            }
            for (k, v) in sub(&new, section)?.unwrap_or_default() {
                if all.iter().any(|e| e.0 == k) { return Err(format!("`{k}` in [new.{section}] already exists, set it in [{section}]")) }
                all.push((k, v));
            }
            if let Some((k, _)) = all.iter().find(|(k, _)| !k.starts_with(|c: char| c.is_ascii_lowercase()) || !k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')) {
                return Err(format!("`{k}` in [{section}] must use a-z, 0-9 and -, and start with a letter"));
            }
            raw.push(all);
        }
        let name = table.get("name").map_or(Ok(base.map_or("", |b| &b.name)), |v| v.as_str().ok_or("`name` must be text"))?.to_string();
        Theme { name, raw, ..Default::default() }.resolve(base, files)
    }

    fn resolve(mut self, base: Option<&Theme>, files: Files) -> Result<Theme, String> {
        let raw = std::mem::take(&mut self.raw);
        let of = |s: &str| &raw[SECTIONS.iter().position(|x| *x == s).unwrap()];
        let words = |s: &'static str| of(s).iter().map(|(k, v)| v.as_str().map(|v| (k.as_str(), v)).ok_or_else(|| format!("{s}.{k} must be text"))).collect::<Result<Vec<_>, _>>();
        let lengths = |s: &'static str| of(s).iter().map(|(k, v)| length(&format!("{s}.{k}"), v)).collect::<Result<Vec<_>, _>>();
        let fonts: HashMap<_, _> = words("font")?.into_iter().collect();
        let font = |at: &str, name: &str| fonts.get(name).map(|f| f.to_string()).ok_or_else(|| unknown(at, name, fonts.keys().copied()));
        let listed = words("color")?;
        let colors: HashMap<_, _> = listed.iter().copied().collect();
        let paint = |at: &str, text: &str| color(at, text, &colors, colors.len());
        self.color = listed.iter().map(|(k, v)| paint(&format!("color.{k}"), v)).collect::<Result<_, _>>()?;
        (self.space, self.size, self.radius, self.line) = (lengths("space")?, lengths("size")?, lengths("radius")?, lengths("line")?);
        self.alpha = lengths("alpha")?;
        if self.alpha.iter().any(|a| *a > 1.0) { return Err("alpha goes from 0 to 1".into()) }
        self.text = of("text").iter().map(|(k, v)| {
            let f = Fields::new(format!("text.{k}"), v, &["font", "size", "weight", "line", "spacing", "tabular", "italic"])?;
            let look = TextLook { font: font(&f.at, f.word("font", "sans")?)?, size: f.length("size", None)?, weight: f.length("weight", Some(400.0))?, line: f.length("line", Some(1.4))?, spacing: f.number("spacing", Some(0.0))?, tabular: f.flag("tabular")?, italic: f.flag("italic")? };
            if look.size < 1.0 { return Err(format!("{}.size must be at least 1", f.at)) }
            Ok(look)
        }).collect::<Result<_, String>>()?;
        self.motion = of("motion").iter().map(|(k, v)| {
            let f = Fields::new(format!("motion.{k}"), v, &["ms", "bounce", "curve"])?;
            let look = MotionLook { ms: f.length("ms", None)?, bounce: f.number("bounce", Some(0.0))?, curve: f.curve("curve")? };
            if look.curve.is_some() && look.bounce != 0.0 { return Err(format!("{} takes `bounce` or `curve`, not both", f.at)) }
            if look.bounce.abs() >= 1.0 { return Err(format!("{}.bounce must be between -1 and 1", f.at)) }
            Ok(look)
        }).collect::<Result<_, String>>()?;
        self.shadow = of("shadow").iter().map(|(k, v)| {
            let f = Fields::new(format!("shadow.{k}"), v, &["y", "blur", "color"])?;
            Ok(ShadowLook { y: f.number("y", Some(0.0))?, blur: f.length("blur", None)?, color: paint(&f.at, f.word("color", "shade")?)? })
        }).collect::<Result<_, String>>()?;
        self.icon = words("icon")?.into_iter().enumerate().map(|(i, (k, v))| match v {
            _ if base.is_some_and(|b| b.raw[10].get(i) == Some(&of("icon")[i])) => Ok(base.unwrap().icon[i].clone()),
            "" => Err(format!("icon.{k} is empty")),
            v if v.ends_with(".svg") => files(v).map(IconLook::Svg).map_err(|e| format!("icon.{k}: {e}")),
            v => Ok(IconLook::Glyph(v.into())),
        }).collect::<Result<_, _>>()?;
        self.effect = words("effect")?.into_iter().enumerate().map(|(i, (k, v))| match v {
            _ if base.is_some_and(|b| b.raw[11].get(i) == Some(&of("effect")[i])) => Ok(base.unwrap().effect[i].clone()),
            v if v.ends_with(".wgsl") => files(v).map_err(|e| format!("effect.{k}: {e}")),
            _ => Err(format!("effect.{k} must name a .wgsl file")),
        }).collect::<Result<_, _>>()?;
        self.icon_font = font("the icons", "icon")?;
        self.raw = raw;
        Ok(self)
    }

    pub fn names(&self) -> impl Iterator<Item = (&'static str, Vec<&str>)> {
        SECTIONS.into_iter().zip(&self.raw).map(|(s, all)| (s, all.iter().map(|e| e.0.as_str()).collect()))
    }

    pub fn files(&self) -> Vec<&str> {
        self.raw[10..].iter().flatten().filter_map(|e| e.1.as_str()).filter(|v| v.ends_with(".svg") || v.ends_with(".wgsl")).collect()
    }

    pub fn same_names(&self, other: &Theme) -> Result<(), String> {
        for ((section, mine), (_, theirs)) in self.names().zip(other.names()) {
            if let Some(n) = theirs.iter().find(|n| !mine.contains(n)) { return Err(format!("[new.{section}] is missing `{n}`")) }
            if let Some(n) = mine.iter().find(|n| !theirs.contains(n)) { return Err(format!("`{n}` in [new.{section}] is not in the code yet, build again")) }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = include_str!("../../theme.toml");

    fn files(name: &str) -> Result<String, String> { if name.contains("gone") { Err("not there".into()) } else { Ok("<svg/>".into()) } }
    fn base() -> Theme { Theme::read(None, BASE, &files).unwrap() }
    fn over(text: &str) -> Result<Theme, String> { Theme::read(Some(&base()), text, &files) }
    fn says(text: &str, part: &str) { let e = over(text).unwrap_err(); assert!(e.contains(part), "{e}") }
    fn paint(t: &Theme, name: &str) -> [u8; 4] { let at = t.names().nth(1).unwrap().1.iter().position(|n| *n == name).unwrap(); t.color[at] }

    #[test]
    fn a_change_reaches_the_names_that_point_at_it() {
        assert_eq!(paint(&base(), "muted"), [255, 255, 255, 179]);
        assert_eq!(paint(&over("[color]\ntext = \"#112233\"").unwrap(), "muted"), [0x11, 0x22, 0x33, 179]);
    }

    #[test]
    fn unknown_names_are_refused_with_a_hint() {
        says("[color]\naccnt = \"#ffffff\"", "did you mean `accent`");
        says("[colour]\ntext = \"#ffffff\"", "did you mean `color`");
        says("[color]\ntext = \"acent\"", "did you mean `accent`");
        says("[text]\nbody = { size = 12, wieght = 3 }", "did you mean `weight`");
        says("[text]\nbody = { size = 12, font = \"mno\" }", "did you mean `mono`");
        says("[new.spce]\na = 1", "did you mean `space`");
    }

    #[test]
    fn wrong_values_are_refused() {
        says("[color]\ntext = \"#12\"", "not #rrggbb");
        says("[color]\ntext = \"#ééé\"", "not #rrggbb");
        says("[color]\ntext = \"accent\"\naccent = \"text\"", "back to itself");
        says("[color]\ntext = \"accent 140%\"", "not a percentage");
        says("[space]\nsmall = -1", "negative");
        says("[alpha]\nghost = 2", "0 to 1");
        says("[icon]\nclose = \"gone.svg\"", "not there");
        says("[new.effect]\nfog = \"fog.txt\"", "must name a .wgsl file");
        says("[new.effect]\nfog = \"gone.wgsl\"", "not there");
        says("[motion]\nquick = { ms = 10, bounce = 1 }", "between -1 and 1");
        says("[motion]\nquick = { ms = 10, bounce = 0.2, curve = [0, 0, 1, 1] }", "not both");
        says("[motion]\nquick = { ms = 10, curve = [0, 0, 1] }", "four numbers");
        says("[motion]\nquick = { ms = 10, curve = [2, 0, 1, 1] }", "0 to 1");
        says("[new.color]\ntext = \"#ffffff\"", "already exists");
        says("[new.color]\nBrand = \"#ffffff\"", "a-z");
    }

    #[test]
    fn new_names_come_after_the_known_ones() {
        let t = over("[new.color]\nbrand = \"accent\"").unwrap();
        assert_eq!(t.color.len(), base().color.len() + 1);
        assert_eq!(paint(&t, "brand"), paint(&t, "accent"));
        assert!(base().same_names(&t).unwrap_err().contains("missing `brand`"));
        assert!(t.same_names(&base()).unwrap_err().contains("build again"));
        assert!(t.same_names(&t).is_ok());
    }
}
