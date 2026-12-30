use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Right { Resources, Screen, Sound, Input, Hide, Clipboard, Terminal, ReadFiles, ChangeFiles, EndProcesses, Power, Lupa, Answer }

impl Right {
    pub const ALL: [Right; 13] = [Right::Resources, Right::Screen, Right::Sound, Right::Input, Right::Hide, Right::Clipboard, Right::Terminal, Right::ReadFiles, Right::ChangeFiles, Right::EndProcesses, Right::Power, Right::Lupa, Right::Answer];
    pub fn named(name: &str) -> Option<Right> { serde_json::from_value(name.into()).ok() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights(u16);

impl Rights {
    pub const fn none() -> Self { Rights(0) }
    pub const fn all() -> Self { Rights((1 << Right::ALL.len()) - 1) }
    pub const fn with(self, r: Right, on: bool) -> Self { let bit = 1 << r as u16; Rights(if on { self.0 | bit } else { self.0 & !bit }) }
    pub const fn has(self, r: Right) -> bool { self.0 & 1 << r as u16 != 0 }
    pub fn preset(self) -> &'static str { Preset::ALL.into_iter().find(|p| p.rights() == self).map_or("custom", Preset::name) }
}

impl Default for Rights { fn default() -> Self { Preset::View.rights() } }

impl Serialize for Rights {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.collect_seq(Right::ALL.into_iter().filter(|r| self.has(*r))) }
}

impl<'de> Deserialize<'de> for Rights {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> { Ok(Vec::<Right>::deserialize(d)?.into_iter().fold(Rights::none(), |all, r| all.with(r, true))) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset { Stats, View, Terminal, Full }

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Stats, Preset::View, Preset::Terminal, Preset::Full];
    pub const fn name(self) -> &'static str { match self { Preset::Stats => "stats", Preset::View => "view", Preset::Terminal => "terminal", Preset::Full => "full" } }
    pub fn named(name: &str) -> Option<Preset> { Self::ALL.into_iter().find(|p| p.name() == name) }
    pub const fn rights(self) -> Rights {
        let stats = Rights::none().with(Right::Resources, true);
        match self {
            Preset::Stats => stats,
            Preset::View => stats.with(Right::Screen, true).with(Right::Sound, true),
            Preset::Terminal => stats.with(Right::Terminal, true),
            Preset::Full => Rights::all(),
        }
    }
}
