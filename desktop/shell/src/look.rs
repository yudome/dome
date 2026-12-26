use crate::data::{Data, Entry, Settings};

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
    format!(r#"[font]
sans = {font}
mono = {font}
icon = {font}
[radius]
lupa-pill = {lupa_pill_round}
lupa-talk = {lupa_talk_round}
lupa-key = {lupa_key_round}
lupa-bar = {lupa_bar_round}
lupa-mark = {lupa_mark_round}
lupa-name = {lupa_name_round}
liquid = {liquid_round}
[color]
lupa-pill = "{lupa_pill}"
lupa-dark = "{lupa_dark}"
lupa-say = "{lupa_say}"
lupa-ink = "{lupa_ink}"
lupa-mark = "{lupa_mark}"
glass = "{glass}"
lock-scrim = "{surface} {scrim}%"
lock-red = "{urgent}"
launch-hint = "{launch_shade}"
background = "{surface}"
surface = "{surface}"
text = "{text}"
dim = "{dim}"
inverse = "{inverse}"
raised = "{raised}"
idle = "{idle}"
free = "{free}"
swap = "{swap}"
hover = "{hover}"
rule = "{rule}"
veil = "{veil}"
picked = "{picked}"
faint = "{faint}"
well = "{well}"
pill-ink = "{pill_ink}"
pill-faded = "{pill_faded}"
night = "{night}"
dial-red = "{dial_red}"
dial-orange = "{dial_orange}"
dial-yellow = "{dial_yellow}"
dial-cream = "{dial_cream}"
noon = "{noon}"
dial-day = "{dial_day}"
gone = "{text} 0.00%"
selection = "{selection}"
selected = "{selected}"
muted = "{muted}"
urgent = "{urgent}"
track = "{track}"
online = "{online}"
warn = "{warn}"
level-0 = "{level_0}"
level-1 = "{level_1}"
level-2 = "{level_2}"
level-3 = "{level_3}"
level-4 = "{level_4}"
frame-top = "{frame_top}"
frame-bottom = "{frame_bottom}"
frame-edge = "{strip}"
[alpha]
lupa-soft = {lupa_soft}
lupa-stroke = {lupa_stroke}
lupa-trail = {lupa_trail}
tile = {tile_dim}
scene-bloom = {scene_bloom}
scene-glow = {scene_glow}
disabled = {disabled}
past = {past}
[size]
lupa-icon = {lupa_size}
lupa-line = {lupa_line}
lupa-name = {lupa_name}
lock-card = {lock_card}
lock-field = {lock_field}
lock-sign = {lock_sign}
lock-eye = {lock_eye}
lock-eye-box = {lock_eye_box}
lock-dot = {lock_dot}
lock-high = {lock_high}
lock-caret = {lock_caret}
lock-date = {lock_date}
lock-note = {lock_note}
lock-cell = {lock_cell}
lock-icon = {lock_icon}
lock-lit = {lock_lit}
lock-name = {lock_name}
lock-menu = {lock_menu}
lock-mark = {lock_mark}
lock-choice = {lock_choice}
launch = {launch}
launch-wide = {launch_wide}
launch-grid = {launch_grid}
launch-field = {launch_field}
launch-row = {launch_row}
launch-icon = {launch_icon}
launch-slot = {launch_slot}
launch-enter = {launch_enter}
launch-alt = {launch_alt}
launch-face = {launch_face}
launch-list = {launch_list}
launch-clip = {launch_clip}
launch-tile = {launch_tile}
launch-tile-high = {launch_tile_high}
launch-band = {launch_band}
launch-caption = {launch_caption}
launch-mark = {launch_mark}
launch-mark-box = {launch_mark_box}
launch-tick = {launch_tick}
launch-chip = {launch_chip}
launch-chip-high = {launch_chip_high}
launch-swatch = {launch_swatch}
launch-least = {launch_least}
app-cell = {app_cell}
app-cell-high = {app_cell_high}
app-icon = {app_icon}
app-sign = {app_sign}
app-label = {app_label}
switch-cell = {switch_cell}
switch-lit = {switch_lit}
switch-icon = {switch_icon}
switch-name = {switch_name}
bar = {bar}
icon = {icon}
line = {line}
slot = {slot}
face = {face}
digit = {digit}
sky = {sky}
workspace = {one}
workspace-more = {one_more}
workspace-wide = {two}
workspace-wide-more = {two_more}
figure-wide = {figure_wide}
figure-high = {figure_high}
tray = {tray}
tray-group = {tray_group}
chevron = {chevron}
menu = {menu}
menu-line = {menu_line}
leave-cell = {leave_cell}
leave-icon = {leave_icon}
leave-lit = {leave_lit}
leave-name = {leave_name}
label = {label}
band = {band}
process = {process}
app = {app}
cpu = {cpu}
graph = {graph}
memory = {memory}
parts = {parts}
parts-gap = {parts_gap}
lead = {lead}
glyph = {size}
fader = {fader}
sound = {sound}
sound-icon = {sound_icon}
media = {media}
art = {art}
art-icon = {art_icon}
title = {title}
media-bar = {media_bar}
media-button = {media_button}
media-glyph = {media_glyph}
power = {power}
river = {river}
scale = {scale}
scale-all = {scale_all}
letter = {letter}
awake = {awake}
awake-icon = {awake_icon}
pill = {pill}
pill-knob = {pill_knob}
pill-glyph = {pill_glyph}
calendar = {calendar}
day = {day}
day-high = {day_high}
month = {month}
calendar-arrow = {calendar_arrow}
calendar-arrow-box = {calendar_arrow_box}
dial-high = {dial_high}
dial-tall = {dial_tall}
dial-room = {dial_room}
dial-glyph = {dial_glyph}
meter = {meter}
meter-row = {meter_row}
meter-label = {meter_label}
meter-value = {meter_value}
weather = {weather}
place = {place}
place-glyph = {place_glyph}
place-most = {place_most}
stats = {stats}
stat-label = {stat_label}
stat-value = {stat_value}
hero = {hero}
hero-left = {hero_left}
hero-base = {hero_base}
hero-glyph = {hero_glyph}
hero-number = {hero_number}
hero-unit = {hero_unit}
forecast = {forecast}
forecast-day = {forecast_day}
forecast-sign = {forecast_sign}
forecast-glyph = {forecast_glyph}
region = {region}
notes = {notes}
notes-room = {notes_room}
note = {note}
note-line = {note_line}
note-body = {note_body}
note-icon = {note_icon}
note-words = {note_words}
note-more = {note_more}
note-arrow = {headline_size}
note-cut = {note_cut}
headline = {headline}
bell = {bell}
empty = {empty}
github = {github}
contrib = {contrib}
contrib-step = {contrib_step}
avatar = {avatar}
avatar-sign = {avatar_sign}
caption = {caption}
network = {network}
net-list = {net_list}
waves = {waves}
gauge = {gauge}
speed = {speed}
unit-word = {unit_word}
speed-arrow = {speed_arrow}
chip = {chip}
spot = {spot}
tail = {tail}
portrait = {portrait}
portrait-sign = {portrait_sign}
login = {login}
login-all = {login_all}
peer = {peer}
own = {own}
switch = {switch}
ip = {ip}
mask = {mask}
copied = {copied}
agent = {agent}
agent-face = {agent_face}
agent-line = {agent_line}
agent-list = {agent_list}
agent-sign = {agent_sign}
agent-mark = {agent_mark}
agent-close = {agent_close}
agent-cross = {agent_cross}
ring = {ring}
ring-mark = {ring_mark}
plan-mark = {plan_mark}
limit-name = {limit_name}
limit-share = {limit_share}
limit-left = {limit_left}
tab-under = {tab_under}
hair = {hair}
speech = {speech}
liquid = {liquid}
liquid-sign = {liquid_sign}
liquid-slope = {liquid_slope}
[space]
corner = 4
corner-x = 24
corner-y = 20
out = {out}
speech-far = {speech_far}
liquid = {liquid_pad}
lock-pad = {lock_pad}
lock-gap = {gaps}
lock-dial = {lock_dial}
lock-shake = {lock_shake}
lock-inset = {lock_inset}
launch-pad = {launch_pad}
launch-gap = {launch_gap}
launch-text = {launch_text}
launch-far = {launch_far}
launch-line = {launch_line}
app-top = {app_top}
switch-gap = {switch_gap}
tile-pad = {tile_pad}
eye = {eye}
agent-face = {gap_agent_face}
agent-tabs = {gap_agent_tabs}
agent-work = {gap_agent_work}
agent-title = {gap_agent_title}
agent-gap = {gap_agent_gap}
agent-row = {gap_agent_row}
agent-spin = {gap_agent_spin}
ring-gap = {gap_ring_gap}
limit-gap = {gap_limit_gap}
limit-far = {gap_limit_far}
net-row = {net_row}
rates = {rates}
chip = {chip_pad}
notes = {gaps}
note-side = {note_side}
note-pad = {note_pad}
note-gap = {note_gap}
note-top = {note_top}
contrib = {contrib_gap}
hint = {hint}
row-inset = {row_inset}
list-gap = {list_gap}
channel = {channel}
step = {step_gap}
media-row = {media_row}
media-line = {media_line}
media-buttons = {media_buttons}
scale-over = {scale_over}
scale-pad = {scale_pad}
pill-pad = {pill_pad}
month-left = {month_left}
month-gap = {month_gap}
arrow-gap = {arrow_gap}
calendar-reach = {calendar_reach}
card-gap = {card_gap}
meter-gap = {meter_gap}
dial-over = {dial_over}
dial-gap = {dial_gap}
dial-side = {dial_side}
place-gap = {place_gap}
hero-top = {hero_top}
forecast = {forecast_gap}
bar-edge = {edge}
bar-inset = {inset}
bar-side = {side}
bar-gap = {gap}
stat-gap = {stat_gap}
reach = {reach}
workspace-gap = {workspace_gap}
tray-gap = {tray_gap}
menu-side = {menu_side}
menu-left = {menu_left}
menu-far = {menu_far}
menu-gap = {menu_gap}
leave-pad = {leave_pad}
leave-gap = {leave_gap}
away = {bar}
hang = {hang}
side-start = {side_start}
side-end = {side_end}
panel = {frame}
panel-pad = {panel_pad}
panel-gap = {panel_gap}
pair = {pair}
[line]
lupa-mark = {lupa_mark_line}
lupa-trail = {lupa_trail_line}
tile = {tile_line}
frame = {frame}
frame-edge = {strip_wide}
ring = {ring_line}
art = {art_line}
day = {day_line}
[shadow]
lupa = {{ y = {lupa_drop}, blur = {lupa_blur}, color = "{lupa_shade}" }}
lupa-name = {{ y = {pill_drop}, blur = {pill_blur}, color = "{pill_shade}" }}
popup = {{ y = {drop}, blur = {blur}, color = "{shade}" }}
[text]
lupa = {{ size = {lupa_size}, weight = 400, line = {lupa_step} }}
lupa-name = {{ size = {lupa_name_size}, weight = 400 }}
speech = {{ size = {size}, weight = 400, line = {speech_line} }}
speech-head = {{ size = {region_size}, weight = 400, line = {speech_head} }}
lock-clock = {{ size = {lock_clock}, weight = 500, tabular = true }}
lock-date = {{ size = {lock_date_size}, weight = 400 }}
lock = {{ size = {lock_size}, weight = 400 }}
lock-menu = {{ size = {lock_mark}, weight = 400 }}
launch = {{ size = {launch_size}, weight = 400, line = {launch_line_high} }}
launch-query = {{ size = {launch_query}, weight = 400, line = {launch_query_high} }}
launch-small = {{ size = {launch_small}, weight = 400, line = {launch_small_high} }}
launch-hint = {{ size = {launch_hint}, weight = 400 }}
launch-sign = {{ size = {launch_icon}, weight = 400 }}
app = {{ size = {app_size}, weight = 400, line = {app_high} }}
switch = {{ size = {switch_size}, weight = 400 }}
value = {{ size = {size}, weight = 400, tabular = true }}
label = {{ size = {size}, weight = 400 }}
title = {{ size = {title_size}, weight = 400 }}
letters = {{ size = {letter}, weight = 400 }}
month = {{ size = {month_size}, weight = 400 }}
weekday = {{ size = {weekday_size}, weight = 400 }}
day = {{ size = {day_size}, weight = 400 }}
meter-label = {{ size = {meter_label_size}, weight = 400 }}
meter-value = {{ size = {meter_value_size}, weight = 400 }}
place = {{ size = {place_size}, weight = 400 }}
hero = {{ size = {hero_size}, weight = 400 }}
hero-unit = {{ size = {hero_unit_size}, weight = 400 }}
stat-label = {{ size = {stat_label_size}, weight = 400 }}
stat-value = {{ size = {stat_value_size}, weight = 400 }}
forecast = {{ size = {forecast_size}, weight = 400 }}
forecast-day = {{ size = {forecast_day_size}, weight = 400 }}
region = {{ size = {region_size}, weight = 400 }}
caption = {{ size = {region_size}, weight = 400 }}
leave = {{ size = {leave_size}, weight = 400 }}
speed = {{ size = {speed_size}, weight = 400 }}
speed-arrow = {{ size = {speed_arrow_size}, weight = 400 }}
note = {{ size = {note_size}, weight = 400, line = {note_step} }}
headline = {{ size = {headline_size}, weight = 400 }}
[motion]
lupa-pop = {{ ms = {lupa_pop}, curve = [0.34, 1.56, 0.64, 1] }}
lupa-fade = {{ ms = {lupa_pop}, curve = [0.33, 1, 0.68, 1] }}
lupa-hand = {{ ms = {lupa_hand}, curve = [0.33, 1, 0.68, 1] }}
lupa-stroke = {{ ms = {lupa_stroke_ms}, curve = [0.45, 0, 0.55, 1] }}
glide = {{ ms = {toast}, curve = [0.33, 1, 0.68, 1] }}
liquid-in = {{ ms = {liquid_in}, curve = [0.33, 1, 0.68, 1] }}
liquid-out = {{ ms = {liquid_out}, curve = [0.32, 0, 0.67, 0] }}
lock = {{ ms = {lock_ms}, curve = [0.33, 1, 0.68, 1] }}
pop = {{ ms = {toggle}, curve = [0.3333, 2.3333, 0.6667, 1] }}
pop-out = {{ ms = {toggle}, curve = [0.3333, 0, 0.6667, -0.6667] }}
shake = {{ ms = {half}, curve = [0.37, 0, 0.63, 1] }}
blink = {{ ms = 500 }}
wall = {{ ms = {wall}, curve = [0.0, 0.0, 1.0, 1.0] }}
turn = {{ ms = {slide}, curve = [0.455, 0.03, 0.515, 0.955] }}
popup = {{ ms = {popup}, curve = [0.33, 1, 0.68, 1] }}
fade = {{ ms = {fade}, curve = [0.15, 0, 0.1, 1] }}
slide = {{ ms = {slide}, curve = [0.15, 0, 0.1, 1] }}
veil = {{ ms = {veil_ms}, curve = [0.33, 1, 0.68, 1] }}
ink = {{ ms = {ink}, curve = [0, 0, 1, 1] }}
morph = {{ ms = {morph}, curve = [0.34, 1.56, 0.64, 1] }}
morph-out = {{ ms = {morph_out}, curve = [0.33, 1, 0.68, 1] }}
settle = {{ ms = {morph}, curve = [0.33, 1, 0.68, 1] }}
wave = {{ ms = {wave} }}
toggle = {{ ms = {toggle}, curve = [0, 0, 1, 1] }}
half = {{ ms = {half}, curve = [0.33, 1, 0.68, 1] }}
toast = {{ ms = {toast}, curve = [0.65, 0, 0.35, 1] }}
needle = {{ ms = {needle}, curve = [0.5, 1, 0.89, 1] }}
settle-on = {{ ms = {toggle}, curve = [0.33, 1, 0.68, 1] }}
step = {{ ms = {step}, curve = [0.33, 1, 0.68, 1] }}
letters = {{ ms = {tick} }}
spin = {{ ms = 90 }}
"#,
        scrim = (s.wallpaper_scrim * 100.0).round(), lock_pad = s.launcher_padding + frame.width + frame.strip.width, lock_dial = s.gaps_out, lock_shake = s.launcher_padding / 2.0, lock_inset = LOCK_SIDE,
        lock_card = s.lock_card_width, lock_field = s.lock_field_height, lock_sign = (s.launcher_font_size * 1.25).round(), lock_eye = s.icon_size, lock_eye_box = s.lock_field_height - 2.0 * s.gaps_in, lock_dot = (s.lock_field_height / 5.0).round(), lock_high = (s.lock_field_height / 2.0).round(), lock_caret = (s.lock_field_height / 20.0).round().max(1.0),
        lock_date = tall(s.lock_date_size), lock_note = tall(s.launcher_font_size), lock_cell = s.lock_cell_size, lock_icon = (s.lock_cell_size * s.power_icon_size / s.power_cell_size.max(1.0)).round(), lock_lit = (s.lock_cell_size * s.power_highlight_size / s.power_cell_size.max(1.0)).round(), lock_name = tall(s.power_label_size),
        lock_menu = s.lock_menu_row_height, lock_mark = s.lock_menu_text_size, lock_choice = s.lock_card_width - 2.0 * s.lock_menu_row_height - s.lock_menu_text_size - s.launcher_gap, lock_clock = s.lock_clock_size, lock_date_size = s.lock_date_size, lock_size = s.launcher_font_size, lock_ms = s.lock_fade_ms,
        one = wide.floor(), one_more = wide.floor() + 1.0, two = (wide + step(s.font_size)).floor(), two_more = (wide + step(s.font_size)).floor() + 1.0,
        surface = s.surface, text = s.foreground, dim = s.dim, bar = thick + edge, icon = s.icon_size, sky = s.icon_size + 4.0,
        figure_wide = (wide + step(s.font_size) + 16.0).ceil(), figure_high = line + 20.0, tray = s.tray_icon_size, tray_group = s.tray_group_size, chevron = s.icon_size + s.tray_chevron_boost, menu = s.tray_menu_width, menu_line = s.tray_menu_separator, veil = qt(&s.surface, s.wallpaper_scrim), veil_ms = s.wallpaper_scrim_ms, leave_cell = s.power_cell_size, leave_icon = s.power_icon_size, leave_lit = s.power_highlight_size, leave_name = tight(s.power_label_size), leave_size = s.power_label_size, leave_pad = s.launcher_padding, leave_gap = s.windows_label_gap, menu_side = s.gaps_out, menu_left = s.gaps_out + s.gaps_in, menu_far = 2.0 * s.app_gap - s.gaps_out - s.gaps_in, menu_gap = 2.0 * s.app_gap - s.gaps_out - 2.0 * s.gaps_in,
        inset = s.bar_inset, side = s.bar_inset + s.bar_padding, gap = s.spacing, stat_gap = s.bar_stat_spacing, reach = s.bar_hit_padding, workspace_gap = s.workspace_spacing, tray_gap = s.tray_icon_gap,
        size = s.font_size, fade = s.bar_fade_ms, slide = s.bar_slide_ms, ink = (s.wallpaper_transition_ms / 2.0).round(), morph = s.workspace_morph_ms, morph_out = (s.workspace_morph_ms / 3.0).round(), wave = s.tailscale_wave_ms,
        raised = s.surface_raised, idle = s.cpu_idle, free = s.memory_free, swap = s.memory_swap, frame_top = qt(frame.colors.first().map_or("", |c| c), 1.0), frame_bottom = qt(frame.colors.last().map_or("", |c| c), 1.0), strip = qt(&frame.strip.color, 1.0),
        label = label, band = s.row_height, process = s.proc_row_height, app = s.launcher_icon_size, cpu = s.cpu_tooltip_width + around, graph = s.cpu_graph_height + s.gaps_out + s.cpu_bars_height, memory = s.memory_tooltip_width + around, parts = s.memory_viz_height, parts_gap = s.memory_separator,
        hang = s.tooltip_hang, side_start = s.tooltip_gap, side_end = s.tooltip_gap_right, panel_pad = pad, panel_gap = s.gaps_in * 1.5, pair = s.gaps_in * 2.0, frame = frame.width, strip_wide = frame.strip.width,
        drop = shade.offset_y, blur = if shade.enabled { shade.range * 2.0 / 3.0 } else { 0.0 }, shade = qt(&shade.color, if shade.enabled { shade.alpha } else { 0.0 }), popup = s.popup_fade_ms,
        hover = s.surface_hover, rule = s.rule, picked = s.toggle_hover, faint = blend(&s.foreground, &s.dim, 0.58), well = darker(&s.surface, s.step_bar_glyph_shade), pill_ink = s.toggle_label_ink, pill_faded = s.toggle_faded, disabled = s.disabled_opacity,
        lead = s.row_height - 2.0 * s.row_inset, fader = s.mixer_fader_thickness, sound = s.mixer_width + around, sound_icon = s.mixer_icon_size, row_inset = s.row_inset, list_gap = s.mixer_list_gap, channel = s.mixer_channel_gap, step_gap = s.step_bar_gap,
        media = s.media_tooltip_width + around, art = s.media_art_height, art_icon = (s.media_art_height * 0.2).round(), title = (s.media_title_size * LINE).ceil(), title_size = s.media_title_size, media_bar = s.step_bar_height, media_button = s.media_button_glyph_size + 2.0 * s.gaps_in, media_glyph = s.media_button_glyph_size, media_row = s.media_row_gap, media_line = s.media_line_gap, media_buttons = s.media_button_gap, art_line = s.popup_border_width,
        power = s.power_tooltip_width + around, river = s.power_flow_height, scale = scale, scale_all = scale + 2.0 * s.step_bar_lens_pad, scale_over = 2.0 * s.step_bar_lens_pad, scale_pad = s.step_bar_lens_pad, letter = s.step_bar_glyph_size, awake = label.max(pill) + 8.0, awake_icon = s.font_size + 2.0, pill = pill, pill_knob = pill - 2.0 * s.toggle_padding, pill_pad = s.toggle_padding, pill_glyph = s.toggle_font_size,
        night = s.calendar_dial_night, dial_red = s.calendar_dial_red, dial_orange = s.calendar_dial_orange, dial_yellow = s.calendar_dial_yellow, dial_cream = s.calendar_dial_cream, noon = s.calendar_dial_noon, dial_day = s.calendar_dial_day, muted = s.muted, selection = s.selection, selected = s.selection_text,
        calendar = 7.0 * s.calendar_cell_width + around, day = s.calendar_cell_width, day_high = s.calendar_cell_height, month = (s.calendar_month_size * LINE).ceil(), calendar_arrow = s.calendar_arrow_size, calendar_arrow_box = s.calendar_arrow_size + 2.0 * s.gaps_in, day_line = s.calendar_cursor_border,
        dial_high = dial_high, dial_tall = dial_high + 3.0 + 2.0 * dial_over, dial_room = s.calendar_dial_size + 2.0 * dial_over, dial_glyph = s.calendar_dial_glyph_size, dial_over = dial_over, dial_gap = (s.calendar_gap - dial_over).max(0.0), dial_side = (pad - dial_over).max(0.0),
        meter = s.calendar_meter_height, meter_row = s.calendar_meter_row, meter_label = s.calendar_meter_label_width, meter_value = s.calendar_meter_value_width, meter_gap = s.calendar_meter_gap, meter_label_size = s.calendar_meter_label_size, meter_value_size = s.calendar_meter_value_size,
        month_left = ((s.calendar_cell_width - 3.0 * step(s.calendar_weekday_size)) / 2.0).round(), month_gap = s.calendar_title_gap, arrow_gap = s.calendar_arrow_gap, calendar_reach = s.calendar_arrow_size / 2.0, card_gap = s.calendar_gap, month_size = s.calendar_month_size, weekday_size = s.calendar_weekday_size, day_size = s.calendar_day_size,
        weather = s.weather_card_width + around, place = place, place_glyph = s.weather_place_size, place_most = (stats - 3.0 * place - 3.0 * s.weather_card_header_gap).max(place), place_gap = s.weather_card_header_gap, stats = stats, stat_label = stat_label, stat_value = stat_value,
        hero = hero, hero_left = (sign + s.weather_card_gap).round(), hero_base = base.round() - LIFT, hero_glyph = s.weather_hero_glyph_size, hero_number = hero - hero_top, hero_top = hero_top, hero_unit = (s.weather_hero_unit_size * LINE).floor(),
        forecast = tight(s.weather_day_temp_size), forecast_day = tight(s.weather_day_label_size), forecast_sign = tight(s.weather_day_glyph_size), forecast_glyph = s.weather_day_glyph_size, forecast_gap = s.weather_day_gap, region = s.weather_card_width * 0.4,
        place_size = s.weather_place_size, hero_size = s.weather_hero_temp_size, hero_unit_size = s.weather_hero_unit_size, stat_label_size = s.weather_hero_label_size, stat_value_size = s.weather_hero_value_size, forecast_size = s.weather_day_temp_size, forecast_day_size = s.weather_day_label_size, region_size = s.app_caption_size,
        urgent = s.red, level_0 = level(0), level_1 = level(1), level_2 = level(2), level_3 = level(3), level_4 = level(4), past = s.notify_gone_opacity,
        notes = s.notify_width + 2.0 * (s.notify_padding + s.gaps_in + frame.width + frame.strip.width), notes_room = s.notify_visible_rows as f32 * s.notify_row_height, note = s.notify_row_height, note_line = note_line, note_body = headline_high + 2.0 + note_line, note_icon = s.notify_slot,
        note_words = s.notify_width - 2.0 * (s.notify_row_padding + s.notify_slot_gap) - s.notify_slot - step(headline), note_more = step(headline).ceil(), note_cut = s.font_size + s.notify_padding, headline = headline_high, headline_size = headline, bell = s.notify_bell_size, empty = s.app_title_size, note_size = s.notify_app_font_size, note_step = lines(note_line, s.notify_app_font_size),
        gaps = s.gaps_in, note_side = s.notify_padding + s.notify_row_padding, note_pad = s.notify_row_padding, note_gap = s.notify_slot_gap, note_top = ((s.notify_row_height - s.notify_slot) / 2.0 - s.notify_row_padding).max(0.0), half = (s.toggle_ms / 2.0).round(), toast = s.popup_slide_ms,
        github = s.contrib_tooltip_width + around, contrib = s.contrib_cell, contrib_step = s.contrib_cell + s.contrib_gap, contrib_gap = s.contrib_gap, avatar = s.contrib_avatar, avatar_sign = (s.contrib_avatar * 0.6).round(), caption = tight(s.app_caption_size), hint = (s.app_caption_size * 0.4).round(),
        track = s.network_idle, network = s.network_tooltip_width + around, net_list = s.network_dropdown_rows * (s.row_height + s.network_row_gap) + 2.0 * s.row_inset, waves = s.network_graph_height, gauge = s.speed_gauge_size, speed = tight(s.speed_value_size), unit_word = tight(s.app_caption_size), speed_arrow = tall(s.speed_arrow_size), chip = s.app_chip_height,
        online = s.tailscale_online, warn = s.yellow, ring_line = s.agent_ring_width, tail = s.tailscale_panel_width + around, portrait = s.tailscale_avatar, portrait_sign = (s.tailscale_avatar * 0.6).round(), login = s.tailscale_login_height, login_all = s.tailscale_login_height + label + 1.5 * s.gaps_in, peer = s.step_bar_dot * 2.0, own = s.app_caption_size, switch = 2.0 * (pill - s.toggle_padding), ip = (15.0 * step(s.font_size)).ceil(), mask = (4.0 * step(s.font_size)).ceil(), copied = (6.0 * step(s.font_size)).ceil(),
        eye = pad + s.gaps_in, net_row = s.network_row_gap, spot = label + 4.0, rates = s.network_graph_gap * 3.0, chip_pad = s.app_gap, speed_size = s.speed_value_size, speed_arrow_size = s.speed_arrow_size, needle = s.speed_needle_ms,
        face = (s.icon_size / FACE).ceil(),
        launch = s.launcher_spotlight_width - edges, launch_wide = s.wallpaper_picker_width + 2.0 * s.launcher_padding, launch_grid = s.launcher_grid_columns as f32 * s.launcher_grid_cell + 2.0 * s.launcher_padding, launch_field = s.launcher_spotlight_input_height, launch_row = launch_row, launch_icon = launch_icon, launch_slot = launch_icon + 4.0, launch_enter = (launch_icon * 0.75).round(), launch_alt = if s.hints { (4.0 * step((launch * 0.8).round())).floor() } else { 0.0 },
        launch_face = (s.launcher_spotlight_width * 0.36).round().clamp(120.0, 220.0), launch_list = s.launcher_spotlight_width - edges - s.launcher_padding - s.launcher_gap - launch_side, launch_clip = launch_side,
        launch_tile = (launch_tile * s.wallpaper_preview_ratio).round(), launch_tile_high = launch_tile, launch_band = (launch_tile * 0.42).round(), launch_caption = launch_caption, launch_mark = s.wallpaper_mark_size, launch_mark_box = s.wallpaper_mark_size + 2.0 * s.launcher_gap, launch_tick = 2.0 * s.wallpaper_mark_size, launch_chip = (launch_row * 1.6).round(), launch_chip_high = (launch_row * 0.64).round(), launch_swatch = (launch_row * 0.5).round(), launch_least = 8.0,
        app_cell = s.launcher_grid_cell, app_cell_high = s.launcher_grid_cell_height, app_icon = s.launcher_grid_icon_size, app_sign = (s.launcher_grid_icon_size * 0.75).round(), app_label = s.launcher_grid_cell - s.launcher_text_gap, switch_cell = s.windows_grid_cell, switch_lit = s.windows_highlight_size, switch_icon = s.windows_icon_size, switch_name = (s.windows_title_size * 1.35).ceil(),
        launch_pad = s.launcher_padding, launch_gap = s.launcher_gap, launch_text = s.launcher_text_gap, launch_far = 2.0 * s.launcher_padding, launch_line = 2.0, app_top = 2.0 * s.launcher_gap, switch_gap = s.windows_label_gap, tile_pad = s.wallpaper_picker_padding,
        launch_size = launch, launch_query = s.launcher_spotlight_query_size, launch_small = launch_small, launch_line_high = lines(tall(launch), launch), launch_query_high = lines(tall(s.launcher_spotlight_query_size), s.launcher_spotlight_query_size), launch_small_high = lines(tall(launch_small), launch_small), launch_hint = (launch * 0.8).round(), app_size = s.launcher_grid_label_size, app_high = lines(tall(s.launcher_grid_label_size), s.launcher_grid_label_size), switch_size = s.windows_title_size,
        tile_line = s.wallpaper_ring_width, tile_dim = s.wallpaper_backdrop_dim, scene_bloom = s.wallpaper_scene_bloom, scene_glow = s.wallpaper_scene_glow, wall = s.wallpaper_transition_ms, launch_shade = darker(&s.muted, s.launcher_hint_shade),
        agent = s.agent_panel_width + around, agent_face = s.agent_face_size, agent_line = s.font_size + 6.0, agent_list = 3.0 * (s.font_size + 8.0), agent_sign = 12.0, agent_mark = 15.0, agent_close = s.font_size + 2.0 * s.gaps_in, agent_cross = s.app_caption_size, ring = s.agent_ring_size, ring_mark = (s.agent_ring_size / 2.0).round(), plan_mark = 18.0, limit_name = 68.0, limit_share = 34.0, limit_left = 26.0, tab_under = 2.0 * s.popup_border_width, hair = 1.0,
        gap_agent_face = 12.0, gap_agent_tabs = 10.0, gap_agent_work = 8.0, gap_agent_title = 4.0, gap_agent_gap = 6.0, gap_agent_row = 2.0, gap_agent_spin = 5.0, gap_ring_gap = s.agent_ring_gap, gap_limit_gap = 8.0, gap_limit_far = 10.0,
        lupa_pill_round = s.lupa_pill_height / 2.0, lupa_talk_round = s.lupa_bubble_height / 2.0, lupa_key_round = (s.lupa_bubble_height - 3.0 * s.gaps_in) / 2.0, lupa_bar_round = (s.lupa_mark_width + 1.0) / 2.0, lupa_mark_round = s.lupa_mark_radius, lupa_name_round = s.text_pill_small_radius,
        lupa_pill = tint(&d.lupa.look.pill, &s.foreground), lupa_dark = tint(&d.lupa.look.dark, &s.surface), lupa_say = tint(&d.lupa.look.say, &s.foreground), lupa_ink = tint(&d.lupa.look.ink, &s.surface), lupa_mark = tint(&d.lupa.look.mark, &s.foreground), lupa_soft = s.lupa_soft_opacity, lupa_stroke = s.lupa_stroke_opacity, lupa_trail = s.lupa_trail_opacity,
        lupa_size = s.lupa_text_size, lupa_line = tall(s.lupa_text_size), lupa_step = lines(tall(s.lupa_text_size), s.lupa_text_size), lupa_name = tight(s.text_pill_small_text_size) + 2.0 * s.text_pill_small_padding_y, lupa_name_size = s.text_pill_small_text_size, lupa_mark_line = s.lupa_mark_width, lupa_trail_line = s.lupa_trail_width,
        lupa_drop = s.lupa_shadow_y, lupa_blur = s.lupa_shadow_blur * SPREAD, lupa_shade = qt(&s.surface, s.lupa_shadow_opacity), pill_drop = s.text_pill_shadow_y, pill_blur = s.text_pill_shadow_blur * SPREAD, pill_shade = qt(&s.surface, s.text_pill_shadow_opacity),
        lupa_pop = s.lupa_pop_ms, lupa_hand = s.lupa_cursor_ms, lupa_stroke_ms = s.lupa_stroke_ms,
        glass = qt(&s.surface_translucent, 1.0), liquid_round = s.liquid_radius, liquid = s.liquid_icon_box, liquid_sign = s.liquid_icon_box - 2.0 * s.gaps_in, liquid_slope = s.liquid_slope, liquid_pad = s.notify_padding + s.gaps_out, liquid_in = s.liquid_in_ms, liquid_out = s.liquid_out_ms, speech = s.speech_width, speech_far = 2.0 * s.gaps_out, speech_line = lines(label, s.font_size), speech_head = lines(tight(s.app_caption_size), s.app_caption_size), out = s.gaps_out,
        toggle = s.toggle_ms, step = s.step_bar_ms, tick = s.step_bar_glyph_tick)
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

fn blend(a: &str, b: &str, share: f32) -> String {
    let (a, b) = (rgb(a).unwrap_or([255; 3]), rgb(b).unwrap_or([63; 3]));
    let [r, g, b] = [0, 1, 2].map(|i| (f32::from(a[i]) * (1.0 - share) + f32::from(b[i]) * share).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn darker(hex: &str, by: f32) -> String {
    let [r, g, b] = rgb(hex).unwrap_or_default().map(|c| (f32::from(c) / by.max(1.0)).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn turned(hex: &str) -> String {
    let [r, g, b] = rgb(hex).unwrap_or([255; 3]).map(|c| 255 - c);
    format!("#{r:02x}{g:02x}{b:02x}")
}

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
