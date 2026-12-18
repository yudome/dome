use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use lupa_eyes::a11y::{A11yReader, Coverage, WindowQuery};
use lupa_eyes::ElementIndex;
use serde_json::Value;

use crate::benches::input::{SANDBOX_ENV, sandbox_guard};
use crate::hands::{hyprctl, tool_available};
use crate::recorder::{Recorder, Stats};
use crate::runner::{Bench, DetailTable};

const GAMES: [&str; 4] = ["aim", "balloons", "2048", "typing"];
const GAME_SECONDS: f64 = 20.0;
const WARMUP: usize = 2;
const SAMPLES: usize = 15;
const SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(500);
const WINDOW_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
struct GameRow {
    game: &'static str,
    nodes: usize,
    indexed: usize,
    samples: Vec<f64>,
    error: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct A11yResults {
    samples: Vec<f64>,
    rows: Vec<GameRow>,
    error: Option<String>,
}

impl A11yResults {
    fn detail(&self) -> DetailTable {
        let mut rows = Vec::new();
        for row in &self.rows {
            let stats = stats_of(&row.samples);
            rows.push(vec![
                row.game.to_owned(),
                if row.error.is_some() { "-".into() } else { row.nodes.to_string() },
                if row.error.is_some() { "-".into() } else { row.indexed.to_string() },
                if row.error.is_some() {
                    row.error.clone().unwrap_or_default()
                } else {
                    row.samples.len().to_string()
                },
                if row.samples.is_empty() { "-".into() } else { format!("{:.3}", stats.p50) },
                if row.samples.is_empty() { "-".into() } else { format!("{:.3}", stats.p99) },
            ]);
        }
        DetailTable {
            title: "A11y snapshot: AT-SPI fetch + ElementIndex ingest on GTK game windows".into(),
            headers: vec![
                "game".into(),
                "nodes".into(),
                "indexed".into(),
                "samples/error".into(),
                "p50 ms".into(),
                "p99 ms".into(),
            ],
            rows,
            note: format!(
                "{SAMPLES} samples per game after {WARMUP} warmups, timeout {} ms; {}",
                SNAPSHOT_TIMEOUT.as_millis(),
                self.error.clone().unwrap_or_default()
            ),
        }
    }
}

fn stats_of(samples: &[f64]) -> Stats {
    let mut recorder = Recorder::with_capacity(samples.len().max(1));
    for sample in samples {
        recorder.record(*sample);
    }
    recorder.stats()
}

fn harness_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("games")
        .join("harness.py")
}

fn parse_window(client: &Value) -> Option<WindowQuery> {
    let pid = client.get("pid").and_then(Value::as_u64)? as u32;
    let address = client.get("address").and_then(Value::as_str)?;
    let window = u64::from_str_radix(address.trim_start_matches("0x"), 16).ok()?;
    let title = client
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let origin = client
        .get("at")
        .and_then(Value::as_array)
        .filter(|values| values.len() >= 2)
        .map(|values| {
            (
                values[0].as_i64().unwrap_or(0) as i32,
                values[1].as_i64().unwrap_or(0) as i32,
            )
        })?;
    let size = client
        .get("size")
        .and_then(Value::as_array)
        .filter(|values| values.len() >= 2)
        .map(|values| {
            (
                values[0].as_u64().unwrap_or(0) as u32,
                values[1].as_u64().unwrap_or(0) as u32,
            )
        })?;
    Some(
        WindowQuery::new(window, pid, title)
            .with_bounds(origin, size),
    )
}

fn wait_window(pid: u32, timeout: Duration) -> Result<WindowQuery, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let raw = hyprctl(&["-j", "clients"]).map_err(|error| error.to_string())?;
        let clients: Vec<Value> = serde_json::from_str(&raw)
            .map_err(|error| format!("hyprctl clients json: {error}"))?;
        for client in &clients {
            let mapped = client.get("mapped").and_then(Value::as_bool).unwrap_or(false);
            let hidden = client.get("hidden").and_then(Value::as_bool).unwrap_or(false);
            if !mapped || hidden {
                continue;
            }
            let Some(query) = parse_window(client) else {
                continue;
            };
            if query.pid == pid {
                return Ok(query);
            }
        }
        if Instant::now() >= deadline {
            return Err(format!("game window for pid {pid} did not appear"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn focus_window(window: u64) -> Result<(), String> {
    let code = format!("hl.dsp.focus({{window=\"address:0x{window:x}\"}})");
    hyprctl(&["dispatch", &code]).map_err(|error| error.to_string())?;
    Ok(())
}

fn snapshot_once(
    reader: &A11yReader,
    index: &mut ElementIndex,
    query: &WindowQuery,
) -> Result<(f64, usize, usize), String> {
    let started = Instant::now();
    let snapshot = reader.snapshot(query).map_err(|error| error.to_string())?;
    if snapshot.coverage != Coverage::Accessibility {
        return Err(format!("coverage {}", snapshot.coverage));
    }
    index.ingest_accessibility(query.window, &snapshot);
    let elapsed_ms = started.elapsed().as_secs_f64() * 1e3;
    let nodes = snapshot.nodes.len();
    let indexed = index.elements(query.window).len();
    Ok((elapsed_ms, nodes, indexed))
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run_game(reader: &A11yReader, game: &'static str) -> Result<GameRow, String> {
    let log = std::env::temp_dir().join(format!(
        "lupa-a11y-{}-{game}.jsonl",
        std::process::id()
    ));
    let _ = fs::remove_file(&log);
    let child = Command::new("python3")
        .arg(harness_script())
        .arg(game)
        .arg("--log")
        .arg(&log)
        .arg("--seed")
        .arg("1")
        .arg("--duration")
        .arg(GAME_SECONDS.to_string())
        .arg("--perception")
        .arg("a11y")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("spawn game {game}: {error}"))?;
    let pid = child.id();
    let guard = ChildGuard(child);
    let result = (|| -> Result<GameRow, String> {
        let query = wait_window(pid, WINDOW_TIMEOUT)?;
        focus_window(query.window)?;
        thread::sleep(Duration::from_millis(300));
        let mut index = ElementIndex::new();
        let mut nodes = 0;
        let mut indexed = 0;
        for _ in 0..WARMUP {
            let (_, node_count, element_count) = snapshot_once(reader, &mut index, &query)?;
            nodes = node_count;
            indexed = element_count;
        }
        let mut samples = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            let (elapsed_ms, node_count, element_count) =
                snapshot_once(reader, &mut index, &query)?;
            nodes = node_count;
            indexed = element_count;
            samples.push(elapsed_ms);
        }
        if indexed == 0 {
            return Err("element index empty".into());
        }
        Ok(GameRow {
            game,
            nodes,
            indexed,
            samples,
            error: None,
        })
    })();
    drop(guard);
    let _ = fs::remove_file(&log);
    result
}

fn measure() -> A11yResults {
    let reader = match A11yReader::new(SNAPSHOT_TIMEOUT) {
        Ok(reader) => reader,
        Err(error) => {
            let error = format!("a11y reader: {error}");
            eprintln!("lupa-bench: {error}");
            return A11yResults { error: Some(error), ..Default::default() };
        }
    };
    let mut results = A11yResults::default();
    let mut errors = Vec::new();
    for game in GAMES {
        match run_game(&reader, game) {
            Ok(row) => {
                results.samples.extend_from_slice(&row.samples);
                results.rows.push(row);
            }
            Err(error) => {
                eprintln!("lupa-bench: a11y {game}: {error}");
                errors.push(format!("{game}: {error}"));
                results.rows.push(GameRow {
                    game,
                    nodes: 0,
                    indexed: 0,
                    samples: Vec::new(),
                    error: Some(error),
                });
            }
        }
    }
    if !errors.is_empty() {
        results.error = Some(errors.join("; "));
    }
    results
}

static RESULTS: OnceLock<A11yResults> = OnceLock::new();

fn results() -> &'static A11yResults {
    RESULTS.get_or_init(measure)
}

pub fn skip_reason() -> Option<String> {
    if let Err(reason) = sandbox_guard(std::env::var(SANDBOX_ENV).ok().as_deref()) {
        return Some(reason.into());
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .filter(|value| !value.is_empty())
        .is_none()
    {
        return Some("HYPRLAND_INSTANCE_SIGNATURE not set".into());
    }
    for tool in ["python3", "hyprctl"] {
        if !tool_available(tool) {
            return Some(format!("{tool} not found"));
        }
    }
    let script = harness_script();
    if !script.is_file() {
        return Some(format!("game harness missing: {}", script.display()));
    }
    None
}

pub struct A11ySnapshot;

impl Bench for A11ySnapshot {
    fn id(&self) -> &'static str {
        "a11y.snapshot"
    }

    fn skip_reason(&self) -> Option<String> {
        skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        for sample in &results().samples {
            recorder.record(*sample);
        }
    }

    fn details(&self) -> Option<DetailTable> {
        Some(results().detail())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_hyprctl_window_query_with_bounds() {
        let client = json!({
            "pid": 42,
            "address": "0x1234abcd",
            "title": "lupa bench aim 1",
            "at": [10, 20],
            "size": [900, 650],
            "mapped": true
        });
        let query = parse_window(&client).unwrap();
        assert_eq!(query.window, 0x1234abcd);
        assert_eq!(query.pid, 42);
        assert_eq!(query.title, "lupa bench aim 1");
        assert_eq!(query.origin, Some((10, 20)));
        assert_eq!(query.size, Some((900, 650)));
    }
}
