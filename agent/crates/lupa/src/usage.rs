use ratatui::{style::{Color, Stylize}, text::{Line, Span}};
use serde::Deserialize;

pub const PERIODS: [(u32, &str); 3] = [(1, "Today"), (7, "7 days"), (30, "30 days")];
const INK: Color = Color::Magenta;
const TALL: usize = 8;
const STEPS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sum { pub name: String, pub calls: u64, pub retries: u64, pub input: u64, pub cached: u64, pub output: u64, pub requests: u64, pub finished: u64, pub cost: f64 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Bar { pub label: String, pub tokens: u64 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Usage { pub total: Sum, pub bars: Vec<Bar>, pub models: Vec<Sum> }

impl Sum { fn tokens(&self) -> u64 { self.input + self.output } }

pub fn short(n: u64) -> String {
    let (by, unit) = match n { 0..1_000 => return n.to_string(), 1_000..999_950 => (1e3, "K"), 999_950..999_950_000 => (1e6, "M"), _ => (1e9, "B") };
    let v = n as f64 / by;
    if v < 99.95 { format!("{v:.1}{unit}") } else { format!("{v:.0}{unit}") }
}

fn percent(part: u64, whole: u64) -> u64 { (part * 100 + whole / 2).checked_div(whole).unwrap_or(0) }

fn plural(n: u64, word: &str) -> String { format!("{} {word}{}", short(n), if n == 1 { "" } else { "s" }) }

fn price(cost: f64) -> String { if cost < 0.01 { "under $0.01".into() } else { format!("${cost:.2}") } }

fn fact(name: &str, main: String, more: String) -> Line<'static> {
    Line::from(vec![Span::raw(format!("{name:<12}")).dark_gray(), Span::raw(format!("{main:<10}")).bold(), Span::raw(more).dark_gray()])
}

fn chart(bars: &[Bar], room: usize) -> Vec<Line<'static>> {
    let most = bars.iter().map(|b| b.tokens).max().unwrap_or(0);
    let space = room.saturating_sub(8).max(1);
    let bars = &bars[bars.len().saturating_sub(space)..];
    let slot = (space / bars.len().max(1)).clamp(1, 8);
    let (wide, gap) = if slot > 1 { (slot - 1, " ") } else { (1, "") };
    let mut out: Vec<Line> = (0..TALL).rev().map(|level| {
        let mark = if level == TALL - 1 { short(most) } else if level == 0 { "0".into() } else { String::new() };
        let mut spans = vec![Span::raw(format!("{mark:>6}  ")).dark_gray()];
        spans.extend(bars.iter().map(|b| {
            let full = (b.tokens as f64 / most.max(1) as f64 * (TALL * 8) as f64).ceil() as usize;
            Span::raw(format!("{}{gap}", STEPS[full.saturating_sub(level * 8).min(8)].repeat(wide))).fg(INK)
        }));
        Line::from(spans)
    }).collect();
    let mut under = " ".repeat(8);
    for (i, b) in bars.iter().enumerate() {
        let at = 8 + i * slot;
        if at >= under.len() + usize::from(i > 0) && at + b.label.len() <= room.max(8) { under = format!("{under:<at$}{}", b.label) }
    }
    out.push(Line::from(under).dark_gray());
    out
}

pub fn lines(u: &Usage, days: u32, room: usize) -> Vec<Line<'static>> {
    let t = &u.total;
    let mut out = vec![Line::from(PERIODS.iter().flat_map(|(d, name)| [if *d == days { Span::raw(format!(" {name} ")).fg(Color::Black).bg(INK) } else { Span::raw(format!(" {name} ")).dark_gray() }, Span::raw(" ")]).collect::<Vec<_>>()), Line::default()];
    if t.requests == 0 { out.push(Line::from("Nothing used in this time").dark_gray()); return out }
    out.push(fact("Tokens", short(t.tokens()), format!("{} in, {} out", short(t.input), short(t.output))));
    out.push(fact("From cache", format!("{}%", percent(t.cached, t.input)), format!("{} of what went in", short(t.cached))));
    out.push(fact("Requests", short(t.requests), format!("{} finished, {}, {} retried", percent(t.finished, t.requests).to_string() + "%", plural(t.calls, "model call"), short(t.retries))));
    if t.cost > 0.0 { out.push(fact("Cost", price(t.cost), "about, for models with a known price".into())) }
    out.push(Line::default());
    out.push(Line::from(if days == 1 { "Tokens by hour" } else { "Tokens by day" }).bold());
    out.extend(chart(&u.bars, room));
    out.push(Line::default());
    out.push(Line::from("Models").bold());
    for m in &u.models {
        let share = percent(m.tokens(), t.tokens());
        let line = room.saturating_sub(6).clamp(1, 60);
        let full = if m.tokens() == 0 { 0 } else { (line * share as usize / 100).max(1) };
        out.push(Line::default());
        out.push(Line::from(vec![Span::raw(m.name.clone()).fg(INK).bold(), Span::raw(format!("  {} tokens", short(m.tokens())))]));
        out.push(Line::from(vec![Span::raw("━".repeat(full)).fg(INK), Span::raw("━".repeat(line - full)).dark_gray(), Span::raw(format!(" {share}%"))]));
        let mut more = vec![plural(m.requests, "request"), format!("{}% finished", percent(m.finished, m.requests)), format!("{}% cached", percent(m.cached, m.input))];
        if m.finished > 0 { more.push(format!("{} tokens per finished request", short(m.tokens() / m.finished))) }
        if m.cost > 0.0 { more.push(price(m.cost)) }
        out.extend(crate::tui::wrap(&more.join(", "), room).into_iter().map(|row| Line::from(row).dark_gray()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        for (n, s) in [(0, "0"), (999, "999"), (1_000, "1.0K"), (99_940, "99.9K"), (123_456, "123K"), (999_960, "1.0M"), (2_500_000_000, "2.5B")] { assert_eq!(short(n), s) }
        assert_eq!((percent(1, 0), percent(2, 3), price(0.001).as_str(), price(1.5).as_str()), (0, 67, "under $0.01", "$1.50"));
    }

    #[test]
    fn bars_grow_with_tokens_and_fit_any_width() {
        let bars: Vec<Bar> = (0..30).map(|i| Bar { label: format!("Dec {i:02}"), tokens: i * 100 }).collect();
        let u = Usage { total: Sum { input: 43_500, requests: 3, ..Default::default() }, bars, models: vec![Sum { name: "m".into(), input: 43_500, requests: 3, ..Default::default() }] };
        let rows: Vec<String> = chart(&u.bars, 98).iter().map(Line::to_string).collect();
        assert_eq!((rows.len(), rows[0].matches('█').count(), rows[7].matches('█').count()), (9, 2, 52));
        assert!(rows[0].starts_with("  2.9K") && rows[8].contains("Dec 00") && rows[8].len() <= 98, "{rows:?}");
        for room in 0..120 { for l in lines(&u, 30, room) { assert!(room < 60 || l.width() <= room, "{room}: {l}") } }
        assert!(chart(&[], 40).len() == 9);
    }
}
