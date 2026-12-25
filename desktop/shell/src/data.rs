use source::{Fake, Parts};
use std::collections::BTreeMap;

source::data! {
    pub parts Data { settings: Settings, screen: Edges, bar: BarLayout, ink: Ink, workspaces: Workspaces, tray: Vec<TrayItem>, github: Github, tailscale: Tailscale, weather: Weather, system: System, network: Network, audio: Audio, media: Media, windows: Windows, lupa: Lupa, opencode: Harness }
    pub struct Settings {
        font_family: String, font_size: f32, icon_size: f32, surface: String, foreground: String, dim: String,
        spacing: f32, gaps_out: f32, bar_inset: f32, bar_padding: f32, bar_stat_spacing: f32, bar_hit_padding: f32, bar_floating: bool, bar_fullscreen_slide: bool, bar_fade_ms: f32, bar_slide_ms: f32,
        wallpaper_transition_ms: f32, workspace_spacing: f32, workspace_morph_ms: f32, figure_lobes: f32, figure_scallop: f32,
        tray_icon_size: f32, tray_icon_gap: f32, tray_group_size: f32, tray_chevron_boost: f32, tailscale_wave_ms: f32, power_demo: bool,
        icon_cpu: String, icon_memory: String, icon_chevron: String, icon_bell: String, icon_github: String, icon_app: String, icon_awake: String, icon_power_plug: String,
        icon_volume_low: String, icon_volume_mid: String, icon_volume_high: String,
        icon_wifi1: String, icon_wifi2: String, icon_wifi3: String, icon_wifi4: String, icon_wifi_off: String, icon_ethernet: String,
        weather_icon: String, weather_loading_icon: String,
        surface_raised: String, gaps_in: f32, panel_padding: f32, row_height: f32, launcher_icon_size: f32,
        popup_fade_ms: f32, tooltip_gap: f32, tooltip_gap_right: f32, tooltip_hang: f32,
        cpu_tooltip_width: f32, cpu_dot_pitch: f32, cpu_graph_height: f32, cpu_bars_height: f32, cpu_idle: String, cpu_top_count: usize, cpu_overview_title: String, top_process_title: String, proc_row_height: f32,
        memory_tooltip_width: f32, memory_top_count: usize, memory_viz_height: f32, memory_separator: f32, memory_free: String, memory_swap: String,
        surface_hover: String, rule: String, toggle_hover: String, toggle_track: String, toggle_label_ink: String, toggle_faded: String, toggle_ms: f32, toggle_padding: f32, toggle_font_size: f32, toggle_height: Option<f32>, disabled_opacity: f32, row_inset: f32, popup_border_width: f32, popup_pos: String,
        step_bar_height: f32, step_bar_lens_pad: f32, step_bar_ms: f32, step_bar_gap: f32, step_bar_knob_width: f32, step_bar_dot: f32, step_bar_dot_gap: f32, step_bar_glyph_size: f32, step_bar_glyph_tick: f32, step_bar_glyph_shade: f32, step_bar_glyph_fill: f32,
        mixer_width: f32, mixer_channel_gap: f32, mixer_fader_thickness: f32, mixer_icon_size: f32, mixer_list_gap: f32, mixer_max_volume: f32, mixer_step_count: usize, mixer_step: f32, mixer_shift_step: f32, mixer_pending_ms: u64, volume_osd_ms: u64,
        media_tooltip_width: f32, media_art_height: f32, media_title_size: f32, media_row_gap: f32, media_line_gap: f32, media_button_glyph_size: f32, media_button_gap: f32, media_empty: String,
        power_tooltip_width: f32, power_flow_height: f32, power_governor_title: String, power_awake_off: String, power_awake_auto: String, power_awake_on: String,
        icon_output: String, icon_play: String, icon_pause: String, icon_prev: String, icon_next: String, icon_awake_off: String, icon_awake_auto: String, icon_awake_on: String,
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
    pub struct System { awake: Option<Awake>, battery: Option<Battery>, cpu: Cpu, memory: Memory, processes: Vec<Process>, by_mem: Vec<Process>, governor: String, governors: Vec<String> }
    pub struct Cpu { pct: f32, model: String, spec: String, cores: Vec<f32>, graph: Vec<f32>, lines: Vec<Line> }
    pub struct Memory { pct: f32, title: String, lines: Vec<Line>, parts: Vec<Share> }
    pub struct Line { label: String, text: String }
    pub struct Share { kind: String, share: f32 }
    pub struct Process { pid: i64, name: String, value_text: String, picture: String }
    pub struct Edges { border: Border, shadow: Shade }
    pub struct Border { colors: Vec<String>, width: f32, strip: Strip }
    pub struct Strip { color: String, width: f32 }
    pub struct Shade { enabled: bool, range: f32, color: String, offset_y: f32, alpha: f32 }
    pub struct Awake { mode: String }
    pub struct Battery { present: bool, pct: f32, charging: bool, state: String, watts: f32 }
    pub struct Network { kind: String, connected: bool, bars: u8, has_wifi: bool }
    pub struct Audio { sink: i64, tick: i64, nodes: Vec<Sound>, sinks: Vec<Sink>, streams: Vec<i64> }
    pub struct Sound { id: i64, name: String, description: String, icon: String, volume: f32, mute: bool, muted: bool, is_stream: bool, is_sink: bool, is_default: bool }
    pub struct Sink { id: i64 }
    pub struct Media { wanted: bool, known: bool, playing: bool, name: String, title: String, artist: String, album: String, picture: String, elapsed: String, total: String, percent: f32 }
    pub struct Windows { list: Vec<Window> }
    pub struct Window { address: String, focus: i64 }
    pub struct Lupa { bar: String, look: Look }
    pub struct Look { top: String, low: String, spot: String, dark: String, say: String, tinted: bool }
    pub struct Harness { state: String }
}

impl Data {
    pub fn settled(&self) -> bool { self.settings.icon_size > 0.0 }
    pub fn volume(&self) -> Option<&Sound> { self.audio.nodes.iter().find(|n| n.id == self.audio.sink) }
    pub fn window(&self) -> Option<&str> { self.windows.list.iter().find(|w| w.focus == 0).map(|w| w.address.as_str()) }
    pub fn battery(&self) -> Option<Battery> {
        let demo = || self.settings.power_demo.then(|| Battery { present: true, pct: 72.0, charging: false, state: "Discharging".into(), watts: 14.5 });
        self.system.battery.clone().filter(|b| b.present).or_else(demo)
    }
}

pub fn sample() -> Data {
    let all: source::Value = include_str!("fake.json").parse().expect("fake.json is JSON");
    let mut data = Data::default();
    for (name, value) in all.as_object().into_iter().flatten() { let _ = data.read(name, value.clone()); }
    data
}

pub fn fake() -> Fake<Data> {
    Fake::new(sample()).answer(|d, what, body| {
        match what {
            "workspaces" => d.workspaces.focused_slot = body["focus"].as_i64().ok_or("no workspace")?,
            "ink" => d.ink.bare = body["bare"] == true,
            "system" => d.system.awake = Some(Awake { mode: if d.system.awake.as_ref().is_some_and(|a| a.mode == "on") { "off" } else { "on" }.into() }),
            "tray" | "audio" | "media" => {}
            _ => return Err(format!("nothing answers {what}")),
        }
        Ok(source::json!(null))
    })
}
