use source::Fake;
use std::collections::BTreeMap;

source::data! {
    pub parts Data { settings: Settings, bar: BarLayout, ink: Ink, workspaces: Workspaces, tray: Vec<TrayItem>, github: Github, tailscale: Tailscale, weather: Weather, system: System, network: Network, audio: Audio, media: Media, lupa: Lupa, opencode: Harness }
    pub struct Settings {
        font_family: String, font_size: f32, icon_size: f32, surface: String, foreground: String, dim: String,
        spacing: f32, gaps_out: f32, bar_inset: f32, bar_padding: f32, bar_stat_spacing: f32, bar_hit_padding: f32, bar_floating: bool, bar_fullscreen_slide: bool, bar_fade_ms: f32, bar_slide_ms: f32,
        wallpaper_transition_ms: f32, workspace_spacing: f32, workspace_morph_ms: f32, figure_lobes: f32, figure_scallop: f32,
        tray_icon_size: f32, tray_icon_gap: f32, tray_group_size: f32, tray_chevron_boost: f32, tailscale_wave_ms: f32, power_demo: bool,
        icon_cpu: String, icon_memory: String, icon_chevron: String, icon_bell: String, icon_github: String, icon_app: String, icon_awake: String, icon_power_plug: String,
        icon_volume_low: String, icon_volume_mid: String, icon_volume_high: String,
        icon_wifi1: String, icon_wifi2: String, icon_wifi3: String, icon_wifi4: String, icon_wifi_off: String, icon_ethernet: String,
        weather_icon: String, weather_loading_icon: String,
    }
    pub struct BarLayout { position: String, center_anchor: String, left: Vec<Entry>, center: Vec<Entry>, right: Vec<Entry>, clock: String }
    pub struct Entry { id: String, size: f32 }
    pub struct Ink { bare: bool, verdicts: BTreeMap<String, String> }
    pub struct Workspaces { ids: Vec<usize>, focused_slot: i64, versions: Vec<usize>, fullscreen: Vec<String> }
    pub struct TrayItem { key: String, id: String, title: String, picture: String, has_menu: bool, item_is_menu: bool }
    pub struct Github { login: String }
    pub struct Tailscale { state: String, busy: bool }
    pub struct Weather { index: usize, slots: Vec<Sky> }
    pub struct Sky { code: i64, glyph: String }
    pub struct System { awake: Option<Awake>, battery: Option<Battery> }
    pub struct Awake { mode: String }
    pub struct Battery { present: bool, pct: f32, charging: bool, state: String, watts: f32 }
    pub struct Network { kind: String, connected: bool, bars: u8, has_wifi: bool }
    pub struct Audio { sink: i64, nodes: Vec<Sound> }
    pub struct Sound { id: i64, volume: f32, mute: bool }
    pub struct Media { wanted: bool }
    pub struct Lupa { bar: String, look: Look }
    pub struct Look { top: String, low: String, spot: String, dark: String, say: String, tinted: bool }
    pub struct Harness { state: String }
}

impl Data {
    pub fn settled(&self) -> bool { self.settings.icon_size > 0.0 }
    pub fn volume(&self) -> Option<&Sound> { self.audio.nodes.iter().find(|n| n.id == self.audio.sink) }
    pub fn battery(&self) -> Option<Battery> {
        let demo = || self.settings.power_demo.then(|| Battery { present: true, pct: 72.0, charging: false, state: "Discharging".into(), watts: 14.5 });
        self.system.battery.clone().filter(|b| b.present).or_else(demo)
    }
}

pub fn fake() -> Fake<Data> {
    let read = |d: &mut Data, name: &str, value| if let Some(Ok(set)) = <Data as source::Parts>::read(name, value) { set(d) };
    let all: source::Value = include_str!("fake.json").parse().expect("fake.json is JSON");
    let mut data = Data::default();
    for (name, value) in all.as_object().into_iter().flatten() { read(&mut data, name, value.clone()) }
    Fake::new(data).answer(|d, what, body| {
        match what {
            "workspaces" => d.workspaces.focused_slot = body["focus"].as_i64().ok_or("no workspace")?,
            "ink" => d.ink.bare = body["bare"] == true,
            "system" => d.system.awake = Some(Awake { mode: if d.system.awake.as_ref().is_some_and(|a| a.mode == "on") { "off" } else { "on" }.into() }),
            "tray" => {}
            _ => return Err(format!("nothing answers {what}")),
        }
        Ok(source::json!(null))
    })
}
