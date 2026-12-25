use crate::{Dome, color, data::{Cpu, Settings}, effect, panel, size, space};
use kit::{Box, Node, Part, Picture, Popup, Shader, Ui};

pub const CPU: Popup<Dome> = panel::popup("cpu", cpu, size::CPU);
pub const MEMORY: Popup<Dome> = panel::popup("memory", memory, size::MEMORY);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid { columns: usize, rows: usize, core_rows: usize, span: usize, start: f32 }

fn grid(set: &Settings, cores: usize) -> Grid {
    let (wide, pitch) = (set.cpu_tooltip_width, set.cpu_dot_pitch.max(1.0));
    let span = if cores > 0 { ((wide / cores as f32 / pitch) as usize).max(1) } else { 1 };
    let columns = if cores > 0 { cores * span - 1 } else { (wide / pitch) as usize }.max(1);
    let spare = (pitch - dot(set)) / 2.0;
    Grid { columns, rows: (set.cpu_graph_height / pitch) as usize, core_rows: (set.cpu_bars_height / pitch) as usize, span, start: ((wide - columns as f32 * pitch) / 2.0 + spare).round() }
}

fn dot(set: &Settings) -> f32 { (set.cpu_dot_pitch * 0.6).round().max(1.0) }

fn lit(value: f32, rows: usize) -> usize { ((value / 100.0).clamp(0.0, 1.0) * rows as f32).round() as usize }

fn dots(g: Grid, history: &[f32], cores: &[f32]) -> Vec<u8> {
    let mut all = vec![0; g.columns * (g.rows + g.core_rows) * 4];
    let mut set = |column: usize, row: usize, on: bool| all[(row * g.columns + column) * 4..][..4].copy_from_slice(if on { &[255; 4] } else { &[0, 0, 0, 255] });
    let first = g.columns.saturating_sub(history.len());
    for (i, v) in history[history.len().saturating_sub(g.columns)..].iter().enumerate() { for row in 0..lit(*v, g.rows) { set(first + i, g.rows - 1 - row, true) } }
    for (core, v) in cores.iter().enumerate() {
        for column in 0..(g.span - 1).max(1) { for row in 0..g.core_rows { let at = core * g.span + column; if at < g.columns { set(at, g.rows + g.core_rows - 1 - row, row < lit(*v, g.core_rows)) } } }
    }
    all
}

pub fn graph(set: &Settings, cpu: &Cpu) -> Option<Picture> {
    let g = grid(set, cpu.cores.len());
    Picture::from_rgba(g.columns as u32, (g.rows + g.core_rows) as u32, dots(g, &cpu.graph, &cpu.cores)).ok()
}

fn cpu(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (set, system) = (&s.live.data.settings, &s.live.data.system);
    let cpu = &system.cpu;
    let g = grid(set, cpu.cores.len());
    let (pitch, dot) = (set.cpu_dot_pitch, dot(set));
    let spare = (pitch - dot) / 2.0;
    let bars = set.cpu_graph_height + set.gaps_out;
    let top = |end: f32, rows: usize| (end - rows as f32 * pitch + spare).round();
    let drawn = s.graph.as_ref().map(|p| Shader::new(effect::GRAPH).color(color::TEXT).color(color::IDLE).values([dot, pitch, g.rows as f32, 0.0]).values([g.start, bars, top(set.cpu_graph_height, g.rows), top(bars + set.cpu_bars_height, g.core_rows)]).picture(p).height(size::GRAPH).key("graph"));
    panel::page(if cpu.model.is_empty() { "CPU" } else { &cpu.model }, &format!("{:.0}%", cpu.pct.round()), &cpu.spec)
        .child(Box::column().gap(space::VIZ).child(panel::inset(drawn)).child(panel::band(&set.cpu_overview_title)).children(panel::lines(&cpu.lines, size::PROCESS)).child(panel::band(&set.top_process_title)).children(panel::processes(s, &system.processes, set.cpu_top_count)))
        .into()
}

fn memory(s: &Dome, _: &mut Ui<Dome>) -> Node<Dome> {
    let (set, system) = (&s.live.data.settings, &s.live.data.system);
    let m = &system.memory;
    let parts = m.parts.iter().map(|p| {
        let part = Box::row().height(size::PARTS);
        match p.kind.as_str() {
            "gap" => part.width(size::PARTS_GAP),
            kind => part.weight(p.share).color(match kind { "free" => color::FREE, "swap" => color::SWAP, _ => color::TEXT }),
        }
    });
    panel::page("Memory", &format!("{:.0}%", m.pct.round()), &m.title)
        .child(Box::column().gap(space::VIZ).child(panel::inset(Box::row().height(size::PARTS).children(parts))).children(panel::lines(&m.lines, size::LABEL)).child(panel::band(&set.top_process_title)).children(panel::processes(s, &system.by_mem, set.memory_top_count)))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> Settings { Settings { cpu_tooltip_width: 240.0, cpu_graph_height: 64.0, cpu_bars_height: 32.0, cpu_dot_pitch: 5.0, ..Settings::default() } }

    #[test]
    fn the_graph_ends_with_the_newest_and_cores_stand_apart() {
        let g = grid(&set(), 2);
        assert_eq!(g, Grid { columns: 47, rows: 12, core_rows: 6, span: 24, start: 4.0 });
        let all = dots(g, &[0.0, 100.0], &[0.0, 50.0]);
        let at = |column: usize, row: usize| [all[(row * 47 + column) * 4], all[(row * 47 + column) * 4 + 3]];
        assert_eq!((at(46, 0), at(46, 11), at(45, 11)), ([255, 255], [255, 255], [0, 0]));
        assert_eq!((at(22, 17), at(23, 17), at(24, 17), at(24, 14)), ([0, 255], [0, 0], [255, 255], [0, 255]));
    }

    #[test]
    fn no_cores_and_no_history_draw_nothing() {
        let g = grid(&set(), 0);
        assert!(dots(g, &[], &[]).iter().all(|b| *b == 0));
    }
}
