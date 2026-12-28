use source::{Fake, Parts};
use std::collections::BTreeMap;

source::data! {
    pub parts Data { settings: Settings => complete, screen: Edges, bar: BarLayout, ink: Ink, workspaces: Workspaces, tray: Vec<TrayItem>, calendar: Calendar, github: Github, notifications: Notifications, tailscale: Tailscale, weather: Weather, system: System, network: Network, audio: Audio, media: Media, windows: Windows, wallpaper: Wallpaper, lockscreen: Lockscreen, remote: Afar, launcher: Launcher, lupa: Lupa, opencode: Harness, codex: Codex, subscriptions: Plans, agent_name = "agentName": String, gaze: Option<Gaze>, speech: Speech, screenshot: Screenshot, input: Pointing, plugins: Plugins }
    pub struct Settings {
        font_family: String, font_size: f32, icon_size: f32, surface: String, foreground: String, dim: String,
        spacing: f32, gaps_out: f32, bar_inset: f32, bar_padding: f32, bar_stat_spacing: f32, bar_hit_padding: f32, bar_floating: bool, bar_fullscreen_slide: bool, bar_fade_ms: f32, bar_slide_ms: f32,
        wallpaper_transition_ms: f32, wallpaper_scene_tint: String, wallpaper_scene_bloom: f32, wallpaper_scene_glow: f32, workspace_spacing: f32, workspace_morph_ms: f32, figure_lobes: f32, figure_scallop: f32,
        tray_icon_size: f32, tray_icon_gap: f32, tray_group_size: f32, tray_chevron_boost: f32, tray_menu_width: f32, tray_menu_separator: f32, launcher_icon_active: String, power_actions: Vec<Named>, power_cell_size: f32, power_icon_size: f32, power_highlight_size: f32, power_label_size: f32, launcher_padding: f32, windows_label_gap: f32, wallpaper_scrim: f32, wallpaper_scrim_ms: f32, tailscale_wave_ms: f32, power_demo: bool,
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
        calendar_cell_width: f32, calendar_cell_height: f32, calendar_cursor_border: f32, calendar_month_size: f32, calendar_title_gap: f32, calendar_weekday_size: f32, calendar_day_size: f32, calendar_arrow_size: f32, calendar_arrow_gap: f32, calendar_gap: f32, calendar_base: String,
        calendar_meter_height: f32, calendar_meter_row: f32, calendar_meter_gap: f32, calendar_meter_label_size: f32, calendar_meter_value_size: f32, calendar_meter_label_width: f32, calendar_meter_value_width: f32,
        calendar_dial_size: f32, calendar_dial_ring_width: f32, calendar_dial_glyph_size: f32, calendar_dial_moon_lift: f32, calendar_dial_night: String, calendar_dial_red: String, calendar_dial_orange: String, calendar_dial_yellow: String, calendar_dial_cream: String, calendar_dial_noon: String, calendar_dial_day: String,
        icon_sun: String, icon_moon: String, muted: String, selection: String, selection_text: String, app_caption_size: f32,
        weather_card_width: f32, weather_card_gap: f32, weather_card_header_gap: f32, weather_hero_glyph_size: f32, weather_hero_temp_size: f32, weather_hero_unit_size: f32, weather_hero_unit_top: f32, weather_hero_label_size: f32, weather_hero_value_size: f32,
        weather_day_glyph_size: f32, weather_day_label_size: f32, weather_day_temp_size: f32, weather_day_gap: f32, weather_place_size: f32, weather_icon_left: String, weather_icon_right: String, weather_icon_add: String,
        red: String, hints: bool, popup_slide_ms: f32, app_title_size: f32, icon_up: String, icon_down: String, icon_right: String,
        notify_scale: f32, notify_width: f32, notify_padding: f32, notify_row_height: f32, notify_row_padding: f32, notify_slot: f32, notify_slot_gap: f32, notify_bell_size: f32, notify_app_font_size: f32, notify_visible_rows: usize, notify_gone_opacity: f32, notify_empty: String, notify_timeout: u64, notify_dismiss_key: String, notify_clear_key: String,
        contrib_weeks: usize, contrib_cell: f32, contrib_gap: f32, contrib_tooltip_width: f32, contrib_avatar: f32, contrib_refresh_hint: String, contrib_fetch_hint: String, contrib_empty: String,
        tailscale_panel_width: f32, tailscale_avatar: f32, tailscale_online: String, tailscale_login_height: f32, confirm_ms: u64, icon_user: String, icon_eye: String, icon_eye_off: String, icon_monitor: String,
        network_title: String, network_graph_height: f32, network_graph_gap: f32, network_tooltip_width: f32, network_row_gap: f32, network_speed_cancel_key: String, network_speed_none: String, network_speed_unit: String, network_speed_testing_down: String, network_speed_testing_up: String, network_wired_nothing: String, network_password_hint: String, network_idle: String, network_dropdown_rows: f32, network_wifi_label: String, network_ethernet_label: String, network_wifi_idle: String, network_wifi_connecting: String, network_other_label: String, network_wifi_off: String, icon_lock: String,
        speed_gauge_size: f32, speed_ring_segs: f32, speed_ring_width: f32, speed_ring_gap: f32, speed_value_size: f32, speed_arrow_size: f32, speed_needle_base: f32, speed_needle_ms: f32, speed_needle_len: f32, speed_needle_width: f32, app_gap: f32, app_chip_height: f32,
        agent_panel_width: f32, agent_face_size: f32, agent_ring_size: f32, agent_ring_gap: f32, agent_ring_width: f32, agent_ring_alarm_percent: f32, agent_panel_title: String, agent_tasks_title: String, agent_plan_title: String, agent_done_title: String, agent_working_text: String, agent_blocked_text: String, agent_error_text: String, agent_idle_text: String, agent_icon_close: String, agent_icon_done: String, agent_icon_question: String,
        lupa_listening: String, lupa_thinking: String, lupa_done: String, lupa_controlling: String, icon_close: String, yellow: String,
        launcher_gap: f32, launcher_empty: String, launcher_copy_hint: String, launcher_hint_shade: f32, launcher_rows: usize, launcher_text_gap: f32, launcher_move: String, icon_return: String,
        launcher_spotlight_width: f32, launcher_spotlight_input_height: f32, launcher_spotlight_query_size: f32, launcher_spotlight_font_size: f32, launcher_spotlight_top: f32,
        launcher_grid_columns: usize, launcher_grid_rows: usize, launcher_grid_cell: f32, launcher_grid_cell_height: f32, launcher_grid_icon_size: f32, launcher_grid_label_size: f32,
        windows_grid_cell: f32, windows_row_margin: f32, windows_highlight_size: f32, windows_icon_size: f32, windows_title_size: f32, window_step_ms: u64,
        wallpaper_picker_width: f32, wallpaper_picker_padding: f32, wallpaper_preview_ratio: f32, wallpaper_ring_width: f32, wallpaper_mark_size: f32, wallpaper_backdrop_blur: f32, wallpaper_backdrop_dim: f32,
        lock_idle_seconds: u64, lock_hour_format: String, lock_minute_format: String, lock_meridiem_format: String, lock_weekday_format: String, lock_month_format: String, lock_clock_size: f32, lock_date_size: f32, lock_card_width: f32, lock_field_height: f32, lock_cell_size: f32, lock_menu_row_height: f32, lock_menu_text_size: f32,
        lock_fade_ms: u64, lock_handoff_ms: u64, lock_cooldown_ms: u64, lock_wrong_text: String, lock_pam_error: String, lock_unlock_hint: String, border_fallback_width: f32, border_fallback_color: String, surface_translucent: String, launcher_font_size: f32, icon_reboot: String, icon_power_off: String,
        lupa_face_size: f32, lupa_tucked_size: f32, lupa_pill_height: f32, lupa_text_size: f32, lupa_field_width: f32, lupa_bubble_height: f32, lupa_shadow_opacity: f32, lupa_shadow_blur: f32, lupa_shadow_y: f32, lupa_soft_opacity: f32, lupa_gaze: f32, lupa_pop_ms: u64, lupa_mark_radius: f32, lupa_mark_gap: f32, lupa_mark_width: f32, lupa_stroke_width: f32, lupa_stroke_opacity: f32, lupa_stroke_ms: u64, lupa_width: f32, lupa_bubble_ms: u64, lupa_cursor_size: f32, lupa_cursor_hotspot: f32, lupa_cursor_ms: u64, lupa_trail_count: usize, lupa_trail_width: f32, lupa_trail_opacity: f32, text_pill_small_text_size: f32, text_pill_small_padding_x: f32, text_pill_small_padding_y: f32, text_pill_small_radius: f32, text_pill_shadow_blur: f32, text_pill_shadow_opacity: f32, text_pill_shadow_y: f32, lupa_move: String, lupa_prompt: String, lupa_paused: String, lupa_working: String, lupa_waiting: String, lupa_failed: String, lupa_type: String, lupa_retry: String, lupa_more: String, lupa_listen: String, lupa_pause: String, lupa_resume: String, lupa_stop: String, lupa_send: String, lupa_yes: String, lupa_no: String, lupa_name: String, lupa_cursor_variant: String, icon_more: String,
        speech_dictating: String, speech_captions: String, speech_reading: String, speech_insert: String, speech_dismiss: String, icon_input: String, liquid_in_ms: u64, liquid_out_ms: u64, liquid_slope: f32, liquid_icon_box: f32, liquid_radius: f32, speech_width: f32,
        icon_output: String, icon_play: String, icon_pause: String, icon_prev: String, icon_next: String, icon_awake_off: String, icon_awake_auto: String, icon_awake_on: String,
    }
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
    pub struct Battery { present: bool, pct: f32, charging: bool, state: String, watts: f32 }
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

impl Data {
    pub fn state(&self) -> &str { if self.lupa.bar.is_empty() { &self.opencode.state } else { &self.lupa.bar } }
    pub fn settled(&self) -> bool { self.settings.icon_size > 0.0 }
    pub fn volume(&self) -> Option<&Sound> { self.audio.nodes.iter().find(|n| n.id == self.audio.sink) }
    pub fn window(&self) -> Option<&str> { self.windows.list.iter().find(|w| w.focus == 0).map(|w| w.address.as_str()) }
    pub fn battery(&self) -> Option<Battery> {
        let demo = || self.settings.power_demo.then(|| Battery { present: true, pct: 72.0, charging: false, state: "Discharging".into(), watts: 14.5 });
        self.system.battery.clone().filter(|b| b.present).or_else(demo)
    }
}

pub fn whole() -> source::Value { include_str!("fake.json").parse().expect("fake.json is JSON") }

fn complete(mut settings: source::Value) -> source::Value {
    if let (Some(own), source::Value::Object(all)) = (settings.as_object_mut(), whole()["settings"].take()) {
        for (name, value) in all { own.entry(name).or_insert(value); }
    }
    settings
}

pub fn sample() -> Data { read(&whole()) }

pub fn read(all: &source::Value) -> Data {
    let mut data = Data::default();
    for (name, value) in all.as_object().into_iter().flatten() { let _ = data.read(name, value.clone()); }
    data
}

pub const SESSION: &[&str] = &["screen", "tray", "audio", "media", "notifications", "tailscale", "windows", "opencode"];

pub fn session() -> Fake<Data> { answers(session_data()) }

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

pub fn fake() -> Fake<Data> { answers(sample()) }

fn answers(data: Data) -> Fake<Data> {
    Fake::new(data).answer(|d, what, body| {
        match what {
            "workspaces" => d.workspaces.focused_slot = body["focus"].as_i64().ok_or("no workspace")?,
            "ink" => d.ink.bare = body["bare"] == true,
            "system" => d.system.awake = Some(Awake { mode: if d.system.awake.as_ref().is_some_and(|a| a.mode == "on") { "off" } else { "on" }.into() }),
            "launcher" => {
                let now = &mut d.launcher;
                if let Some(turn) = body["turn"].as_i64() { now.turn = turn }
                if let Some(typed) = body["typed"].as_str() { now.intent.query = typed.into() }
            }
            "audio" => {
                let (volume, mute, own) = (&body["volume"], &body["mute"], body["default"]["id"].as_i64());
                for n in &mut d.audio.nodes {
                    if volume["id"] == n.id { n.volume = volume["level"].as_f64().ok_or("no level")? as f32 }
                    if mute["id"] == n.id { n.mute = mute["muted"] == true; n.muted = n.mute }
                    if own.is_some() && n.is_sink { n.is_default = own == Some(n.id) }
                }
                if let Some(id) = own { d.audio.sink = id }
            }
            "media" => match body.as_str() {
                Some("playPause") => d.media.playing = !d.media.playing,
                Some(_) => d.media.title = if d.media.title == "A song" { "Another song" } else { "A song" }.into(),
                None => {}
            },
            "notifications" => {
                if body["dismissAll"] == true { d.notifications.list.clear() }
                if let Some(id) = body["dismiss"].as_i64() { d.notifications.list.retain(|n| n.id != id) }
            }
            "tailscale" => if body["down"] == true { d.tailscale.state = "stopped".into() } else if body["up"] == true { d.tailscale.state = "running".into() },
            "" | "speech" | "tray" | "lockscreen" | "remote" | "screenshot" | "lupa" | "apps" | "opencode" | "windows" => {}
            _ => return Err(format!("nothing answers {what}")),
        }
        Ok(source::json!(null))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use source::{Live, Source, json};
    use std::{sync::mpsc::channel, time::Duration};

    #[test]
    fn the_simulated_session_answers() {
        let (tell, news) = channel();
        let link = Source::Fake(session()).open(move |u| { let _ = tell.send(u); });
        let mut live = Live::<Data>::default();
        let mut next = || { live.take(news.recv_timeout(Duration::from_secs(5)).expect("an update")); live.data.clone() };
        next();
        let first = next();
        assert_eq!(first.tray.len(), 3);
        link.command("audio", json!({ "volume": { "id": 48, "level": 0.25 } }));
        assert_eq!(next().audio.nodes[0].volume, 0.25);
        link.command("audio", json!({ "default": { "id": 57 } }));
        let now = next();
        assert_eq!((now.audio.sink, now.audio.nodes[0].is_default, now.audio.nodes[1].is_default), (57, false, true));
        link.command("media", "playPause");
        assert!(!next().media.playing);
        link.command("notifications", json!({ "dismiss": first.notifications.list[0].id }));
        assert_eq!(next().notifications.list, first.notifications.list[1..]);
        link.command("tailscale", json!({ "down": true }));
        assert_eq!(next().tailscale.state, "stopped");
    }
}
