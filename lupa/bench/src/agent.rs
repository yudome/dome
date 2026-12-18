use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::benches::input::{SANDBOX_ENV, sandbox_guard};
use crate::hands::{hyprctl, tool_available};
use crate::runner::DetailTable;

pub const MODEL_ENV: &str = "LUPA_BENCH_MODEL";
pub const PERCEPTION_ENV: &str = "LUPA_BENCH_PERCEPTION";
pub const SEED_ENV: &str = "LUPA_BENCH_SEED";
pub const CMD_SOCKET_ENV: &str = "LUPA_BENCH_CMD_SOCKET";
pub const GAME_SECONDS: f64 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Game {
    Aim,
    Balloons,
    G2048,
    Typing,
}

impl Game {
    pub const ALL: [Self; 4] = [Self::Aim, Self::Balloons, Self::G2048, Self::Typing];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Aim => "agent.aim",
            Self::Balloons => "agent.balloons",
            Self::G2048 => "agent.2048",
            Self::Typing => "agent.typing",
        }
    }

    pub const fn harness_name(self) -> &'static str {
        match self {
            Self::Aim => "aim",
            Self::Balloons => "balloons",
            Self::G2048 => "2048",
            Self::Typing => "typing",
        }
    }

    pub const fn request(self) -> &'static str {
        match self {
            Self::Aim => "play the aim game for 60 seconds",
            Self::Balloons => "play the balloons game for 60 seconds",
            Self::G2048 => "play the 2048 game for 60 seconds",
            Self::Typing => "play the typing game for 60 seconds",
        }
    }

    pub const fn default_seed(self) -> u64 {
        match self {
            Self::Aim => 1,
            Self::Balloons => 2,
            Self::G2048 => 3,
            Self::Typing => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Perception {
    A11y,
    Pixels,
}

impl Perception {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A11y => "a11y",
            Self::Pixels => "pixels",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TokenUsage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct AimMetrics {
    pub targets: u64,
    pub hits: u64,
    pub misses: u64,
    pub hits_per_min: f64,
    pub reaction_mean: Option<f64>,
    pub reaction_p50: Option<f64>,
    pub reaction_p99: Option<f64>,
    pub elapsed_s: f64,
}

#[derive(Clone, Debug)]
pub struct BalloonMetrics {
    pub spawned: u64,
    pub pops: u64,
    pub misses: u64,
    pub pops_per_min: f64,
    pub miss_rate: Option<f64>,
    pub latency_mean: Option<f64>,
    pub latency_p50: Option<f64>,
    pub latency_p99: Option<f64>,
    pub elapsed_s: f64,
}

#[derive(Clone, Debug)]
pub struct Moves2048 {
    pub moves: u64,
    pub valid: u64,
    pub invalid: u64,
    pub moves_per_min: f64,
    pub invalid_rate: Option<f64>,
    pub score: u64,
    pub max_tile: u64,
    pub ending: String,
    pub first_move_ms: Option<f64>,
    pub step_p50: Option<f64>,
    pub elapsed_s: f64,
}

#[derive(Clone, Debug)]
pub struct TypingMetrics {
    pub sentences: u64,
    pub completed: u64,
    pub typed_chars: u64,
    pub correct_chars: u64,
    pub wpm: f64,
    pub typing_wpm: f64,
    pub accuracy: Option<f64>,
    pub perception_mean: Option<f64>,
    pub perception_p50: Option<f64>,
    pub perception_p99: Option<f64>,
    pub elapsed_s: f64,
}

#[derive(Clone, Debug)]
pub enum GameMetrics {
    Aim(AimMetrics),
    Balloons(BalloonMetrics),
    G2048(Moves2048),
    Typing(TypingMetrics),
}

impl GameMetrics {
    pub fn primary(&self) -> f64 {
        match self {
            Self::Aim(metrics) => metrics.hits_per_min,
            Self::Balloons(metrics) => metrics.pops_per_min,
            Self::G2048(metrics) => metrics.moves_per_min,
            Self::Typing(metrics) => metrics.wpm,
        }
    }

    pub fn actions(&self) -> u64 {
        match self {
            Self::Aim(metrics) => metrics.hits + metrics.misses,
            Self::Balloons(metrics) => metrics.pops + metrics.misses,
            Self::G2048(metrics) => metrics.moves,
            Self::Typing(metrics) => metrics.sentences,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct AgentLog {
    steps: u64,
    tokens: TokenUsage,
    latencies: Vec<f64>,
    errors: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ModeRow {
    pub perception: Perception,
    pub metrics: Option<GameMetrics>,
    pub tokens: TokenUsage,
    pub steps: u64,
    pub step_latencies: Vec<f64>,
    pub agent_errors: Vec<String>,
    pub error: Option<String>,
    pub log_path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct AgentGameResults {
    pub game: Game,
    pub model: Result<String, String>,
    pub rows: Vec<ModeRow>,
    pub error: Option<String>,
}

fn baseline_2048(perception: Perception) -> (f64, f64) {
    match perception {
        Perception::A11y => (1.0, 4.0 / 21.0 * 100.0),
        Perception::Pixels => (19.0 / 18.0, 1.0 / 19.0 * 100.0),
    }
}

impl AgentGameResults {
    fn missing(&self) -> bool {
        self.error.is_some() || self.model.is_err() || self.rows.is_empty()
    }

    pub fn primary(&self) -> f64 {
        if matches!(self.game, Game::Balloons | Game::G2048) {
            if self.missing() {
                return 0.0;
            }
            return self
                .rows
                .iter()
                .map(|row| {
                    if row.error.is_some() {
                        return 0.0;
                    }
                    row.metrics
                        .as_ref()
                        .map(GameMetrics::primary)
                        .map(finite_or_zero)
                        .unwrap_or(0.0)
                })
                .fold(f64::INFINITY, f64::min)
                .clamp(0.0, f64::MAX);
        }
        if self.error.is_some() || self.model.is_err() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| {
                let Some(metrics) = &row.metrics else {
                    return 0.0;
                };
                let valid = match (self.game, metrics) {
                    (Game::Aim, GameMetrics::Aim(m)) => {
                        m.hits > 0
                            && m.hits as f64 >= 0.95 * (m.hits + m.misses) as f64
                            && m.reaction_p50.is_some_and(|ms| (0.0..178.0).contains(&ms))
                    }
                    (Game::Typing, GameMetrics::Typing(m)) => {
                        m.accuracy.is_some_and(|pct| (99.0..=100.0).contains(&pct))
                    }
                    _ => false,
                };
                if !valid || row.error.is_some() {
                    return 0.0;
                }
                finite_or_zero(metrics.primary())
            })
            .reduce(f64::min)
            .unwrap_or(0.0)
    }

    pub fn aim_accuracy(&self) -> f64 {
        if self.missing() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::Aim(m)), false) if m.hits + m.misses > 0 => {
                    m.hits as f64 / (m.hits + m.misses) as f64 * 100.0
                }
                _ => 0.0,
            })
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, 100.0)
    }

    fn aim_reaction(&self, mean: bool) -> f64 {
        if self.missing() {
            return 1_000_000.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::Aim(m)), false) => {
                    if mean {
                        m.reaction_mean.unwrap_or(1_000_000.0)
                    } else {
                        m.reaction_p50.unwrap_or(1_000_000.0)
                    }
                }
                _ => 1_000_000.0,
            })
            .fold(0.0, f64::max)
    }

    pub fn aim_reaction_p50(&self) -> f64 {
        self.aim_reaction(false)
    }

    pub fn aim_reaction_mean(&self) -> f64 {
        self.aim_reaction(true)
    }

    pub fn typing_accuracy(&self) -> f64 {
        if self.missing() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::Typing(m)), false) => m.accuracy.unwrap_or(0.0),
                _ => 0.0,
            })
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, 100.0)
    }

    pub fn balloons_pops_per_min(&self) -> f64 {
        if self.missing() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::Balloons(m)), false) => m.pops_per_min,
                _ => 0.0,
            })
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, f64::MAX)
    }

    pub fn balloons_miss_rate(&self) -> f64 {
        if self.missing() {
            return 100.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::Balloons(m)), false) => m.miss_rate.unwrap_or(0.0),
                _ => 100.0,
            })
            .fold(0.0, f64::max)
    }

    pub fn retention_2048_steps(&self) -> f64 {
        if self.missing() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::G2048(m)), false) if m.moves > 0 && row.steps > 0 => {
                    let (baseline, _) = baseline_2048(row.perception);
                    let current = row.steps as f64 / m.moves as f64;
                    finite_or_zero((baseline / current * 100.0).clamp(0.0, f64::MAX))
                }
                _ => 0.0,
            })
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, f64::MAX)
    }

    pub fn retention_2048_invalid(&self) -> f64 {
        if self.missing() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::G2048(m)), false) if row.steps > 0 => {
                    let (_, baseline) = baseline_2048(row.perception);
                    let rate = m.invalid as f64 / row.steps as f64 * 100.0;
                    finite_or_zero(((100.0 - rate) / (100.0 - baseline) * 100.0).max(0.0))
                }
                _ => 0.0,
            })
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, f64::MAX)
    }

    pub fn valid_2048(&self) -> f64 {
        if self.missing() {
            return 0.0;
        }
        self.rows
            .iter()
            .map(|row| match (&row.metrics, row.error.is_some()) {
                (Some(GameMetrics::G2048(m)), false) => m.valid as f64,
                _ => 0.0,
            })
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, f64::MAX)
    }

    pub fn detail(&self) -> DetailTable {
        let (headers, rows) = match self.game {
            Game::Aim => self.aim_detail(),
            Game::Balloons => self.balloons_detail(),
            Game::G2048 => self.g2048_detail(),
            Game::Typing => self.typing_detail(),
        };
        let model = match &self.model {
            Ok(model) => model.clone(),
            Err(error) => format!("error: {error}"),
        };
        let mut note = match &self.error {
            Some(error) => format!("error: {error}. "),
            None => String::new(),
        };
        note.push_str(&format!(
            "model {model}; request {:?}; seed {}; perception modes from {PERCEPTION_ENV} (default both); ",
            self.game.request(),
            seed_for(self.game)
        ));
        match self.game {
            Game::Aim => note.push_str(
                "Every mode must exceed 322 hits/min with >=95% accuracy and reaction p50 <178 ms. Summary: lowest rate, zero on quality failure or missing data. Skydive Fastest: 322 hits in 60 s, 178 ms average, 16x16 grid; Lupa: 12x12. ",
            ),
            Game::Balloons => note.push_str(
                "Balloons: four drifting targets, click pops and respawns; latency is spawn -> pop. ",
            ),
            Game::G2048 => note.push_str(
                "2048: arrow moves, valid move spawns a tile; invalid moves are logged and ignored. Per planner decision against the pre-reflex logs: steps/move <= baseline (a11y 21/21, pixels 19/18) and invalid-move rate per step <= baseline (a11y 4/21, pixels 1/19); moves/min is info only. ",
            ),
            Game::Typing => note.push_str(
                "Every mode must exceed 120 end-to-end WPM (fast human reference) with >=99% accuracy. Summary: lowest rate, zero on quality failure or missing data. WPM is correct chars / 5 / min from sentence shown to last keystroke; typing WPM is first key -> last key; perception is sentence shown -> first key. ",
            ),
        }
        note.push_str(
            "Tokens come from the app per-step log (input/output/cached); step latency is the app think step from the same log; '-' means no step lines were logged. ",
        );
        for row in &self.rows {
            if !row.agent_errors.is_empty() {
                note.push_str(&format!(
                    "agent errors ({}): {}; ",
                    row.perception.as_str(),
                    row.agent_errors.join(" | ")
                ));
            }
        }
        if let Some(path) = self.rows.last().map(|row| row.log_path.display().to_string()) {
            note.push_str(&format!("last log: {path}"));
        }
        DetailTable {
            title: self.game.id().to_owned(),
            headers: headers.into_iter().map(str::to_owned).collect(),
            rows,
            note,
        }
    }

    fn aim_detail(&self) -> (Vec<&'static str>, Vec<Vec<String>>) {
        let headers = vec![
            "perception",
            "hits",
            "misses",
            "acc%",
            "hits/min",
            "react avg",
            "react p50",
            "react p99",
            "clicks",
            "steps",
            "step p50",
            "step p99",
            "tok/act",
            "total tok",
            "note",
        ];
        let rows = self
            .rows
            .iter()
            .map(|row| match &row.metrics {
                Some(GameMetrics::Aim(metrics)) => {
                    let actions = metrics.hits + metrics.misses;
                    let divisor = step_divisor(row.steps, actions);
                    let (per_action, total) = token_cells(&row.tokens, divisor);
                    vec![
                        row.perception.as_str().to_owned(),
                        metrics.hits.to_string(),
                        metrics.misses.to_string(),
                        accuracy_text(metrics.hits, actions),
                        format!("{:.1}", metrics.hits_per_min),
                        ms_text(metrics.reaction_mean),
                        ms_text(metrics.reaction_p50),
                        ms_text(metrics.reaction_p99),
                        actions.to_string(),
                        row.steps.to_string(),
                        ms_text(percentile(&row.step_latencies, 0.50)),
                        ms_text(percentile(&row.step_latencies, 0.99)),
                        per_action,
                        total,
                        row.error.clone().unwrap_or_else(|| format!("elapsed {:.1}s", metrics.elapsed_s)),
                    ]
                }
                _ => error_row(row, headers.len()),
            })
            .collect();
        (headers, rows)
    }

    fn balloons_detail(&self) -> (Vec<&'static str>, Vec<Vec<String>>) {
        let headers = vec![
            "perception",
            "pops",
            "misses",
            "miss%",
            "pops/min",
            "spawn->pop avg",
            "p50",
            "p99",
            "clicks",
            "steps",
            "step p50",
            "step p99",
            "tok/act",
            "total tok",
            "note",
        ];
        let rows = self
            .rows
            .iter()
            .map(|row| match &row.metrics {
                Some(GameMetrics::Balloons(metrics)) => {
                    let actions = metrics.pops + metrics.misses;
                    let divisor = step_divisor(row.steps, actions);
                    let (per_action, total) = token_cells(&row.tokens, divisor);
                    vec![
                        row.perception.as_str().to_owned(),
                        metrics.pops.to_string(),
                        metrics.misses.to_string(),
                        percent_text(metrics.miss_rate),
                        format!("{:.1}", metrics.pops_per_min),
                        ms_text(metrics.latency_mean),
                        ms_text(metrics.latency_p50),
                        ms_text(metrics.latency_p99),
                        actions.to_string(),
                        row.steps.to_string(),
                        ms_text(percentile(&row.step_latencies, 0.50)),
                        ms_text(percentile(&row.step_latencies, 0.99)),
                        per_action,
                        total,
                        row.error.clone().unwrap_or_else(|| format!("spawned {} elapsed {:.1}s", metrics.spawned, metrics.elapsed_s)),
                    ]
                }
                _ => error_row(row, headers.len()),
            })
            .collect();
        (headers, rows)
    }

    fn g2048_detail(&self) -> (Vec<&'static str>, Vec<Vec<String>>) {
        let headers = vec![
            "perception",
            "moves",
            "invalid",
            "invalid%",
            "invalid/step%",
            "moves/min",
            "score",
            "max tile",
            "first move",
            "interval p50",
            "steps",
            "steps/move",
            "step p50",
            "step p99",
            "tok/act",
            "total tok",
            "note",
        ];
        let rows = self
            .rows
            .iter()
            .map(|row| match &row.metrics {
                Some(GameMetrics::G2048(metrics)) => {
                    let divisor = step_divisor(row.steps, metrics.moves);
                    let (per_action, total) = token_cells(&row.tokens, divisor);
                    let invalid_per_step = if row.steps > 0 {
                        format!("{:.1}", metrics.invalid as f64 / row.steps as f64 * 100.0)
                    } else {
                        "-".into()
                    };
                    let steps_per_move = if metrics.moves > 0 && row.steps > 0 {
                        format!("{:.2}", row.steps as f64 / metrics.moves as f64)
                    } else {
                        "-".into()
                    };
                    vec![
                        row.perception.as_str().to_owned(),
                        metrics.moves.to_string(),
                        metrics.invalid.to_string(),
                        percent_text(metrics.invalid_rate),
                        invalid_per_step,
                        format!("{:.1}", metrics.moves_per_min),
                        metrics.score.to_string(),
                        metrics.max_tile.to_string(),
                        ms_text(metrics.first_move_ms),
                        ms_text(metrics.step_p50),
                        row.steps.to_string(),
                        steps_per_move,
                        ms_text(percentile(&row.step_latencies, 0.50)),
                        ms_text(percentile(&row.step_latencies, 0.99)),
                        per_action,
                        total,
                        row.error.clone().unwrap_or_else(|| format!("{} elapsed {:.1}s", metrics.ending, metrics.elapsed_s)),
                    ]
                }
                _ => error_row(row, headers.len()),
            })
            .collect();
        (headers, rows)
    }

    fn typing_detail(&self) -> (Vec<&'static str>, Vec<Vec<String>>) {
        let headers = vec![
            "perception",
            "WPM",
            "typing WPM",
            "acc%",
            "percept avg",
            "percept p50",
            "percept p99",
            "sentences",
            "typed/correct",
            "steps",
            "step p50",
            "step p99",
            "tok/act",
            "total tok",
            "note",
        ];
        let rows = self
            .rows
            .iter()
            .map(|row| match &row.metrics {
                Some(GameMetrics::Typing(metrics)) => {
                    let divisor = step_divisor(row.steps, metrics.sentences);
                    let (per_action, total) = token_cells(&row.tokens, divisor);
                    vec![
                        row.perception.as_str().to_owned(),
                        format!("{:.1}", metrics.wpm),
                        format!("{:.1}", metrics.typing_wpm),
                        percent_text(metrics.accuracy),
                        ms_text(metrics.perception_mean),
                        ms_text(metrics.perception_p50),
                        ms_text(metrics.perception_p99),
                        format!("{}/{}", metrics.completed, metrics.sentences),
                        format!("{}/{}", metrics.typed_chars, metrics.correct_chars),
                        row.steps.to_string(),
                        ms_text(percentile(&row.step_latencies, 0.50)),
                        ms_text(percentile(&row.step_latencies, 0.99)),
                        per_action,
                        total,
                        row.error.clone().unwrap_or_else(|| format!("elapsed {:.1}s", metrics.elapsed_s)),
                    ]
                }
                _ => error_row(row, headers.len()),
            })
            .collect();
        (headers, rows)
    }
}

fn error_row(row: &ModeRow, columns: usize) -> Vec<String> {
    let mut values = vec![row.perception.as_str().to_owned()];
    values.resize(columns.saturating_sub(1).max(1), "-".to_owned());
    values.push(row.error.clone().unwrap_or_else(|| "no metrics".to_owned()));
    values.resize(columns, "-".to_owned());
    values
}

fn step_divisor(steps: u64, actions: u64) -> u64 {
    if steps > 0 { steps } else { actions }
}

fn token_cells(tokens: &TokenUsage, actions: u64) -> (String, String) {
    let input = tokens.input;
    let output = tokens.output;
    let cached = tokens.cached;
    let any = input.is_some() || output.is_some() || cached.is_some();
    if !any {
        return ("-".into(), "-".into());
    }
    let total_in = input.unwrap_or(0);
    let total_out = output.unwrap_or(0);
    let total_cached = cached.unwrap_or(0);
    let total = total_in.saturating_add(total_out);
    let divisor = actions.max(1);
    let per_action = format!(
        "{}/{}/{}",
        total_in / divisor,
        total_out / divisor,
        total_cached / divisor
    );
    (per_action, format!("{total} ({} in, {} out, {} cached)", total_in, total_out, total_cached))
}

fn accuracy_text(correct: u64, total: u64) -> String {
    if total == 0 {
        "-".into()
    } else {
        format!("{:.1}", correct as f64 / total as f64 * 100.0)
    }
}

fn percent_text(value: Option<f64>) -> String {
    value.map_or_else(|| "-".into(), |value| format!("{value:.1}"))
}

fn ms_text(value: Option<f64>) -> String {
    value.map_or_else(|| "-".into(), |value| format!("{value:.1} ms"))
}

fn finite_or_zero(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

fn load_events(path: &Path) -> Result<Vec<Value>, String> {
    let file = File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let reader = BufReader::new(file);
    let mut events = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line.map_err(|error| format!("read {}: {error}", path.display()))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|error| format!("{}:{}: {error}", path.display(), index + 1))?;
        events.push(value);
    }
    if events.is_empty() {
        return Err(format!("{}: empty event log", path.display()));
    }
    Ok(events)
}

fn event_type(event: &Value) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}

fn event_t(event: &Value) -> f64 {
    event.get("t_ms").and_then(Value::as_f64).unwrap_or(0.0)
}

fn find_event<'a>(events: &'a [Value], kind: &str) -> Option<&'a Value> {
    events.iter().find(|event| event_type(event) == kind)
}

fn finish_event<'a>(events: &'a [Value], kind: &str) -> Result<&'a Value, String> {
    find_event(events, kind).ok_or_else(|| format!("missing {kind} event"))
}

fn elapsed_seconds(events: &[Value]) -> Result<f64, String> {
    let started = finish_event(events, "started")?;
    let finished = finish_event(events, "finished")?;
    let elapsed_ms = (event_t(finished) - event_t(started)).max(0.0);
    Ok(elapsed_ms / 1000.0)
}

fn percentile(values: &[f64], quantile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    let rank = (quantile * sorted.len() as f64).ceil() as usize;
    Some(sorted[rank.saturating_sub(1).min(sorted.len() - 1)])
}

fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        None
    } else {
        Some(values.iter().sum::<f64>() / values.len() as f64)
    }
}

pub fn parse_events(game: Game, events: &[Value]) -> Result<GameMetrics, String> {
    finish_event(events, "started")?;
    finish_event(events, "finished")?;
    match game {
        Game::Aim => parse_aim(events),
        Game::Balloons => parse_balloons(events),
        Game::G2048 => parse_2048(events),
        Game::Typing => parse_typing(events),
    }
}

fn parse_aim(events: &[Value]) -> Result<GameMetrics, String> {
    let elapsed_s = elapsed_seconds(events)?;
    let mut targets = 0u64;
    let mut hits = 0u64;
    let mut misses = 0u64;
    let mut current_target_ms: Option<f64> = None;
    let mut reactions = Vec::new();
    for event in events {
        match event_type(event) {
            "target" => {
                targets += 1;
                current_target_ms = event.get("t_ms").and_then(Value::as_f64);
            }
            "click" => {
                let hit = event.get("hit").and_then(Value::as_bool).unwrap_or(false);
                if hit {
                    let reaction = event
                        .get("reaction_ms")
                        .and_then(Value::as_f64)
                        .or_else(|| Some(event.get("t_ms")?.as_f64()? - current_target_ms?))
                        .filter(|ms| *ms >= 0.0)
                        .ok_or("missing or invalid hit reaction")?;
                    current_target_ms = None;
                    hits += 1;
                    reactions.push(reaction);
                } else {
                    misses += 1;
                }
            }
            _ => {}
        }
    }
    let hits_per_min = if elapsed_s > 0.0 {
        hits as f64 / elapsed_s * 60.0
    } else {
        0.0
    };
    Ok(GameMetrics::Aim(AimMetrics {
        targets,
        hits,
        misses,
        hits_per_min: finite_or_zero(hits_per_min),
        reaction_mean: mean(&reactions),
        reaction_p50: percentile(&reactions, 0.50),
        reaction_p99: percentile(&reactions, 0.99),
        elapsed_s,
    }))
}

fn parse_balloons(events: &[Value]) -> Result<GameMetrics, String> {
    let elapsed_s = elapsed_seconds(events)?;
    let mut spawns: BTreeMap<i64, f64> = BTreeMap::new();
    let mut spawned = 0u64;
    let mut pops = 0u64;
    let mut misses = 0u64;
    let mut latencies = Vec::new();
    for event in events {
        match event_type(event) {
            "spawn" => {
                spawned += 1;
                if let Some(id) = event.get("id").and_then(Value::as_i64) {
                    spawns.insert(id, event_t(event));
                }
            }
            "pop" => {
                pops += 1;
                let latency = event
                    .get("latency_ms")
                    .and_then(Value::as_f64)
                    .or_else(|| {
                        event
                            .get("id")
                            .and_then(Value::as_i64)
                            .and_then(|id| spawns.get(&id))
                            .map(|spawn| (event_t(event) - spawn).max(0.0))
                    })
                    .or_else(|| {
                        event
                            .get("spawn_ms")
                            .and_then(Value::as_f64)
                            .map(|spawn| (event_t(event) - spawn).max(0.0))
                    })
                    .unwrap_or(0.0)
                    .max(0.0);
                latencies.push(latency);
            }
            "miss" => misses += 1,
            _ => {}
        }
    }
    let clicks = pops + misses;
    let pops_per_min = if elapsed_s > 0.0 {
        pops as f64 / elapsed_s * 60.0
    } else {
        0.0
    };
    let miss_rate = if clicks > 0 {
        Some(misses as f64 / clicks as f64 * 100.0)
    } else {
        None
    };
    Ok(GameMetrics::Balloons(BalloonMetrics {
        spawned,
        pops,
        misses,
        pops_per_min: finite_or_zero(pops_per_min),
        miss_rate,
        latency_mean: mean(&latencies),
        latency_p50: percentile(&latencies, 0.50),
        latency_p99: percentile(&latencies, 0.99),
        elapsed_s,
    }))
}

fn parse_2048(events: &[Value]) -> Result<GameMetrics, String> {
    let elapsed_s = elapsed_seconds(events)?;
    let started_t = find_event(events, "started").map(event_t).unwrap_or(0.0);
    let mut moves = 0u64;
    let mut valid = 0u64;
    let mut invalid = 0u64;
    let mut score = 0u64;
    let mut max_tile = 0u64;
    let mut ending = "duration".to_owned();
    let mut move_times = Vec::new();
    for event in events {
        match event_type(event) {
            "move" => {
                moves += 1;
                move_times.push(event_t(event));
                if event.get("valid").and_then(Value::as_bool).unwrap_or(false) {
                    valid += 1;
                } else {
                    invalid += 1;
                }
                if let Some(value) = event.get("score").and_then(Value::as_u64) {
                    score = value;
                }
                if let Some(value) = event.get("max_tile").and_then(Value::as_u64) {
                    max_tile = value;
                }
            }
            "finished" => {
                if let Some(value) = event.get("score").and_then(Value::as_u64) {
                    score = value;
                }
                if let Some(value) = event.get("max_tile").and_then(Value::as_u64) {
                    max_tile = value;
                }
                if let Some(value) = event.get("ending").and_then(Value::as_str) {
                    ending = value.to_owned();
                }
            }
            _ => {}
        }
    }
    let moves_per_min = if elapsed_s > 0.0 {
        moves as f64 / elapsed_s * 60.0
    } else {
        0.0
    };
    let invalid_rate = if moves > 0 {
        Some(invalid as f64 / moves as f64 * 100.0)
    } else {
        None
    };
    let first_move_ms = move_times.first().map(|first| (first - started_t).max(0.0));
    let mut intervals = Vec::new();
    for pair in move_times.windows(2) {
        intervals.push((pair[1] - pair[0]).max(0.0));
    }
    Ok(GameMetrics::G2048(Moves2048 {
        moves,
        valid,
        invalid,
        moves_per_min: finite_or_zero(moves_per_min),
        invalid_rate,
        score,
        max_tile,
        ending,
        first_move_ms,
        step_p50: percentile(&intervals, 0.50),
        elapsed_s,
    }))
}

#[derive(Clone, Debug)]
struct TypingSegment {
    sentence: String,
    shown_ms: f64,
    first_input_ms: Option<f64>,
    last_input_ms: Option<f64>,
    typed: String,
    done_ms: Option<f64>,
    completed: bool,
}

fn parse_typing(events: &[Value]) -> Result<GameMetrics, String> {
    let elapsed_s = elapsed_seconds(events)?;
    let mut segments: Vec<TypingSegment> = Vec::new();
    let mut current: Option<usize> = None;
    for event in events {
        let t = event_t(event);
        match event_type(event) {
            "sentence_shown" => {
                let sentence = event
                    .get("sentence")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                segments.push(TypingSegment {
                    sentence,
                    shown_ms: t,
                    first_input_ms: None,
                    last_input_ms: None,
                    typed: String::new(),
                    done_ms: None,
                    completed: false,
                });
                current = Some(segments.len() - 1);
            }
            "input" => {
                let index = current;
                let Some(index) = index.or_else(|| {
                    segments
                        .iter()
                        .rposition(|segment| !segment.completed)
                }) else {
                    continue;
                };
                let typed = event
                    .get("typed")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let segment = &mut segments[index];
                if !typed.is_empty() {
                    if segment.first_input_ms.is_none() {
                        segment.first_input_ms = Some(t);
                    }
                    segment.last_input_ms = Some(t);
                }
                segment.typed = typed;
            }
            "sentence_done" => {
                let index = current.or_else(|| {
                    segments
                        .iter()
                        .rposition(|segment| !segment.completed)
                });
                if let Some(index) = index
                    && let Some(segment) = segments.get_mut(index)
                {
                    segment.completed = true;
                    segment.done_ms = Some(t);
                    if let Some(typed) = event.get("typed").and_then(Value::as_str) {
                        segment.typed = typed.to_owned();
                    }
                    if segment.first_input_ms.is_none() && !segment.typed.is_empty() {
                        segment.first_input_ms = Some(t);
                    }
                    if segment.last_input_ms.is_none() && !segment.typed.is_empty() {
                        segment.last_input_ms = Some(t);
                    }
                }
            }
            _ => {}
        }
    }
    let mut completed = 0u64;
    let mut typed_chars = 0u64;
    let mut correct_chars = 0u64;
    let mut perceptions = Vec::new();
    let mut e2e_ms = 0.0f64;
    let mut typing_ms = 0.0f64;
    let mut sentences = 0u64;
    for segment in &segments {
        if segment.typed.is_empty() && !segment.completed {
            continue;
        }
        sentences += 1;
        if segment.completed {
            completed += 1;
        }
        let typed_count = segment.typed.chars().count() as u64;
        let correct_count = segment
            .sentence
            .chars()
            .zip(segment.typed.chars())
            .filter(|(expected, typed)| expected == typed)
            .count() as u64;
        typed_chars += typed_count;
        correct_chars += correct_count;
        let end_ms = segment
            .done_ms
            .or(segment.last_input_ms)
            .unwrap_or(segment.shown_ms);
        e2e_ms += (end_ms - segment.shown_ms).max(0.0);
        if let Some(first) = segment.first_input_ms {
            perceptions.push((first - segment.shown_ms).max(0.0));
        }
        if let (Some(first), Some(last)) = (segment.first_input_ms, segment.last_input_ms) {
            typing_ms += (last - first).max(0.0);
        }
    }
    let wpm = if e2e_ms > 0.0 {
        correct_chars as f64 / 5.0 / (e2e_ms / 60_000.0)
    } else {
        0.0
    };
    let typing_wpm = if typing_ms > 0.0 {
        correct_chars as f64 / 5.0 / (typing_ms / 60_000.0)
    } else {
        0.0
    };
    let accuracy = if typed_chars > 0 {
        Some(correct_chars as f64 / typed_chars as f64 * 100.0)
    } else {
        None
    };
    Ok(GameMetrics::Typing(TypingMetrics {
        sentences,
        completed,
        typed_chars,
        correct_chars,
        wpm: finite_or_zero(wpm),
        typing_wpm: finite_or_zero(typing_wpm),
        accuracy,
        perception_mean: mean(&perceptions),
        perception_p50: percentile(&perceptions, 0.50),
        perception_p99: percentile(&perceptions, 0.99),
        elapsed_s,
    }))
}

pub fn agent_model() -> Result<String, String> {
    let model = std::env::var(MODEL_ENV)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            format!(
                "set {MODEL_ENV}=opencode/<free model>; agent bench runs opencode free models only and does not run local Gemma"
            )
        })?;
    validate_model(&model)
}

pub fn validate_model(model: &str) -> Result<String, String> {
    let model = model.trim();
    let opencode = model.starts_with("opencode/") || model.starts_with("opencode-go/");
    if !opencode || !model.ends_with("-free") {
        return Err(format!(
            "{model} is not an opencode free model; agent bench runs opencode/*-free only"
        ));
    }
    Ok(model.to_owned())
}

pub fn parse_perceptions(value: Option<&str>) -> Result<Vec<Perception>, String> {
    let value = value.unwrap_or("both").trim();
    match value {
        "a11y" => Ok(vec![Perception::A11y]),
        "pixels" => Ok(vec![Perception::Pixels]),
        "both" | "" => Ok(vec![Perception::A11y, Perception::Pixels]),
        other => Err(format!(
            "invalid {PERCEPTION_ENV}={other:?}; use a11y, pixels or both"
        )),
    }
}

pub fn seed_for(game: Game) -> u64 {
    std::env::var(SEED_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or_else(|| game.default_seed())
}

pub fn agent_skip_reason() -> Option<String> {
    if let Err(reason) = sandbox_guard(std::env::var(SANDBOX_ENV).ok().as_deref()) {
        return Some(reason.into());
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .filter(|value| !value.is_empty())
        .is_none()
    {
        return Some("HYPRLAND_INSTANCE_SIGNATURE not set".into());
    }
    if let Err(error) = lupa_hands::resolve_socket_path() {
        return Some(format!("plugin socket missing: {error}"));
    }
    if let Err(error) = agent_model() {
        return Some(error);
    }
    if let Err(error) = parse_perceptions(std::env::var(PERCEPTION_ENV).ok().as_deref()) {
        return Some(error);
    }
    for tool in ["python3", "yudae", "hyprctl"] {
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

fn harness_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("games").join("harness.py")
}

fn cmd_socket_from_env() -> Option<PathBuf> {
    std::env::var_os(CMD_SOCKET_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn write_cmd_line(line: &str) -> Result<(), String> {
    let path = cmd_socket_from_env()
        .ok_or_else(|| format!("{CMD_SOCKET_ENV} is not set"))?;
    let mut stream = UnixStream::connect(&path)
        .map_err(|error| format!("connect {}: {error}", path.display()))?;
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|error| format!("write {}: {error}", path.display()))
}

fn stop_lupa() {
    if cmd_socket_from_env().is_some() {
        let _ = write_cmd_line(r#"{"stop":true}"#);
        return;
    }
    let _ = Command::new("yudae")
        .args(["call", "lupa", "stop", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn hyprclients() -> Result<Vec<Value>, String> {
    let raw = hyprctl(&["-j", "clients"])?;
    let value: Value =
        serde_json::from_str(&raw).map_err(|error| format!("hyprctl clients json: {error}"))?;
    Ok(value.as_array().cloned().unwrap_or_default())
}

fn wait_window(pid: u32, timeout: Duration) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(clients) = hyprclients()
            && let Some(address) = clients.iter().find_map(|client| {
                let client_pid = client.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
                let mapped = client.get("mapped").and_then(Value::as_bool).unwrap_or(true);
                let address = client.get("address").and_then(Value::as_str);
                (client_pid == pid && mapped).then(|| address.map(str::to_owned)).flatten()
            })
        {
            return Ok(address);
        }
        if Instant::now() >= deadline {
            return Err(format!("game window for pid {pid} did not appear"));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn log_started(path: &Path) -> bool {
    let Ok(body) = fs::read_to_string(path) else {
        return false;
    };
    body.lines().any(|line| {
        line.contains("\"type\":\"started\"")
    })
}

fn wait_started(path: &Path, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        if log_started(path) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("game did not write started event: {}", path.display()));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn focus_window(address: &str) -> Result<(), String> {
    let code = format!("hl.dsp.focus({{window=\"address:{address}\"}})");
    hyprctl(&["dispatch", &code])?;
    Ok(())
}

fn send_request(request: &str) -> Result<(), String> {
    if cmd_socket_from_env().is_some() {
        let line = serde_json::json!({ "send": request }).to_string();
        return write_cmd_line(&line);
    }
    let status = Command::new("yudae")
        .args(["call", "lupa", "send", request])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("yudae call lupa send: {error}"))?;
    if !status.success() {
        return Err(format!("yudae call lupa send failed for {request:?}"));
    }
    Ok(())
}

fn wait_child(child: &mut Child, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!("game exited with {status}"));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("game timeout".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("wait game: {error}")),
        }
    }
}

fn app_log_path() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".cache")
        });
    base.join("lupa").join("lupa.log")
}

fn app_log_offset(path: &Path) -> u64 {
    fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

fn read_app_log(path: &Path, offset: u64) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let start = if len < offset { 0 } else { offset };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut text = String::new();
    let _ = file.read_to_string(&mut text);
    text
}

fn log_excerpt(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let start = lines.len().saturating_sub(6);
    let excerpt = lines[start..].join(" | ");
    excerpt.chars().take(900).collect()
}

fn parse_agent_log(text: &str) -> AgentLog {
    let mut log = AgentLog::default();
    let mut steps_by_agent: BTreeMap<String, u32> = BTreeMap::new();
    let mut input = 0u64;
    let mut output = 0u64;
    let mut cached = 0u64;
    let mut saw_tokens = false;
    for line in text.lines() {
        let Some(agent_pos) = line.find("agent ") else {
            continue;
        };
        let rest = &line[agent_pos + "agent ".len()..];
        let agent_id = rest.split_whitespace().next().unwrap_or("").to_owned();
        let Some(step_pos) = rest.find(" step ") else {
            continue;
        };
        let step_rest = &rest[step_pos + " step ".len()..];
        let step = step_rest
            .split_whitespace()
            .next()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0);
        let Some(lat_pos) = line.find(" latency_ms=") else {
            continue;
        };
        let latency = line[lat_pos + " latency_ms=".len()..]
            .split_whitespace()
            .next()
            .and_then(|value| value.parse::<f64>().ok());
        let Some(latency) = latency else {
            continue;
        };
        let is_action = line.contains(" action ");
        let is_error = line.contains(" error ");
        if !is_action && !is_error {
            continue;
        }
        log.latencies.push(latency);
        if step > 0 && !agent_id.is_empty() {
            let entry = steps_by_agent.entry(agent_id).or_insert(0);
            if step > *entry {
                *entry = step;
            }
        }
        if is_error {
            let reason = line[..lat_pos]
                .split_once(" error ")
                .map(|(_, reason)| reason.trim().to_owned())
                .unwrap_or_else(|| "agent error".to_owned());
            log.errors.push(reason);
            continue;
        }
        if let Some(tok_pos) = line.find(" tokens input=") {
            let tok_rest = &line[tok_pos + " tokens input=".len()..];
            let mut pieces = tok_rest.split_whitespace();
            if let Some(in_text) = pieces.next()
                && let Ok(in_value) = in_text.parse::<u64>()
            {
                let mut out_value = 0u64;
                let mut cached_value = 0u64;
                for piece in pieces {
                    if let Some(value) = piece.strip_prefix("output=")
                        && let Ok(parsed) = value.parse::<u64>()
                    {
                        out_value = parsed;
                    } else if let Some(value) = piece.strip_prefix("cached=")
                        && let Ok(parsed) = value.parse::<u64>()
                    {
                        cached_value = parsed;
                    }
                }
                input = input.saturating_add(in_value);
                output = output.saturating_add(out_value);
                cached = cached.saturating_add(cached_value);
                saw_tokens = true;
            }
        }
    }
    log.steps = steps_by_agent.values().map(|value| u64::from(*value)).sum();
    if saw_tokens {
        log.tokens = TokenUsage {
            input: Some(input),
            output: Some(output),
            cached: Some(cached),
        };
    }
    log
}

fn run_game_session(
    game: Game,
    perception: Perception,
    log_path: &Path,
) -> Result<(GameMetrics, AgentLog), String> {
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::remove_file(log_path);
    let seed = seed_for(game);
    let mut command = Command::new("python3");
    command
        .arg(harness_script())
        .arg(game.harness_name())
        .arg("--log")
        .arg(log_path)
        .arg("--seed")
        .arg(seed.to_string())
        .arg("--duration")
        .arg(GAME_SECONDS.to_string())
        .arg("--perception")
        .arg(perception.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("spawn game {}: {error}", game.harness_name()))?;
    let pid = child.id();
    let app_log = app_log_path();
    let mut app_log_start = app_log_offset(&app_log);
    let result = (|| -> Result<(GameMetrics, AgentLog), String> {
        let address = wait_window(pid, Duration::from_secs(15))?;
        wait_started(log_path, Duration::from_secs(5))?;
        focus_window(&address)?;
        thread::sleep(Duration::from_millis(500));
        app_log_start = app_log_offset(&app_log);
        send_request(game.request())?;
        wait_child(&mut child, Duration::from_secs_f64(GAME_SECONDS + 45.0))?;
        let events = load_events(log_path)?;
        let metrics = parse_events(game, &events)?;
        let log_text = read_app_log(&app_log, app_log_start);
        let log = parse_agent_log(&log_text);
        Ok((metrics, log))
    })();
    let result = match result {
        Ok(value) => Ok(value),
        Err(error) => {
            let excerpt = log_excerpt(&read_app_log(&app_log, app_log_start));
            let error = if excerpt.is_empty() {
                error
            } else {
                format!("{error}; app log: {excerpt}")
            };
            Err(error)
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    stop_lupa();
    result
}

pub fn measure_game(game: Game) -> AgentGameResults {
    let model = agent_model();
    let perceptions = match parse_perceptions(std::env::var(PERCEPTION_ENV).ok().as_deref()) {
        Ok(perceptions) => perceptions,
        Err(error) => {
            return AgentGameResults {
                game,
                model,
                rows: Vec::new(),
                error: Some(error),
            };
        }
    };
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    for perception in perceptions {
        let log_path = std::env::temp_dir().join(format!(
            "lupa-agent-{}-{}-{}-{}.jsonl",
            std::process::id(),
            game.harness_name(),
            perception.as_str(),
            seed_for(game)
        ));
        match run_game_session(game, perception, &log_path) {
            Ok((metrics, log)) => rows.push(ModeRow {
                perception,
                metrics: Some(metrics),
                tokens: log.tokens,
                steps: log.steps,
                step_latencies: log.latencies,
                agent_errors: log.errors,
                error: None,
                log_path,
            }),
            Err(error) => {
                errors.push(format!("{}: {error}", perception.as_str()));
                rows.push(ModeRow {
                    perception,
                    metrics: None,
                    tokens: TokenUsage::default(),
                    steps: 0,
                    step_latencies: Vec::new(),
                    agent_errors: Vec::new(),
                    error: Some(error),
                    log_path,
                });
            }
        }
    }
    AgentGameResults {
        game,
        model,
        rows,
        error: if errors.is_empty() {
            None
        } else {
            Some(errors.join("; "))
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn score(game: Game, metrics: Vec<Option<GameMetrics>>) -> f64 {
        let rows = [Perception::A11y, Perception::Pixels]
            .into_iter()
            .zip(metrics)
            .map(|(perception, metrics)| ModeRow {
                perception,
                metrics,
                tokens: TokenUsage::default(),
                steps: 0,
                step_latencies: vec![],
                agent_errors: vec![],
                error: None,
                log_path: PathBuf::new(),
            })
            .collect();
        AgentGameResults { game, model: Ok("test".into()), rows, error: None }.primary()
    }

    #[test]
    fn gate_2048_measures_per_planner_decision_against_baselines() {
        let row = |perception, steps, moves, invalid| ModeRow {
            perception,
            metrics: Some(GameMetrics::G2048(Moves2048 {
                moves,
                valid: moves.saturating_sub(invalid),
                invalid,
                moves_per_min: 0.0,
                invalid_rate: None,
                score: 0,
                max_tile: 0,
                ending: "duration".into(),
                first_move_ms: None,
                step_p50: None,
                elapsed_s: 60.0,
            })),
            tokens: TokenUsage::default(),
            steps,
            step_latencies: vec![],
            agent_errors: vec![],
            error: None,
            log_path: PathBuf::new(),
        };
        let results = |rows: Vec<ModeRow>| AgentGameResults {
            game: Game::G2048,
            model: Ok("test".into()),
            rows,
            error: None,
        };
        let baseline_a11y = results(vec![row(Perception::A11y, 21, 21, 4)]);
        assert!((baseline_a11y.retention_2048_steps() - 100.0).abs() < 1e-9);
        assert!((baseline_a11y.retention_2048_invalid() - 100.0).abs() < 1e-9);
        assert!((baseline_a11y.valid_2048() - 17.0).abs() < 1e-9);
        let baseline_pixels = results(vec![row(Perception::Pixels, 19, 18, 1)]);
        assert!((baseline_pixels.valid_2048() - 17.0).abs() < 1e-9);
        let stalled = results(vec![
            row(Perception::A11y, 21, 21, 4),
            row(Perception::Pixels, 2, 2, 1),
        ]);
        assert!((stalled.valid_2048() - 1.0).abs() < 1e-9);
        let slow_a11y = results(vec![row(Perception::A11y, 15, 15, 0)]);
        assert!((slow_a11y.retention_2048_steps() - 100.0).abs() < 1e-9);
        assert!(slow_a11y.retention_2048_invalid() > 100.0);
        let wasted_a11y = results(vec![row(Perception::A11y, 4, 2, 0)]);
        assert!((wasted_a11y.retention_2048_steps() - 50.0).abs() < 1e-9);
        assert!((baseline_pixels.retention_2048_steps() - 100.0).abs() < 1e-9);
        assert!((baseline_pixels.retention_2048_invalid() - 100.0).abs() < 1e-9);
        let slow_pixels = results(vec![row(Perception::Pixels, 2, 2, 0)]);
        assert!(slow_pixels.retention_2048_steps() > 100.0);
        assert!(slow_pixels.retention_2048_invalid() > 100.0);
        let worst_mode = results(vec![
            row(Perception::A11y, 21, 21, 4),
            row(Perception::Pixels, 4, 2, 0),
        ]);
        assert!((worst_mode.retention_2048_steps() - 19.0 / 18.0 / 2.0 * 100.0).abs() < 1e-9);
    }

    #[test]
    fn aim_checks_every_mode_before_reporting_worst_rate() {
        let aim = |hits, misses, reaction_p50| {
            Some(GameMetrics::Aim(AimMetrics {
                targets: hits,
                hits,
                misses,
                hits_per_min: hits as f64,
                reaction_mean: None,
                reaction_p50,
                reaction_p99: None,
                elapsed_s: 60.0,
            }))
        };
        let fast = aim(400, 0, Some(100.0));
        let run = |other| score(Game::Aim, vec![fast.clone(), other]);
        assert_eq!(run(aim(323, 17, Some(177.9))), 323.0);
        assert_eq!(run(aim(323, 18, Some(177.9))), 0.0);
        assert_eq!(run(aim(323, 0, Some(178.0))), 0.0);
        assert_eq!(run(aim(323, 0, None)), 0.0);
        assert_eq!(run(None), 0.0);
    }

    #[test]
    fn aim_metrics_match_skydive_rules() {
        let events = vec![
            json!({"t_ms": 0.0, "type": "started", "game": "aim"}),
            json!({"t_ms": 0.0, "type": "target", "index": 1, "row": 1, "col": 1}),
            json!({"t_ms": 200.0, "type": "click", "hit": true, "reaction_ms": 200.0}),
            json!({"t_ms": 200.0, "type": "target", "index": 2, "row": 2, "col": 2}),
            json!({"t_ms": 300.0, "type": "click", "hit": false, "reaction_ms": 100.0}),
            json!({"t_ms": 500.0, "type": "click", "hit": true, "reaction_ms": 300.0}),
            json!({"t_ms": 60000.0, "type": "finished", "hits": 2, "misses": 1}),
        ];
        let GameMetrics::Aim(metrics) = parse_events(Game::Aim, &events).unwrap() else {
            panic!("aim metrics");
        };
        assert_eq!(metrics.hits, 2);
        assert_eq!(metrics.misses, 1);
        assert_eq!(metrics.targets, 2);
        assert!((metrics.hits_per_min - 2.0).abs() < 1e-9);
        assert!((metrics.reaction_mean.unwrap() - 250.0).abs() < 1e-9);
        assert!((metrics.reaction_p50.unwrap() - 200.0).abs() < 1e-9);
        assert!((metrics.reaction_p99.unwrap() - 300.0).abs() < 1e-9);
    }

    #[test]
    fn balloon_metrics_use_spawn_and_miss_events() {
        let events = vec![
            json!({"t_ms": 0.0, "type": "started", "game": "balloons"}),
            json!({"t_ms": 0.0, "type": "spawn", "id": 1}),
            json!({"t_ms": 500.0, "type": "pop", "id": 1, "latency_ms": 500.0}),
            json!({"t_ms": 600.0, "type": "miss", "x": 1.0, "y": 2.0}),
            json!({"t_ms": 6000.0, "type": "finished", "pops": 1, "misses": 1}),
        ];
        let GameMetrics::Balloons(metrics) = parse_events(Game::Balloons, &events).unwrap() else {
            panic!("balloon metrics");
        };
        assert_eq!(metrics.pops, 1);
        assert_eq!(metrics.misses, 1);
        assert!((metrics.pops_per_min - 10.0).abs() < 1e-9);
        assert!((metrics.miss_rate.unwrap() - 50.0).abs() < 1e-9);
        assert!((metrics.latency_p50.unwrap() - 500.0).abs() < 1e-9);
    }

    #[test]
    fn game_2048_metrics_track_invalid_rate_and_score() {
        let events = vec![
            json!({"t_ms": 0.0, "type": "started", "game": "2048"}),
            json!({"t_ms": 1000.0, "type": "move", "direction": "left", "valid": true, "score": 4, "max_tile": 4}),
            json!({"t_ms": 2500.0, "type": "move", "direction": "left", "valid": false, "score": 4, "max_tile": 4}),
            json!({"t_ms": 4000.0, "type": "move", "direction": "down", "valid": true, "score": 12, "max_tile": 8}),
            json!({"t_ms": 4000.0, "type": "finished", "score": 12, "max_tile": 8, "ending": "game_over"}),
        ];
        let GameMetrics::G2048(metrics) = parse_events(Game::G2048, &events).unwrap() else {
            panic!("2048 metrics");
        };
        assert_eq!(metrics.moves, 3);
        assert_eq!(metrics.valid, 2);
        assert_eq!(metrics.invalid, 1);
        assert!((metrics.moves_per_min - 45.0).abs() < 1e-9);
        assert!((metrics.invalid_rate.unwrap() - 33.333333).abs() < 1e-4);
        assert_eq!(metrics.score, 12);
        assert_eq!(metrics.max_tile, 8);
        assert_eq!(metrics.ending, "game_over");
        assert!((metrics.first_move_ms.unwrap() - 1000.0).abs() < 1e-9);
        assert!((metrics.step_p50.unwrap() - 1500.0).abs() < 1e-9);
    }

    #[test]
    fn typing_metrics_separate_perception_and_wpm() {
        let events = vec![
            json!({"t_ms": 0.0, "type": "started", "game": "typing"}),
            json!({"t_ms": 0.0, "type": "sentence_shown", "index": 1, "sentence": "abc"}),
            json!({"t_ms": 1000.0, "type": "first_key", "index": 1, "latency_ms": 1000.0}),
            json!({"t_ms": 1000.0, "type": "input", "index": 1, "typed": "a"}),
            json!({"t_ms": 2000.0, "type": "input", "index": 1, "typed": "abc"}),
            json!({"t_ms": 2000.0, "type": "sentence_done", "index": 1, "typed": "abc", "correct_chars": 3}),
            json!({"t_ms": 2000.0, "type": "finished", "completed": 1}),
        ];
        let GameMetrics::Typing(metrics) = parse_events(Game::Typing, &events).unwrap() else {
            panic!("typing metrics");
        };
        assert_eq!(metrics.sentences, 1);
        assert_eq!(metrics.completed, 1);
        assert_eq!(metrics.correct_chars, 3);
        assert_eq!(metrics.typed_chars, 3);
        assert!((metrics.accuracy.unwrap() - 100.0).abs() < 1e-9);
        assert!((metrics.wpm - 18.0).abs() < 1e-9);
        assert!((metrics.typing_wpm - 36.0).abs() < 1e-9);
        assert!((metrics.perception_mean.unwrap() - 1000.0).abs() < 1e-9);
        let typing = |accuracy| Some(GameMetrics::Typing(TypingMetrics {
            accuracy,
            wpm: 121.0,
            ..metrics.clone()
        }));
        let run = |accuracy| score(Game::Typing, vec![typing(accuracy), typing(Some(100.0))]);
        assert_eq!(run(Some(99.0)), 121.0);
        assert_eq!(run(Some(98.99)), 0.0);
        assert_eq!(run(None), 0.0);
    }

    #[test]
    fn perception_modes_parse_from_env_value() {
        assert_eq!(parse_perceptions(None).unwrap(), vec![Perception::A11y, Perception::Pixels]);
        assert_eq!(parse_perceptions(Some("a11y")).unwrap(), vec![Perception::A11y]);
        assert_eq!(parse_perceptions(Some("pixels")).unwrap(), vec![Perception::Pixels]);
        assert!(parse_perceptions(Some("both")).is_ok());
        assert!(parse_perceptions(Some("smell")).is_err());
    }

    #[test]
    fn free_model_gate_accepts_only_opencode_free_ids() {
        assert_eq!(
            validate_model("opencode/nemotron-3.5-super-vl-free").unwrap(),
            "opencode/nemotron-3.5-super-vl-free"
        );
        assert_eq!(
            validate_model("opencode-go/subq-savant-1.4-free").unwrap(),
            "opencode-go/subq-savant-1.4-free"
        );
        assert!(validate_model("opencode/deepseek-v4.1-flash").is_err());
        assert!(validate_model("openai/gpt-5").is_err());
    }

    #[test]
    fn game_requests_are_exact_normal_path_phrases() {
        assert_eq!(Game::Aim.request(), "play the aim game for 60 seconds");
        assert_eq!(
            Game::Balloons.request(),
            "play the balloons game for 60 seconds"
        );
        assert_eq!(Game::G2048.request(), "play the 2048 game for 60 seconds");
        assert_eq!(Game::Typing.request(), "play the typing game for 60 seconds");
    }

    #[test]
    fn agent_log_parses_steps_tokens_and_latency() {
        let text = concat!(
            "1797548377 123 agent 128 step 1 action Click { element: 9 } latency_ms=412 tokens input=1200 output=8 cached=600\n",
            "1797548378 123 agent 128 step 2 error backend down latency_ms=1000\n",
            "1797548379 123 agent 128 step 2 action Key { modifiers: [], key: \"left\" } latency_ms=350 tokens input=1210 output=4 cached=1200\n",
        );
        let log = parse_agent_log(text);
        assert_eq!(log.steps, 2);
        assert_eq!(
            log.tokens,
            TokenUsage {
                input: Some(2410),
                output: Some(12),
                cached: Some(1800),
            }
        );
        assert_eq!(log.latencies, vec![412.0, 1000.0, 350.0]);
        assert_eq!(log.errors, vec!["backend down".to_owned()]);
    }

    #[test]
    fn token_cells_display_unknown_as_dash_and_known_per_action() {
        let unknown = TokenUsage::default();
        assert_eq!(token_cells(&unknown, 3), ("-".into(), "-".into()));
        let known = TokenUsage {
            input: Some(300),
            output: Some(60),
            cached: Some(150),
        };
        let (per_action, total) = token_cells(&known, 3);
        assert_eq!(per_action, "100/20/50");
        assert!(total.contains("360"));
        assert!(total.contains("cached"));
    }
}
