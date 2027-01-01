use crate::data::{Data, Entry, Settings};
use std::fmt::Write;

const ADVANCE: f32 = 0.6;
const LINE: f32 = 1.252;
const TIGHT: f32 = 1.232;
const CAP: f32 = 0.698;
const LIFT: f32 = 3.0;
const FACE: f32 = 0.88;
const SIGN: f32 = 0.9375;
const SIGN_ROOM: f32 = 0.79;
const LOCK_SIDE: f32 = 4.0;
const SPREAD: f32 = 32.0;

fn breadth(d: &Data, e: &Entry) -> f32 {
    let icon = d.settings.icon_size;
    match e.id.as_str() {
        "agent" => icon / FACE,
        "tailscale" => icon,
        "power" if d.battery().is_some() => 20.0,
        "weather" => (icon + 4.0) * ADVANCE,
        "notify" | "github" | "cpu" | "memory" | "media" | "network" | "volume" | "power" | "caffeine" => icon * ADVANCE,
        _ => 0.0,
    }
}

pub fn step(font: f32) -> f32 { font * ADVANCE }

fn tight(font: f32) -> f32 { (font * TIGHT).ceil() }

pub fn tall(font: f32) -> f32 { (font * LINE).ceil() }

fn lines(high: f32, font: f32) -> f32 { if font > 0.0 { high / font } else { 1.0 } }

pub fn high(font: f32) -> f32 { (font * 0.8).ceil() + 1.0 }

pub fn launch_row(s: &Settings) -> f32 {
    let size = s.launcher_spotlight_font_size;
    ((size * 1.4).round() + 12.0).max((size * 1.2).round() + (size * 0.72 * 1.2).round() + 6.0)
}

macro_rules! plain {
    ($out:expr, $($name:literal = $val:expr),* $(,)?) => { $( let _ = writeln!($out, "{} = {}", $name, $val); )* };
}

macro_rules! quoted {
    ($out:expr, $($name:literal = $val:expr),* $(,)?) => { $( let _ = writeln!($out, "{} = \"{}\"", $name, $val); )* };
}

fn write_shadow(out: &mut String, name: &str, y: f32, blur: f32, color: &str) {
    let _ = writeln!(out, "{name} = {{ y = {y}, blur = {blur}, color = \"{color}\" }}");
}

fn write_text(out: &mut String, name: &str, size: f32, weight: f32, line: Option<f32>, tabular: bool) {
    let _ = write!(out, "{name} = {{ size = {size}, weight = {weight}");
    if let Some(line) = line { let _ = write!(out, ", line = {line}"); }
    if tabular { out.push_str(", tabular = true"); }
    out.push_str(" }\n");
}

fn write_motion(out: &mut String, name: &str, ms: impl std::fmt::Display, curve: Option<&str>) {
    match curve {
        Some(curve) => { let _ = writeln!(out, "{name} = {{ ms = {ms}, curve = {curve} }}"); },
        None => { let _ = writeln!(out, "{name} = {{ ms = {ms} }}"); },
    }
}

pub fn theme(d: &Data) -> String {
    let s = &d.settings;
    let bar = &d.bar;
    let slot = bar.left.iter().chain(&bar.center).chain(&bar.right).map(|e| breadth(d, e)).fold(0.0, f32::max).ceil();
    let digit = high(s.font_size);
    let line = s.icon_size.max(digit);
    let edge = if s.bar_floating { s.gaps_out } else { 0.0 };
    let thick = line + 2.0 * s.bar_inset;
    let wide = step(s.font_size) + 8.0;
    let font = source::json!(s.font_family);
    let inverse = turned(&s.foreground);
    let (frame, shade) = (&d.screen.border, &d.screen.shadow);
    let label = (s.font_size * LINE).ceil();
    let headline = (s.font_size * s.notify_scale).round();
    let (headline_high, note_line) = (tall(headline), tall(s.notify_app_font_size));
    let level = |i: usize| d.github.level_ink.get(i).unwrap_or(&s.contrib_empty);
    let pad = s.panel_padding + s.gaps_in;
    let around = 2.0 * (pad + frame.width + frame.strip.width);
    let pill = s.toggle_height.unwrap_or(s.row_height - 2.0 * s.row_inset);
    let scale = 2.0 * (s.step_bar_glyph_size + s.step_bar_lens_pad) + s.step_bar_dot_gap + s.step_bar_dot;
    let dial_over = (s.calendar_dial_glyph_size / 2.0 - s.calendar_dial_ring_width / 2.0).max(0.0).ceil();
    let dial_high = s.calendar_dial_size / 2.0 + s.calendar_dial_ring_width / 2.0 - 2.0;
    let place = tight(s.weather_place_size);
    let (stat_label, stat_value) = (tight(s.weather_hero_label_size), tight(s.weather_hero_value_size));
    let hero = tight(s.weather_hero_temp_size) + s.weather_hero_unit_top;
    let stats_high = place + s.weather_card_header_gap + stat_label + 3.0 + stat_value;
    let base = (hero + stats_high) / 2.0 - stat_value / 2.0 + s.weather_hero_value_size * CAP / 2.0;
    let hero_top = (2.0 * (base - s.weather_hero_temp_size * CAP / 2.0) - hero).max(0.0).round();
    let sign = s.weather_hero_glyph_size * SIGN;
    let stats = s.weather_card_width - s.weather_hero_glyph_size * SIGN_ROOM - 2.0 * s.weather_card_gap - step(s.weather_hero_temp_size) * 3.0 - step(s.weather_hero_unit_size) * 2.0;
    let edges = 2.0 * (frame.width + frame.strip.width);
    let (launch, launch_row) = (s.launcher_spotlight_font_size, launch_row(s));
    let (launch_icon, launch_small, launch_caption) = ((launch * 1.4).round(), (launch * 0.72).round(), (launch * 2.4).round());
    let launch_tile = ((s.launcher_rows as f32 * launch_row - launch_caption) * 0.82).round().max(1.0);
    let launch_side = (s.launcher_spotlight_width - edges - 2.0 * s.launcher_padding - s.launcher_gap) / 2.0;
    let mut out = String::new();
    out.push_str("[font]\n");
    plain!(out, "sans" = font, "mono" = font, "icon" = font);
    out.push_str("[radius]\n");
    plain!(out, "lupa-pill" = s.lupa_pill_height / 2.0, "lupa-talk" = s.lupa_bubble_height / 2.0, "lupa-key" = (s.lupa_bubble_height - 3.0 * s.gaps_in) / 2.0, "lupa-bar" = (s.lupa_mark_width + 1.0) / 2.0);
    plain!(out, "lupa-mark" = s.lupa_mark_radius, "lupa-name" = s.text_pill_small_radius, "liquid" = s.liquid_radius);
    out.push_str("[color]\n");
    quoted!(out, "lupa-pill" = tint(&d.lupa.look.pill, &s.foreground), "lupa-dark" = tint(&d.lupa.look.dark, &s.surface), "lupa-say" = tint(&d.lupa.look.say, &s.foreground));
    quoted!(out, "lupa-ink" = tint(&d.lupa.look.ink, &s.surface), "lupa-mark" = tint(&d.lupa.look.mark, &s.foreground), "glass" = qt(&s.surface_translucent, 1.0));
    quoted!(out, "lock-scrim" = format!("{} {}%", s.surface, (s.wallpaper_scrim * 100.0).round()), "lock-red" = s.red, "launch-hint" = darker(&s.muted, s.launcher_hint_shade));
    quoted!(out, "background" = s.surface, "surface" = s.surface, "text" = s.foreground);
    quoted!(out, "dim" = s.dim, "inverse" = inverse, "raised" = s.surface_raised);
    quoted!(out, "idle" = s.cpu_idle, "free" = s.memory_free, "swap" = s.memory_swap);
    quoted!(out, "hover" = s.surface_hover, "rule" = s.rule, "veil" = qt(&s.surface, s.wallpaper_scrim));
    quoted!(out, "picked" = s.toggle_hover, "faint" = blend(&s.foreground, &s.dim, 0.58), "well" = darker(&s.surface, s.step_bar_glyph_shade));
    quoted!(out, "pill-ink" = s.toggle_label_ink, "pill-faded" = s.toggle_faded, "night" = s.calendar_dial_night);
    quoted!(out, "dial-red" = s.calendar_dial_red, "dial-orange" = s.calendar_dial_orange, "dial-yellow" = s.calendar_dial_yellow);
    quoted!(out, "dial-cream" = s.calendar_dial_cream, "noon" = s.calendar_dial_noon, "dial-day" = s.calendar_dial_day);
    quoted!(out, "gone" = format!("{} 0.00%", s.foreground), "selection" = s.selection, "selected" = s.selection_text);
    quoted!(out, "muted" = s.muted, "urgent" = s.red, "track" = s.network_idle);
    quoted!(out, "online" = s.tailscale_online, "warn" = s.yellow, "level-0" = level(0));
    quoted!(out, "level-1" = level(1), "level-2" = level(2), "level-3" = level(3));
    quoted!(out, "level-4" = level(4), "frame-top" = qt(frame.colors.first().map_or("", |c| c), 1.0), "frame-bottom" = qt(frame.colors.last().map_or("", |c| c), 1.0));
    quoted!(out, "frame-edge" = qt(&frame.strip.color, 1.0));
    out.push_str("[alpha]\n");
    plain!(out, "lupa-soft" = s.lupa_soft_opacity, "lupa-stroke" = s.lupa_stroke_opacity, "lupa-trail" = s.lupa_trail_opacity, "tile" = s.wallpaper_backdrop_dim);
    plain!(out, "scene-bloom" = s.wallpaper_scene_bloom, "scene-glow" = s.wallpaper_scene_glow, "disabled" = s.disabled_opacity, "past" = s.notify_gone_opacity);
    out.push_str("[size]\n");
    plain!(out, "lupa-icon" = s.lupa_text_size, "lupa-line" = tall(s.lupa_text_size), "lupa-name" = tight(s.text_pill_small_text_size) + 2.0 * s.text_pill_small_padding_y, "lock-card" = s.lock_card_width);
    plain!(out, "lock-field" = s.lock_field_height, "lock-sign" = (s.launcher_font_size * 1.25).round(), "lock-eye" = s.icon_size, "lock-eye-box" = s.lock_field_height - 2.0 * s.gaps_in);
    plain!(out, "lock-dot" = (s.lock_field_height / 5.0).round(), "lock-high" = (s.lock_field_height / 2.0).round(), "lock-caret" = (s.lock_field_height / 20.0).round().max(1.0), "lock-date" = tall(s.lock_date_size));
    plain!(out, "lock-note" = tall(s.launcher_font_size), "lock-cell" = s.lock_cell_size, "lock-icon" = (s.lock_cell_size * s.power_icon_size / s.power_cell_size.max(1.0)).round(), "lock-lit" = (s.lock_cell_size * s.power_highlight_size / s.power_cell_size.max(1.0)).round());
    plain!(out, "lock-name" = tall(s.power_label_size), "lock-menu" = s.lock_menu_row_height, "lock-mark" = s.lock_menu_text_size, "lock-choice" = s.lock_card_width - 2.0 * s.lock_menu_row_height - s.lock_menu_text_size - s.launcher_gap);
    plain!(out, "launch" = s.launcher_spotlight_width - edges, "launch-wide" = s.wallpaper_picker_width + 2.0 * s.launcher_padding, "launch-grid" = s.launcher_grid_columns as f32 * s.launcher_grid_cell + 2.0 * s.launcher_padding, "launch-field" = s.launcher_spotlight_input_height);
    plain!(out, "launch-row" = launch_row, "launch-icon" = launch_icon, "launch-slot" = launch_icon + 4.0, "launch-enter" = (launch_icon * 0.75).round());
    plain!(out, "launch-alt" = if s.hints { (4.0 * step((launch * 0.8).round())).floor() } else { 0.0 }, "launch-face" = (s.launcher_spotlight_width * 0.36).round().clamp(120.0, 220.0), "launch-list" = s.launcher_spotlight_width - edges - s.launcher_padding - s.launcher_gap - launch_side, "launch-clip" = launch_side);
    plain!(out, "launch-tile" = (launch_tile * s.wallpaper_preview_ratio).round(), "launch-tile-high" = launch_tile, "launch-band" = (launch_tile * 0.42).round(), "launch-caption" = launch_caption);
    plain!(out, "launch-mark" = s.wallpaper_mark_size, "launch-mark-box" = s.wallpaper_mark_size + 2.0 * s.launcher_gap, "launch-tick" = 2.0 * s.wallpaper_mark_size, "launch-chip" = (launch_row * 1.6).round());
    plain!(out, "launch-chip-high" = (launch_row * 0.64).round(), "launch-swatch" = (launch_row * 0.5).round(), "launch-least" = 8.0, "app-cell" = s.launcher_grid_cell);
    plain!(out, "app-cell-high" = s.launcher_grid_cell_height, "app-icon" = s.launcher_grid_icon_size, "app-sign" = (s.launcher_grid_icon_size * 0.75).round(), "app-label" = s.launcher_grid_cell - s.launcher_text_gap);
    plain!(out, "switch-cell" = s.windows_grid_cell, "switch-lit" = s.windows_highlight_size, "switch-icon" = s.windows_icon_size, "switch-name" = (s.windows_title_size * 1.35).ceil());
    plain!(out, "bar" = thick + edge, "icon" = s.icon_size, "line" = line, "slot" = slot);
    plain!(out, "face" = (s.icon_size / FACE).ceil(), "digit" = digit, "sky" = s.icon_size + 4.0, "workspace" = wide.floor());
    plain!(out, "workspace-more" = wide.floor() + 1.0, "workspace-wide" = (wide + step(s.font_size)).floor(), "workspace-wide-more" = (wide + step(s.font_size)).floor() + 1.0, "figure-wide" = (wide + step(s.font_size) + 16.0).ceil());
    plain!(out, "figure-high" = line + 20.0, "tray" = s.tray_icon_size, "tray-group" = s.tray_group_size, "chevron" = s.icon_size + s.tray_chevron_boost);
    plain!(out, "menu" = s.tray_menu_width, "menu-line" = s.tray_menu_separator, "leave-cell" = s.power_cell_size, "leave-icon" = s.power_icon_size);
    plain!(out, "leave-lit" = s.power_highlight_size, "leave-name" = tight(s.power_label_size), "label" = label, "band" = s.row_height);
    plain!(out, "process" = s.proc_row_height, "app" = s.launcher_icon_size, "cpu" = s.cpu_tooltip_width + around, "graph" = s.cpu_graph_height + s.gaps_out + s.cpu_bars_height);
    plain!(out, "memory" = s.memory_tooltip_width + around, "parts" = s.memory_viz_height, "parts-gap" = s.memory_separator, "lead" = s.row_height - 2.0 * s.row_inset);
    plain!(out, "glyph" = s.font_size, "fader" = s.mixer_fader_thickness, "sound" = s.mixer_width + around, "sound-icon" = s.mixer_icon_size);
    plain!(out, "media" = s.media_tooltip_width + around, "art" = s.media_art_height, "art-icon" = (s.media_art_height * 0.2).round(), "title" = (s.media_title_size * LINE).ceil());
    plain!(out, "media-bar" = s.step_bar_height, "media-button" = s.media_button_glyph_size + 2.0 * s.gaps_in, "media-glyph" = s.media_button_glyph_size, "power" = s.power_tooltip_width + around);
    plain!(out, "river" = s.power_flow_height, "scale" = scale, "scale-all" = scale + 2.0 * s.step_bar_lens_pad, "letter" = s.step_bar_glyph_size);
    plain!(out, "awake" = label.max(pill) + 8.0, "awake-icon" = s.font_size + 2.0, "pill" = pill, "pill-knob" = pill - 2.0 * s.toggle_padding);
    plain!(out, "pill-glyph" = s.toggle_font_size, "calendar" = 7.0 * s.calendar_cell_width + around, "day" = s.calendar_cell_width, "day-high" = s.calendar_cell_height);
    plain!(out, "month" = (s.calendar_month_size * LINE).ceil(), "calendar-arrow" = s.calendar_arrow_size, "calendar-arrow-box" = s.calendar_arrow_size + 2.0 * s.gaps_in, "dial-high" = dial_high);
    plain!(out, "dial-tall" = dial_high + 3.0 + 2.0 * dial_over, "dial-room" = s.calendar_dial_size + 2.0 * dial_over, "dial-glyph" = s.calendar_dial_glyph_size, "meter" = s.calendar_meter_height);
    plain!(out, "meter-row" = s.calendar_meter_row, "meter-label" = s.calendar_meter_label_width, "meter-value" = s.calendar_meter_value_width, "weather" = s.weather_card_width + around);
    plain!(out, "place" = place, "place-glyph" = s.weather_place_size, "place-most" = (stats - 3.0 * place - 3.0 * s.weather_card_header_gap).max(place), "stats" = stats);
    plain!(out, "stat-label" = stat_label, "stat-value" = stat_value, "hero" = hero, "hero-left" = (sign + s.weather_card_gap).round());
    plain!(out, "hero-base" = base.round() - LIFT, "hero-glyph" = s.weather_hero_glyph_size, "hero-number" = hero - hero_top, "hero-unit" = (s.weather_hero_unit_size * LINE).floor());
    plain!(out, "forecast" = tight(s.weather_day_temp_size), "forecast-day" = tight(s.weather_day_label_size), "forecast-sign" = tight(s.weather_day_glyph_size), "forecast-glyph" = s.weather_day_glyph_size);
    plain!(out, "region" = s.weather_card_width * 0.4, "notes" = s.notify_width + 2.0 * (s.notify_padding + s.gaps_in + frame.width + frame.strip.width), "notes-room" = s.notify_visible_rows as f32 * s.notify_row_height, "note" = s.notify_row_height);
    plain!(out, "note-line" = note_line, "note-body" = headline_high + 2.0 + note_line, "note-icon" = s.notify_slot, "note-words" = s.notify_width - 2.0 * (s.notify_row_padding + s.notify_slot_gap) - s.notify_slot - step(headline));
    plain!(out, "note-more" = step(headline).ceil(), "note-arrow" = headline, "note-cut" = s.font_size + s.notify_padding, "headline" = headline_high);
    plain!(out, "bell" = s.notify_bell_size, "empty" = s.app_title_size, "github" = s.contrib_tooltip_width + around, "contrib" = s.contrib_cell);
    plain!(out, "contrib-step" = s.contrib_cell + s.contrib_gap, "avatar" = s.contrib_avatar, "avatar-sign" = (s.contrib_avatar * 0.6).round(), "caption" = tight(s.app_caption_size));
    plain!(out, "network" = s.network_tooltip_width + around, "net-list" = s.network_dropdown_rows * (s.row_height + s.network_row_gap) + 2.0 * s.row_inset, "waves" = s.network_graph_height, "gauge" = s.speed_gauge_size);
    plain!(out, "speed" = tight(s.speed_value_size), "unit-word" = tight(s.app_caption_size), "speed-arrow" = tall(s.speed_arrow_size), "chip" = s.app_chip_height);
    plain!(out, "spot" = label + 4.0, "tail" = s.tailscale_panel_width + around, "portrait" = s.tailscale_avatar, "portrait-sign" = (s.tailscale_avatar * 0.6).round());
    plain!(out, "login" = s.tailscale_login_height, "login-all" = s.tailscale_login_height + label + 1.5 * s.gaps_in, "peer" = s.step_bar_dot * 2.0, "own" = s.app_caption_size);
    plain!(out, "switch" = 2.0 * (pill - s.toggle_padding), "ip" = (15.0 * step(s.font_size)).ceil(), "mask" = (4.0 * step(s.font_size)).ceil(), "copied" = (6.0 * step(s.font_size)).ceil());
    plain!(out, "agent" = s.agent_panel_width + around, "agent-face" = s.agent_face_size, "agent-line" = s.font_size + 6.0, "agent-list" = 3.0 * (s.font_size + 8.0));
    plain!(out, "agent-sign" = 12.0, "agent-mark" = 15.0, "agent-close" = s.font_size + 2.0 * s.gaps_in, "agent-cross" = s.app_caption_size);
    plain!(out, "ring" = s.agent_ring_size, "ring-mark" = (s.agent_ring_size / 2.0).round(), "plan-mark" = 18.0, "limit-name" = 68.0);
    plain!(out, "limit-share" = 34.0, "limit-left" = 26.0, "tab-under" = 2.0 * s.popup_border_width, "hair" = 1.0);
    plain!(out, "speech" = s.speech_width, "liquid" = s.liquid_icon_box, "liquid-sign" = s.liquid_icon_box - 2.0 * s.gaps_in, "liquid-slope" = s.liquid_slope);
    out.push_str("[space]\n");
    plain!(out, "corner" = 4, "corner-x" = 24, "corner-y" = 20, "out" = s.gaps_out);
    plain!(out, "speech-far" = 2.0 * s.gaps_out, "liquid" = s.notify_padding + s.gaps_out, "lock-pad" = s.launcher_padding + frame.width + frame.strip.width, "lock-gap" = s.gaps_in);
    plain!(out, "lock-dial" = s.gaps_out, "lock-shake" = s.launcher_padding / 2.0, "lock-inset" = LOCK_SIDE, "launch-pad" = s.launcher_padding);
    plain!(out, "launch-gap" = s.launcher_gap, "launch-text" = s.launcher_text_gap, "launch-far" = 2.0 * s.launcher_padding, "launch-line" = 2.0);
    plain!(out, "app-top" = 2.0 * s.launcher_gap, "switch-gap" = s.windows_label_gap, "tile-pad" = s.wallpaper_picker_padding, "eye" = pad + s.gaps_in);
    plain!(out, "agent-face" = 12.0, "agent-tabs" = 10.0, "agent-work" = 8.0, "agent-title" = 4.0);
    plain!(out, "agent-gap" = 6.0, "agent-row" = 2.0, "agent-spin" = 5.0, "ring-gap" = s.agent_ring_gap);
    plain!(out, "limit-gap" = 8.0, "limit-far" = 10.0, "net-row" = s.network_row_gap, "rates" = s.network_graph_gap * 3.0);
    plain!(out, "chip" = s.app_gap, "notes" = s.gaps_in, "note-side" = s.notify_padding + s.notify_row_padding, "note-pad" = s.notify_row_padding);
    plain!(out, "note-gap" = s.notify_slot_gap, "note-top" = ((s.notify_row_height - s.notify_slot) / 2.0 - s.notify_row_padding).max(0.0), "contrib" = s.contrib_gap, "hint" = (s.app_caption_size * 0.4).round());
    plain!(out, "row-inset" = s.row_inset, "list-gap" = s.mixer_list_gap, "channel" = s.mixer_channel_gap, "step" = s.step_bar_gap);
    plain!(out, "media-row" = s.media_row_gap, "media-line" = s.media_line_gap, "media-buttons" = s.media_button_gap, "scale-over" = 2.0 * s.step_bar_lens_pad);
    plain!(out, "scale-pad" = s.step_bar_lens_pad, "pill-pad" = s.toggle_padding, "month-left" = ((s.calendar_cell_width - 3.0 * step(s.calendar_weekday_size)) / 2.0).round(), "month-gap" = s.calendar_title_gap);
    plain!(out, "arrow-gap" = s.calendar_arrow_gap, "calendar-reach" = s.calendar_arrow_size / 2.0, "card-gap" = s.calendar_gap, "meter-gap" = s.calendar_meter_gap);
    plain!(out, "dial-over" = dial_over, "dial-gap" = (s.calendar_gap - dial_over).max(0.0), "dial-side" = (pad - dial_over).max(0.0), "place-gap" = s.weather_card_header_gap);
    plain!(out, "hero-top" = hero_top, "forecast" = s.weather_day_gap, "bar-edge" = edge, "bar-inset" = s.bar_inset);
    plain!(out, "bar-side" = s.bar_inset + s.bar_padding, "bar-gap" = s.spacing, "stat-gap" = s.bar_stat_spacing, "reach" = s.bar_hit_padding);
    plain!(out, "workspace-gap" = s.workspace_spacing, "tray-gap" = s.tray_icon_gap, "menu-side" = s.gaps_out, "menu-left" = s.gaps_out + s.gaps_in);
    plain!(out, "menu-far" = 2.0 * s.app_gap - s.gaps_out - s.gaps_in, "menu-gap" = 2.0 * s.app_gap - s.gaps_out - 2.0 * s.gaps_in, "leave-pad" = s.launcher_padding, "leave-gap" = s.windows_label_gap);
    plain!(out, "away" = thick + edge, "hang" = s.tooltip_hang, "side-start" = s.tooltip_gap, "side-end" = s.tooltip_gap_right);
    plain!(out, "panel" = frame.width, "panel-pad" = pad, "panel-gap" = s.gaps_in * 1.5, "pair" = s.gaps_in * 2.0);
    out.push_str("[line]\n");
    plain!(out, "lupa-mark" = s.lupa_mark_width, "lupa-trail" = s.lupa_trail_width, "tile" = s.wallpaper_ring_width, "frame" = frame.width);
    plain!(out, "frame-edge" = frame.strip.width, "ring" = s.agent_ring_width, "art" = s.popup_border_width, "day" = s.calendar_cursor_border);
    out.push_str("[shadow]\n");
    write_shadow(&mut out, "lupa", s.lupa_shadow_y, s.lupa_shadow_blur * SPREAD, &qt(&s.surface, s.lupa_shadow_opacity));
    write_shadow(&mut out, "lupa-name", s.text_pill_shadow_y, s.text_pill_shadow_blur * SPREAD, &qt(&s.surface, s.text_pill_shadow_opacity));
    write_shadow(&mut out, "popup", shade.offset_y, if shade.enabled { shade.range * 2.0 / 3.0 } else { 0.0 }, &qt(&shade.color, if shade.enabled { shade.alpha } else { 0.0 }));
    out.push_str("[text]\n");
    write_text(&mut out, "lupa", s.lupa_text_size, 400.0, Some(lines(tall(s.lupa_text_size), s.lupa_text_size)), false);
    write_text(&mut out, "lupa-name", s.text_pill_small_text_size, 400.0, None, false);
    write_text(&mut out, "speech", s.font_size, 400.0, Some(lines(label, s.font_size)), false);
    write_text(&mut out, "speech-head", s.app_caption_size, 400.0, Some(lines(tight(s.app_caption_size), s.app_caption_size)), false);
    write_text(&mut out, "lock-clock", s.lock_clock_size, 500.0, None, true);
    write_text(&mut out, "lock-date", s.lock_date_size, 400.0, None, false);
    write_text(&mut out, "lock", s.launcher_font_size, 400.0, None, false);
    write_text(&mut out, "lock-menu", s.lock_menu_text_size, 400.0, None, false);
    write_text(&mut out, "launch", launch, 400.0, Some(lines(tall(launch), launch)), false);
    write_text(&mut out, "launch-query", s.launcher_spotlight_query_size, 400.0, Some(lines(tall(s.launcher_spotlight_query_size), s.launcher_spotlight_query_size)), false);
    write_text(&mut out, "launch-small", launch_small, 400.0, Some(lines(tall(launch_small), launch_small)), false);
    write_text(&mut out, "launch-hint", (launch * 0.8).round(), 400.0, None, false);
    write_text(&mut out, "launch-sign", launch_icon, 400.0, None, false);
    write_text(&mut out, "app", s.launcher_grid_label_size, 400.0, Some(lines(tall(s.launcher_grid_label_size), s.launcher_grid_label_size)), false);
    write_text(&mut out, "switch", s.windows_title_size, 400.0, None, false);
    write_text(&mut out, "value", s.font_size, 400.0, None, true);
    write_text(&mut out, "label", s.font_size, 400.0, None, false);
    write_text(&mut out, "title", s.media_title_size, 400.0, None, false);
    write_text(&mut out, "letters", s.step_bar_glyph_size, 400.0, None, false);
    write_text(&mut out, "month", s.calendar_month_size, 400.0, None, false);
    write_text(&mut out, "weekday", s.calendar_weekday_size, 400.0, None, false);
    write_text(&mut out, "day", s.calendar_day_size, 400.0, None, false);
    write_text(&mut out, "meter-label", s.calendar_meter_label_size, 400.0, None, false);
    write_text(&mut out, "meter-value", s.calendar_meter_value_size, 400.0, None, false);
    write_text(&mut out, "place", s.weather_place_size, 400.0, None, false);
    write_text(&mut out, "hero", s.weather_hero_temp_size, 400.0, None, false);
    write_text(&mut out, "hero-unit", s.weather_hero_unit_size, 400.0, None, false);
    write_text(&mut out, "stat-label", s.weather_hero_label_size, 400.0, None, false);
    write_text(&mut out, "stat-value", s.weather_hero_value_size, 400.0, None, false);
    write_text(&mut out, "forecast", s.weather_day_temp_size, 400.0, None, false);
    write_text(&mut out, "forecast-day", s.weather_day_label_size, 400.0, None, false);
    write_text(&mut out, "region", s.app_caption_size, 400.0, None, false);
    write_text(&mut out, "caption", s.app_caption_size, 400.0, None, false);
    write_text(&mut out, "leave", s.power_label_size, 400.0, None, false);
    write_text(&mut out, "speed", s.speed_value_size, 400.0, None, false);
    write_text(&mut out, "speed-arrow", s.speed_arrow_size, 400.0, None, false);
    write_text(&mut out, "note", s.notify_app_font_size, 400.0, Some(lines(note_line, s.notify_app_font_size)), false);
    write_text(&mut out, "headline", headline, 400.0, None, false);
    out.push_str("[motion]\n");
    write_motion(&mut out, "lupa-pop", s.lupa_pop_ms, Some("[0.34, 1.56, 0.64, 1]"));
    write_motion(&mut out, "lupa-fade", s.lupa_pop_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "lupa-hand", s.lupa_cursor_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "lupa-stroke", s.lupa_stroke_ms, Some("[0.45, 0, 0.55, 1]"));
    write_motion(&mut out, "glide", s.popup_slide_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "liquid-in", s.liquid_in_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "liquid-out", s.liquid_out_ms, Some("[0.32, 0, 0.67, 0]"));
    write_motion(&mut out, "lock", s.lock_fade_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "pop", s.toggle_ms, Some("[0.3333, 2.3333, 0.6667, 1]"));
    write_motion(&mut out, "pop-out", s.toggle_ms, Some("[0.3333, 0, 0.6667, -0.6667]"));
    write_motion(&mut out, "shake", (s.toggle_ms / 2.0).round(), Some("[0.37, 0, 0.63, 1]"));
    write_motion(&mut out, "blink", 500, None);
    write_motion(&mut out, "wall", s.wallpaper_transition_ms, Some("[0.0, 0.0, 1.0, 1.0]"));
    write_motion(&mut out, "turn", s.bar_slide_ms, Some("[0.455, 0.03, 0.515, 0.955]"));
    write_motion(&mut out, "popup", s.popup_fade_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "fade", s.bar_fade_ms, Some("[0.15, 0, 0.1, 1]"));
    write_motion(&mut out, "slide", s.bar_slide_ms, Some("[0.15, 0, 0.1, 1]"));
    write_motion(&mut out, "veil", s.wallpaper_scrim_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "ink", (s.wallpaper_transition_ms / 2.0).round(), Some("[0, 0, 1, 1]"));
    write_motion(&mut out, "morph", s.workspace_morph_ms, Some("[0.34, 1.56, 0.64, 1]"));
    write_motion(&mut out, "morph-out", (s.workspace_morph_ms / 3.0).round(), Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "settle", s.workspace_morph_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "wave", s.tailscale_wave_ms, None);
    write_motion(&mut out, "toggle", s.toggle_ms, Some("[0, 0, 1, 1]"));
    write_motion(&mut out, "half", (s.toggle_ms / 2.0).round(), Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "toast", s.popup_slide_ms, Some("[0.65, 0, 0.35, 1]"));
    write_motion(&mut out, "needle", s.speed_needle_ms, Some("[0.5, 1, 0.89, 1]"));
    write_motion(&mut out, "settle-on", s.toggle_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "step", s.step_bar_ms, Some("[0.33, 1, 0.68, 1]"));
    write_motion(&mut out, "letters", s.step_bar_glyph_tick, None);
    write_motion(&mut out, "spin", 90, None);
    out
}

pub fn rgb(hex: &str) -> Option<[u8; 3]> {
    let all = u32::from_str_radix(hex.strip_prefix('#').filter(|h| h.len() == 6)?, 16).ok()?.to_be_bytes();
    Some([all[1], all[2], all[3]])
}

fn qt(color: &str, share: f32) -> String {
    let (alpha, rgb) = match color.strip_prefix('#') { Some(h) if h.len() == 8 && h.is_ascii() => (u8::from_str_radix(&h[..2], 16).unwrap_or(255), format!("#{}", &h[2..])), _ => (255, color.to_string()) };
    format!("{} {:.2}%", if self::rgb(&rgb).is_some() { &rgb } else { "surface" }, f32::from(alpha) / 2.55 * share.clamp(0.0, 1.0))
}

fn tint(own: &str, other: &str) -> String { qt(if own.is_empty() { other } else { own }, 1.0) }

fn hex([r, g, b]: [u8; 3]) -> String { format!("#{r:02x}{g:02x}{b:02x}") }

fn blend(a: &str, b: &str, share: f32) -> String {
    let (a, b) = (rgb(a).unwrap_or([255; 3]), rgb(b).unwrap_or([63; 3]));
    hex([0, 1, 2].map(|i| (f32::from(a[i]) * (1.0 - share) + f32::from(b[i]) * share).round() as u8))
}

fn darker(ink: &str, by: f32) -> String { hex(rgb(ink).unwrap_or_default().map(|c| (f32::from(c) / by.max(1.0)).round() as u8)) }

fn turned(ink: &str) -> String { hex(rgb(ink).unwrap_or([255; 3]).map(|c| 255 - c)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_and_turned() {
        assert_eq!(rgb("#0a80ff"), Some([10, 128, 255]));
        assert_eq!((rgb("red"), rgb("#fff")), (None, None));
        assert_eq!((darker("#101010", 1.8).as_str(), blend("#ffffff", "#3f3f3f", 0.58).as_str()), ("#090909", "#909090"));
        assert_eq!(turned("#0a80ff"), "#f57f00");
        assert_eq!((qt("#eeffffff", 1.0), qt("#80102030", 0.5), qt("#102030", 1.0)), ("#ffffff 93.33%".into(), "#102030 25.10%".into(), "#102030 100.00%".into()));
    }
}
