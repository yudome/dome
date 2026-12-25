use crate::data::{Data, Entry};

const ADVANCE: f32 = 0.6;
const LINE: f32 = 1.252;

fn breadth(d: &Data, e: &Entry) -> f32 {
    let icon = d.settings.icon_size;
    match e.id.as_str() {
        "agent" => icon / 0.88,
        "tailscale" => icon,
        "power" if d.battery().is_some() => 20.0,
        "weather" => (icon + 4.0) * ADVANCE,
        "notify" | "github" | "cpu" | "memory" | "media" | "network" | "volume" | "power" | "caffeine" => icon * ADVANCE,
        _ => 0.0,
    }
}

pub fn step(font: f32) -> f32 { font * ADVANCE }

pub fn high(font: f32) -> f32 { (font * 0.8).ceil() + 1.0 }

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
    let pad = s.panel_padding + s.gaps_in;
    let around = 2.0 * (pad + frame.width + frame.strip.width);
    format!(r#"[font]
sans = {font}
mono = {font}
icon = {font}
[color]
background = "{surface}"
surface = "{surface}"
text = "{text}"
dim = "{dim}"
inverse = "{inverse}"
raised = "{raised}"
idle = "{idle}"
free = "{free}"
swap = "{swap}"
frame-top = "{frame_top}"
frame-bottom = "{frame_bottom}"
frame-edge = "{strip}"
[size]
bar = {bar}
icon = {icon}
line = {line}
slot = {slot}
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
label = {label}
band = {band}
process = {process}
app = {app}
cpu = {cpu}
graph = {graph}
memory = {memory}
parts = {parts}
parts-gap = {parts_gap}
[space]
bar-edge = {edge}
bar-inset = {inset}
bar-side = {side}
bar-gap = {gap}
stat-gap = {stat_gap}
reach = {reach}
workspace-gap = {workspace_gap}
tray-gap = {tray_gap}
away = {bar}
hang = {hang}
side-start = {side_start}
side-end = {side_end}
panel = {frame}
panel-pad = {panel_pad}
panel-gap = {panel_gap}
pair = {pair}
[line]
frame = {frame}
frame-edge = {strip_wide}
[shadow]
popup = {{ y = {drop}, blur = {blur}, color = "{shade}" }}
[text]
value = {{ size = {size}, weight = 400, tabular = true }}
label = {{ size = {size}, weight = 400 }}
[motion]
popup = {{ ms = {popup}, curve = [0.33, 1, 0.68, 1] }}
fade = {{ ms = {fade}, curve = [0.15, 0, 0.1, 1] }}
slide = {{ ms = {slide}, curve = [0.15, 0, 0.1, 1] }}
ink = {{ ms = {ink}, curve = [0, 0, 1, 1] }}
morph = {{ ms = {morph}, curve = [0.34, 1.56, 0.64, 1] }}
morph-out = {{ ms = {morph_out}, curve = [0.33, 1, 0.68, 1] }}
settle = {{ ms = {morph}, curve = [0.33, 1, 0.68, 1] }}
wave = {{ ms = {wave} }}
"#,
        one = wide.floor(), one_more = wide.floor() + 1.0, two = (wide + step(s.font_size)).floor(), two_more = (wide + step(s.font_size)).floor() + 1.0,
        surface = s.surface, text = s.foreground, dim = s.dim, bar = thick + edge, icon = s.icon_size, sky = s.icon_size + 4.0,
        figure_wide = (wide + step(s.font_size) + 16.0).ceil(), figure_high = line + 20.0, tray = s.tray_icon_size, tray_group = s.tray_group_size, chevron = s.icon_size + s.tray_chevron_boost,
        inset = s.bar_inset, side = s.bar_inset + s.bar_padding, gap = s.spacing, stat_gap = s.bar_stat_spacing, reach = s.bar_hit_padding, workspace_gap = s.workspace_spacing, tray_gap = s.tray_icon_gap,
        size = s.font_size, fade = s.bar_fade_ms, slide = s.bar_slide_ms, ink = (s.wallpaper_transition_ms / 2.0).round(), morph = s.workspace_morph_ms, morph_out = (s.workspace_morph_ms / 3.0).round(), wave = s.tailscale_wave_ms,
        raised = s.surface_raised, idle = s.cpu_idle, free = s.memory_free, swap = s.memory_swap, frame_top = qt(frame.colors.first().map_or("", |c| c), 1.0), frame_bottom = qt(frame.colors.last().map_or("", |c| c), 1.0), strip = qt(&frame.strip.color, 1.0),
        label = label, band = s.row_height, process = s.proc_row_height, app = s.launcher_icon_size, cpu = s.cpu_tooltip_width + around, graph = s.cpu_graph_height + s.gaps_out + s.cpu_bars_height, memory = s.memory_tooltip_width + around, parts = s.memory_viz_height, parts_gap = s.memory_separator,
        hang = s.tooltip_hang, side_start = s.tooltip_gap, side_end = s.tooltip_gap_right, panel_pad = pad, panel_gap = s.gaps_in * 1.5, pair = s.gaps_in * 2.0, frame = frame.width, strip_wide = frame.strip.width,
        drop = shade.offset_y, blur = if shade.enabled { shade.range * 2.0 / 3.0 } else { 0.0 }, shade = qt(&shade.color, if shade.enabled { shade.alpha } else { 0.0 }), popup = s.popup_fade_ms)
}

pub fn rgb(hex: &str) -> Option<[u8; 3]> {
    let all = u32::from_str_radix(hex.strip_prefix('#').filter(|h| h.len() == 6)?, 16).ok()?.to_be_bytes();
    Some([all[1], all[2], all[3]])
}

fn qt(color: &str, share: f32) -> String {
    let (alpha, rgb) = match color.strip_prefix('#') { Some(h) if h.len() == 8 && h.is_ascii() => (u8::from_str_radix(&h[..2], 16).unwrap_or(255), format!("#{}", &h[2..])), _ => (255, color.to_string()) };
    format!("{} {:.2}%", if self::rgb(&rgb).is_some() { &rgb } else { "surface" }, f32::from(alpha) / 2.55 * share.clamp(0.0, 1.0))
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
        assert_eq!(turned("#0a80ff"), "#f57f00");
        assert_eq!((qt("#eeffffff", 1.0), qt("#80102030", 0.5), qt("#102030", 1.0)), ("#ffffff 93.33%".into(), "#102030 25.10%".into(), "#102030 100.00%".into()));
    }
}
