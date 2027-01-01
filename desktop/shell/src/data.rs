use source::{Fake, Parts};
use std::collections::BTreeMap;

source::data! {
    pub parts Data { settings: Settings => complete, screen: Edges, bar: BarLayout, ink: Ink, workspaces: Workspaces, tray: Vec<TrayItem>, calendar: Calendar, github: Github, notifications: Notifications, tailscale: Tailscale, weather: Weather, system: System, network: Network, audio: Audio, media: Media, windows: Windows, wallpaper: Wallpaper, lockscreen: Lockscreen, remote: Afar, launcher: Launcher, lupa: Lupa, opencode: Harness, codex: Codex, subscriptions: Plans, agent_name = "agentName": String, gaze: Option<Gaze>, speech: Speech, screenshot: Screenshot, input: Pointing, plugins: Plugins }
    pub struct Wallpaper { plugin: Option<Scene> }
    pub struct Afar { sign: String, cover: String }
    pub struct Lockscreen { locked: bool, idle: bool, profile: Option<Profile> }
    pub struct Profile { lock: Backdrop, greeter: Backdrop, users: Vec<Person>, sessions: Vec<Session> }
    pub struct Backdrop { source: String, video: bool, #[serde(rename = "loop")] again: bool, still: f64, settle_ms: f64, curve: f64, first: String, rest: String, grid: String, live: bool }
    pub struct Session { name: String, exec: Vec<String> }
    pub struct Scene { id: String, state: String }
    pub struct BarLayout { position: String, center_anchor: String, left: Vec<Entry>, center: Vec<Entry>, right: Vec<Entry>, clock: String }
    pub struct Entry { id: String, size: f32 }
    pub struct Ink { bare: bool, verdicts: BTreeMap<String, String>, papers: Vec<Paper> }
    pub struct Paper { output: String, path: String, video: bool, #[serde(rename = "loop")] again: bool, still: f64, settle_ms: f64, curve: f64, volume: f32, fade: bool, paused: bool, rev: u64 }
    pub struct Workspaces { ids: Vec<usize>, focused_slot: i64, versions: Vec<usize>, fullscreen: Vec<String> }
    pub struct TrayItem { key: String, id: String, title: String, picture: String, has_menu: bool, item_is_menu: bool, menu: Vec<Pick> }
    pub struct Named { name: String, glyph: String }
    pub struct Pick { id: i64, text: String, icon: String, enabled: bool, visible: bool, is_separator: bool, check_state: i64, has_children: bool, children: Vec<Pick> }
    pub struct Github { login: String, avatar: String, total: i64, fetched: f64, updated: String, status: String, level_ink: Vec<String>, grid: Vec<source::Value> }
    pub struct Notifications { seq: i64, last: i64, list: Vec<Note> }
    pub struct Note { id: i64, app_name: String, kind: String, headline: String, body: String, message: Vec<Words>, picture: String, urgent: bool, timeout: u64, gone: bool, actions: Vec<Action> }
    pub struct Words { text: String, bold: bool, italic: bool, underline: bool }
    pub struct Action { key: String }
    pub struct Tailscale { state: String, busy: bool, service: String, tailnet: String, user: Person, peers: Vec<Peer> }
    pub struct Person { name: String, login: String, avatar: String, home: String }
    pub struct Peer { name: String, ip: String, online: bool, #[serde(rename = "self")] own: bool }
    pub struct Calendar { month: String, year: String, weekdays: Vec<String>, rows: Vec<Vec<Day>>, meters: Vec<Meter>, hour: f32, daylight: bool }
    pub struct Day { key: String, day: i64, outside: bool, today: bool, cursor: bool }
    pub struct Meter { icon: String, label: String, pct: f32 }
    pub struct Weather { index: usize, slots: Vec<Sky>, place_name: String, rows: Vec<Place> }
    pub struct Sky { code: i64, glyph: String, feels: String, wind: String, humidity: String, temp_value: String, temp_unit: String, days: Vec<Forecast> }
    pub struct Forecast { day: String, glyph: String, high: String, low: String, precip: String }
    pub struct Place { name: String, region: String, label: String, lat: f64, lon: f64 }
    pub struct Plugins { shell: Vec<Badge> }
    pub struct Badge { id: String, at: String, text: String }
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
    pub struct Battery { present: bool, pct: f32, state: String, watts: f32 }
    pub struct Network { kind: String, connected: bool, bars: u8, has_wifi: bool, radio: Option<bool>, down_text: String, up_text: String, graph: Waves, details: Vec<Detail>, dns: String, dns_pending: bool, dns_error: String, wifi_known: Vec<Wifi>, wifi_other: Vec<Wifi>, ethernet: Option<Adapter>, wifi_adapter: Option<Adapter>, wifi_bars: u8, wifi_pending: String, wifi_error: String, wifi_ask: String, speed: Speed }
    pub struct Waves { up: Vec<u8>, down: Vec<u8> }
    pub struct Detail { label: String, text: String }
    pub struct Wifi { ssid: String, bars: u8, locked: bool, in_use: bool }
    pub struct Adapter { connection: String, connected: bool, active: bool }
    pub struct Speed { stage: String, live: f32, down: f32, up: f32, text: String, down_text: String, up_text: String, ceiling: f32 }
    pub struct Audio { sink: i64, tick: i64, nodes: Vec<Sound>, sinks: Vec<Sink>, streams: Vec<i64> }
    pub struct Sound { id: i64, name: String, description: String, icon: String, volume: f32, mute: bool, muted: bool, is_stream: bool, is_sink: bool, is_default: bool }
    pub struct Sink { id: i64 }
    pub struct Media { wanted: bool, known: bool, playing: bool, name: String, title: String, artist: String, album: String, picture: String, elapsed: String, total: String, percent: f32 }
    pub struct Windows { list: Vec<Window>, empty: String }
    pub struct Window { id: String, name: String, picture: String, address: String, focus: i64 }
    pub struct Launcher { mode: String, page: String, empty: String, turn: i64, ghost: String, revealed: bool, recalls: bool, grid: bool, intent: Intent, heard: String, results: Vec<Row>, last_file: i64, clip: Clip, place: Option<Corner> }
    pub struct Intent { query: String, forced: String, group: String }
    pub struct Row { id: String, kind: String, name: String, glyph: String, complete: String, group: String, clip_id: String, pid: i64, detail: String, picture: String, stays: bool, active: bool, thumb: String, surface: String, foreground: String, accents: Vec<String> }
    pub struct Clip { id: String, pages: Vec<Page>, more: bool, path: String, caption: Vec<String> }
    pub struct Page { text: String, tail: String }
    pub struct Corner { x: f32, y: f32 }
    pub struct Lupa { bar: String, look: Look, state: String, busy: bool, level: f32, paused: bool, heard: String, face: String, line: String, draft: String, last: String, retry: bool, confirm: Option<Asked>, bubble: Option<Hint>, marks: Vec<Spot>, place: Option<Corner> }
    pub struct Asked { id: i64, text: String, want: String, r#box: Option<Spot>, placed: Vec<Choice>, loose: Vec<Choice> }
    pub struct Choice { label: String, bubble: Option<Spot> }
    pub struct Hint { text: String, guide: bool, r#box: Option<Spot>, target: Option<Spot>, to: Option<Spot> }
    pub struct Spot { x: f32, y: f32, w: f32, h: f32, side: String }
    pub struct Pointing { pointer: Option<Pointer> }
    pub struct Pointer { x: f32, y: f32, shape: String }
    pub struct Look { top: String, low: String, spot: String, dark: String, say: String, pill: String, ink: String, mark: String, tinted: bool }
    pub struct Harness { state: String, detail: String, usage_error: String, working: Vec<Job>, done: Vec<Job> }
    pub struct Job { id: String, title: String, icon: String, working: bool, question: bool, failed: bool }
    pub struct Codex { failure: String }
    pub struct Plans { plans: Vec<Plan>, rings: Vec<Ring> }
    pub struct Plan { title: String, icon: String, limits: Vec<Limit>, failure: String }
    pub struct Limit { title: String, percent: f32, left: String }
    pub struct Ring { title: String, icon: String, percent: f32 }
    pub struct Gaze { x: f32, y: f32 }
    pub struct Speech { phase: String, #[serde(rename = "for")] used: String, level: f32, captions: String, kept: String, failure: String }
    pub struct Screenshot { latest: Option<Shot>, after: String, thumb: Corners }
    pub struct Shot { path: String, width: f32, height: f32, monitor: String }
    pub struct Corners { ms: u64, corner: String, size: f32 }
}

#[derive(Clone, Debug, Default, PartialEq, source::serde::Deserialize, source::serde::Serialize)]
#[serde(crate = "source::serde", default, rename_all = "camelCase")]
pub struct Settings {
    pub font_family: String, pub font_size: f32, pub icon_size: f32, pub surface: String,
    pub foreground: String, pub dim: String, pub spacing: f32, pub gaps_out: f32,
    pub bar_inset: f32, pub bar_padding: f32, pub bar_stat_spacing: f32, pub bar_hit_padding: f32,
    pub bar_floating: bool, pub bar_fullscreen_slide: bool, pub bar_fade_ms: f32, pub bar_slide_ms: f32,
    pub wallpaper_transition_ms: f32, pub wallpaper_scene_tint: String, pub wallpaper_scene_bloom: f32, pub wallpaper_scene_glow: f32,
    pub workspace_spacing: f32, pub workspace_morph_ms: f32, pub figure_lobes: f32, pub figure_scallop: f32,
    pub tray_icon_size: f32, pub tray_icon_gap: f32, pub tray_group_size: f32, pub tray_chevron_boost: f32,
    pub tray_menu_width: f32, pub tray_menu_separator: f32, pub launcher_icon_active: String, pub power_actions: Vec<Named>,
    pub power_cell_size: f32, pub power_icon_size: f32, pub power_highlight_size: f32, pub power_label_size: f32,
    pub launcher_padding: f32, pub windows_label_gap: f32, pub wallpaper_scrim: f32, pub wallpaper_scrim_ms: f32,
    pub tailscale_wave_ms: f32, pub power_demo: bool, pub icon_cpu: String, pub icon_memory: String,
    pub icon_chevron: String, pub icon_bell: String, pub icon_github: String, pub icon_app: String,
    pub icon_awake: String, pub icon_power_plug: String, pub icon_volume_low: String, pub icon_volume_mid: String,
    pub icon_volume_high: String, pub icon_wifi1: String, pub icon_wifi2: String, pub icon_wifi3: String,
    pub icon_wifi4: String, pub icon_wifi_off: String, pub icon_ethernet: String, pub weather_icon: String,
    pub weather_loading_icon: String, pub surface_raised: String, pub gaps_in: f32, pub panel_padding: f32,
    pub row_height: f32, pub launcher_icon_size: f32, pub popup_fade_ms: f32, pub tooltip_gap: f32,
    pub tooltip_gap_right: f32, pub tooltip_hang: f32, pub cpu_tooltip_width: f32, pub cpu_dot_pitch: f32,
    pub cpu_graph_height: f32, pub cpu_bars_height: f32, pub cpu_idle: String, pub cpu_top_count: usize,
    pub cpu_overview_title: String, pub top_process_title: String, pub proc_row_height: f32, pub memory_tooltip_width: f32,
    pub memory_top_count: usize, pub memory_viz_height: f32, pub memory_separator: f32, pub memory_free: String,
    pub memory_swap: String, pub surface_hover: String, pub rule: String, pub toggle_hover: String,
    pub toggle_label_ink: String, pub toggle_faded: String, pub toggle_ms: f32, pub toggle_padding: f32,
    pub toggle_font_size: f32, pub toggle_height: Option<f32>, pub disabled_opacity: f32, pub row_inset: f32,
    pub popup_border_width: f32, pub popup_pos: String, pub step_bar_height: f32, pub step_bar_lens_pad: f32,
    pub step_bar_ms: f32, pub step_bar_gap: f32, pub step_bar_knob_width: f32, pub step_bar_dot: f32,
    pub step_bar_dot_gap: f32, pub step_bar_glyph_size: f32, pub step_bar_glyph_tick: f32, pub step_bar_glyph_shade: f32,
    pub step_bar_glyph_fill: f32, pub mixer_width: f32, pub mixer_channel_gap: f32, pub mixer_fader_thickness: f32,
    pub mixer_icon_size: f32, pub mixer_list_gap: f32, pub mixer_max_volume: f32, pub mixer_step_count: usize,
    pub mixer_step: f32, pub mixer_shift_step: f32, pub mixer_pending_ms: u64, pub volume_osd_ms: u64,
    pub media_tooltip_width: f32, pub media_art_height: f32, pub media_title_size: f32, pub media_row_gap: f32,
    pub media_line_gap: f32, pub media_button_glyph_size: f32, pub media_button_gap: f32, pub media_empty: String,
    pub power_tooltip_width: f32, pub power_flow_height: f32, pub power_governor_title: String, pub power_awake_off: String,
    pub power_awake_auto: String, pub power_awake_on: String, pub calendar_cell_width: f32, pub calendar_cell_height: f32,
    pub calendar_cursor_border: f32, pub calendar_month_size: f32, pub calendar_title_gap: f32, pub calendar_weekday_size: f32,
    pub calendar_day_size: f32, pub calendar_arrow_size: f32, pub calendar_arrow_gap: f32, pub calendar_gap: f32,
    pub calendar_meter_height: f32, pub calendar_meter_row: f32, pub calendar_meter_gap: f32, pub calendar_meter_label_size: f32,
    pub calendar_meter_value_size: f32, pub calendar_meter_label_width: f32, pub calendar_meter_value_width: f32, pub calendar_dial_size: f32,
    pub calendar_dial_ring_width: f32, pub calendar_dial_glyph_size: f32, pub calendar_dial_moon_lift: f32, pub calendar_dial_night: String,
    pub calendar_dial_red: String, pub calendar_dial_orange: String, pub calendar_dial_yellow: String, pub calendar_dial_cream: String,
    pub calendar_dial_noon: String, pub calendar_dial_day: String, pub icon_sun: String, pub icon_moon: String,
    pub muted: String, pub selection: String, pub selection_text: String, pub app_caption_size: f32,
    pub weather_card_width: f32, pub weather_card_gap: f32, pub weather_card_header_gap: f32, pub weather_hero_glyph_size: f32,
    pub weather_hero_temp_size: f32, pub weather_hero_unit_size: f32, pub weather_hero_unit_top: f32, pub weather_hero_label_size: f32,
    pub weather_hero_value_size: f32, pub weather_day_glyph_size: f32, pub weather_day_label_size: f32, pub weather_day_temp_size: f32,
    pub weather_day_gap: f32, pub weather_place_size: f32, pub weather_icon_left: String, pub weather_icon_right: String,
    pub weather_icon_add: String, pub red: String, pub hints: bool, pub popup_slide_ms: f32,
    pub app_title_size: f32, pub icon_up: String, pub icon_down: String, pub icon_right: String,
    pub notify_scale: f32, pub notify_width: f32, pub notify_padding: f32, pub notify_row_height: f32,
    pub notify_row_padding: f32, pub notify_slot: f32, pub notify_slot_gap: f32, pub notify_bell_size: f32,
    pub notify_app_font_size: f32, pub notify_visible_rows: usize, pub notify_gone_opacity: f32, pub notify_empty: String,
    pub notify_timeout: u64, pub notify_dismiss_key: String, pub notify_clear_key: String, pub contrib_weeks: usize,
    pub contrib_cell: f32, pub contrib_gap: f32, pub contrib_tooltip_width: f32, pub contrib_avatar: f32,
    pub contrib_refresh_hint: String, pub contrib_fetch_hint: String, pub contrib_empty: String, pub tailscale_panel_width: f32,
    pub tailscale_avatar: f32, pub tailscale_online: String, pub tailscale_login_height: f32, pub confirm_ms: u64,
    pub icon_user: String, pub icon_eye: String, pub icon_eye_off: String, pub icon_monitor: String,
    pub network_title: String, pub network_graph_height: f32, pub network_graph_gap: f32, pub network_tooltip_width: f32,
    pub network_row_gap: f32, pub network_speed_cancel_key: String, pub network_speed_none: String, pub network_speed_unit: String,
    pub network_speed_testing_down: String, pub network_speed_testing_up: String, pub network_wired_nothing: String, pub network_password_hint: String,
    pub network_idle: String, pub network_dropdown_rows: f32, pub network_wifi_label: String, pub network_ethernet_label: String,
    pub network_wifi_idle: String, pub network_wifi_connecting: String, pub network_other_label: String, pub network_wifi_off: String,
    pub icon_lock: String, pub speed_gauge_size: f32, pub speed_ring_segs: f32, pub speed_ring_width: f32,
    pub speed_ring_gap: f32, pub speed_value_size: f32, pub speed_arrow_size: f32, pub speed_needle_base: f32,
    pub speed_needle_ms: f32, pub speed_needle_len: f32, pub speed_needle_width: f32, pub app_gap: f32,
    pub app_chip_height: f32, pub agent_panel_width: f32, pub agent_face_size: f32, pub agent_ring_size: f32,
    pub agent_ring_gap: f32, pub agent_ring_width: f32, pub agent_ring_alarm_percent: f32, pub agent_panel_title: String,
    pub agent_tasks_title: String, pub agent_plan_title: String, pub agent_done_title: String, pub agent_working_text: String,
    pub agent_blocked_text: String, pub agent_error_text: String, pub agent_idle_text: String, pub agent_icon_close: String,
    pub agent_icon_done: String, pub agent_icon_question: String, pub lupa_listening: String, pub lupa_thinking: String,
    pub lupa_done: String, pub lupa_controlling: String, pub icon_close: String, pub yellow: String,
    pub launcher_gap: f32, pub launcher_empty: String, pub launcher_copy_hint: String, pub launcher_hint_shade: f32,
    pub launcher_rows: usize, pub launcher_text_gap: f32, pub launcher_move: String, pub icon_return: String,
    pub launcher_spotlight_width: f32, pub launcher_spotlight_input_height: f32, pub launcher_spotlight_query_size: f32, pub launcher_spotlight_font_size: f32,
    pub launcher_spotlight_top: f32, pub launcher_grid_columns: usize, pub launcher_grid_rows: usize, pub launcher_grid_cell: f32,
    pub launcher_grid_cell_height: f32, pub launcher_grid_icon_size: f32, pub launcher_grid_label_size: f32, pub windows_grid_cell: f32,
    pub windows_row_margin: f32, pub windows_highlight_size: f32, pub windows_icon_size: f32, pub windows_title_size: f32,
    pub window_step_ms: u64, pub wallpaper_picker_width: f32, pub wallpaper_picker_padding: f32, pub wallpaper_preview_ratio: f32,
    pub wallpaper_ring_width: f32, pub wallpaper_mark_size: f32, pub wallpaper_backdrop_blur: f32, pub wallpaper_backdrop_dim: f32,
    pub lock_idle_seconds: u64, pub lock_hour_format: String, pub lock_minute_format: String, pub lock_meridiem_format: String,
    pub lock_weekday_format: String, pub lock_month_format: String, pub lock_clock_size: f32, pub lock_date_size: f32,
    pub lock_card_width: f32, pub lock_field_height: f32, pub lock_cell_size: f32, pub lock_menu_row_height: f32,
    pub lock_menu_text_size: f32, pub lock_fade_ms: u64, pub lock_handoff_ms: u64, pub lock_cooldown_ms: u64,
    pub lock_wrong_text: String, pub lock_pam_error: String, pub lock_unlock_hint: String, pub border_fallback_width: f32,
    pub border_fallback_color: String, pub surface_translucent: String, pub launcher_font_size: f32, pub icon_reboot: String,
    pub icon_power_off: String, pub lupa_face_size: f32, pub lupa_tucked_size: f32, pub lupa_pill_height: f32,
    pub lupa_text_size: f32, pub lupa_field_width: f32, pub lupa_bubble_height: f32, pub lupa_shadow_opacity: f32,
    pub lupa_shadow_blur: f32, pub lupa_shadow_y: f32, pub lupa_soft_opacity: f32, pub lupa_gaze: f32,
    pub lupa_pop_ms: u64, pub lupa_mark_radius: f32, pub lupa_mark_gap: f32, pub lupa_mark_width: f32,
    pub lupa_stroke_width: f32, pub lupa_stroke_opacity: f32, pub lupa_stroke_ms: u64, pub lupa_width: f32,
    pub lupa_bubble_ms: u64, pub lupa_cursor_size: f32, pub lupa_cursor_hotspot: f32, pub lupa_cursor_ms: u64,
    pub lupa_trail_count: usize, pub lupa_trail_width: f32, pub lupa_trail_opacity: f32, pub text_pill_small_text_size: f32,
    pub text_pill_small_padding_x: f32, pub text_pill_small_padding_y: f32, pub text_pill_small_radius: f32, pub text_pill_shadow_blur: f32,
    pub text_pill_shadow_opacity: f32, pub text_pill_shadow_y: f32, pub lupa_move: String, pub lupa_prompt: String,
    pub lupa_paused: String, pub lupa_working: String, pub lupa_waiting: String, pub lupa_failed: String,
    pub lupa_type: String, pub lupa_retry: String, pub lupa_more: String, pub lupa_listen: String,
    pub lupa_pause: String, pub lupa_resume: String, pub lupa_stop: String, pub lupa_send: String,
    pub lupa_yes: String, pub lupa_no: String, pub lupa_name: String, pub lupa_cursor_variant: String,
    pub icon_more: String, pub speech_dictating: String, pub speech_captions: String, pub speech_reading: String,
    pub speech_insert: String, pub speech_dismiss: String, pub icon_input: String, pub liquid_in_ms: u64,
    pub liquid_out_ms: u64, pub liquid_slope: f32, pub liquid_icon_box: f32, pub liquid_radius: f32,
    pub speech_width: f32, pub icon_output: String, pub icon_play: String, pub icon_pause: String,
    pub icon_prev: String, pub icon_next: String, pub icon_awake_off: String, pub icon_awake_auto: String,
    pub icon_awake_on: String,
}

impl source::Sample for Settings { fn sample() -> Self { crate::defaults::settings() } }

impl Data {
    pub fn state(&self) -> &str { if self.lupa.bar.is_empty() { &self.opencode.state } else { &self.lupa.bar } }
    pub fn settled(&self) -> bool { self.settings.icon_size > 0.0 }
    pub fn volume(&self) -> Option<&Sound> { self.audio.nodes.iter().find(|n| n.id == self.audio.sink) }
    pub fn window(&self) -> Option<&str> { self.windows.list.iter().find(|w| w.focus == 0).map(|w| w.address.as_str()) }
    pub fn battery(&self) -> Option<Battery> {
        let demo = || self.settings.power_demo.then(|| Battery { present: true, pct: 72.0, state: "Discharging".into(), watts: 14.5 });
        self.system.battery.clone().filter(|b| b.present).or_else(demo)
    }
}

fn complete(mut settings: source::Value) -> source::Value {
    let source::Value::Object(all) = source::serde_json::to_value(crate::defaults::settings()).expect("settings encode") else { return settings };
    if let Some(own) = settings.as_object_mut() {
        for (name, value) in all { own.entry(name).or_insert(value); }
    }
    settings
}

fn entry(id: &str) -> Entry { Entry { id: id.into(), size: 0.0 } }

pub fn sample() -> Data {
    let mut data = Data { settings: crate::defaults::settings(), ..Data::default() };
    data.bar = BarLayout {
        position: "top".into(),
        center_anchor: "clock".into(),
        left: vec![entry("workspaces")],
        center: vec![entry("notify"), entry("clock"), entry("weather")],
        right: vec![entry("tray"), entry("agent"), entry("caffeine"), entry("media"), entry("network"), entry("tailscale"), entry("volume"), entry("cpu"), entry("memory")],
        clock: "Fri Dec 25 9:41 AM".into(),
    };
    data.lockscreen.profile = Some(Profile {
        users: vec![
            Person { name: "user".into(), home: "/home/user".into(), ..Person::default() },
            Person { name: "guest".into(), home: "/home/guest".into(), ..Person::default() },
        ],
        sessions: vec![Session { name: "Plasma".into(), exec: vec!["startplasma-wayland".into()] }],
        ..Profile::default()
    });
    data
}

pub fn read(all: &source::Value) -> Data {
    let mut data = Data::default();
    for (name, value) in all.as_object().into_iter().flatten() { let _ = data.read(name, value.clone()); }
    data
}

pub fn session_data() -> Data {
    let mut data = sample();
    let pick = |id, text: &str| Pick { id, text: text.into(), enabled: true, visible: true, ..Pick::default() };
    data.tray = [("chat", "Chat", "openai"), ("cloud", "Cloud", "vercel"), ("games", "Games", "x")].map(|(key, title, picture)| TrayItem {
        key: key.into(), id: key.into(), title: title.into(), picture: format!("desktop/shell/assets/providers/{picture}.svg"), has_menu: true, item_is_menu: false,
        menu: vec![pick(1, "Open"), Pick { check_state: 1, ..pick(2, "Start with the desktop") }, pick(3, "Quit")],
    }).into();
    for (w, picture) in data.windows.list.iter_mut().zip(["cursor", "opencode", "google"]) { w.picture = format!("desktop/shell/assets/providers/{picture}.svg") }
    data
}

pub fn fake() -> Fake<Data> { Fake::new(sample()) }
