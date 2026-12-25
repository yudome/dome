use serde::Deserialize;

pub const COMMANDS: [(&str, &str); 18] = [
    ("help", "every command and key"), ("new", "start over with nothing said"), ("resume", "go on with an earlier chat"), ("memory", "what Lupa knows; add words to search"),
    ("history", "what you asked before; add words to search"), ("jobs", "what is planned for later; add words to search"), ("usage", "tokens and cost, by day and by model"), ("model", "switch model"),
    ("load", "load the local model now"), ("unload", "free the local model's memory"), ("private", "only a local model, nothing sent away"),
    ("login", "use your ChatGPT plan; opens the browser"), ("logout", "leave ChatGPT, or stop waiting for it"), ("plan", "open the usage page of ChatGPT"),
    ("pair", "let another computer talk to Lupa; list, remove or off after it"),
    ("stop", "stop everything Lupa is doing"), ("clear", "empty the screen, keep the talk"), ("quit", "leave; Lupa keeps running"),
];

pub const PERIODS: [(u32, &str); 3] = [(1, "Today"), (7, "7 days"), (30, "30 days")];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sum { pub name: String, pub calls: u64, pub retries: u64, pub input: u64, pub cached: u64, pub output: u64, pub requests: u64, pub finished: u64, pub cost: f64 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Bar { pub label: String, pub tokens: u64 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Usage { pub total: Sum, pub bars: Vec<Bar>, pub models: Vec<Sum> }

impl Sum { pub fn tokens(&self) -> u64 { self.input + self.output } }

pub fn short(n: u64) -> String {
    let (by, unit) = match n { 0..1_000 => return n.to_string(), 1_000..999_950 => (1e3, "K"), 999_950..999_950_000 => (1e6, "M"), _ => (1e9, "B") };
    let v = n as f64 / by;
    if v < 99.95 { format!("{v:.1}{unit}") } else { format!("{v:.0}{unit}") }
}

pub fn since(at: i64) -> String { ago(at, std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64) }

fn ago(at: i64, now: i64) -> String {
    let mins = (now - at).max(0) / 60_000;
    match mins { 0 => "just now".into(), 1..60 => format!("{} ago", plural(mins as u64, "minute")), 60..1440 => format!("{} ago", plural(mins as u64 / 60, "hour")), 1440..2880 => "yesterday".into(), _ => format!("{} ago", plural(mins as u64 / 1440, "day")) }
}

pub fn percent(part: u64, whole: u64) -> u64 { (part * 100 + whole / 2).checked_div(whole).unwrap_or(0) }

pub fn plural(n: u64, word: &str) -> String { format!("{} {word}{}", short(n), if n == 1 { "" } else { "s" }) }

pub fn price(cost: f64) -> String { if cost < 0.01 { "under $0.01".into() } else { format!("${cost:.2}") } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        for (n, s) in [(0, "0"), (999, "999"), (1_000, "1.0K"), (99_940, "99.9K"), (123_456, "123K"), (999_960, "1.0M"), (2_500_000_000, "2.5B")] { assert_eq!(short(n), s) }
        for (mins, s) in [(0, "just now"), (1, "1 minute ago"), (130, "2 hours ago"), (1500, "yesterday"), (5000, "3 days ago")] { assert_eq!(ago(0, mins * 60_000), s) }
        assert_eq!((percent(1, 0), percent(2, 3), price(0.001).as_str(), price(1.5).as_str()), (0, 67, "under $0.01", "$1.50"));
    }
}
