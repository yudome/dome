use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Skip, SuiteOutput, SuiteResult};
use lupa_engine::{
    EngineClient, EngineConfig, EngineEvent, EngineServer, Events, RealProvider, ServerHandle,
};
use lupa_eyes::{Ep, Rgba};

use crate::dataset::grounding::{Benchmark, GroundingItem};
use crate::dataset::grounding_mix::{self, MixItem, MixSet};
use crate::dataset::{grounding_cache, root};

const GEMMA_PROMPT_VERSION: &str = "lupa-mind-grounding-v1";
const UIVENUS_PROMPT_VERSION: &str = "ui-venus-1.5-2b-grounding-v1";
const DECODE_MAX_TOKENS: u32 = 256;
const MIX_BASE_SCALE: f32 = 0.0;
const MIX_ROUTE_SCALE: f32 = 1.0;
pub(crate) fn decode_config(max_tokens: u32) -> String {
    format!(
        "temperature=0,top_p=1,top_k=1,seed=1,max_tokens={max_tokens},cache_prompt=false,stream=false,thinking=false"
    )
}
const GEMMA_DEFAULT_IMAGE_MAX_TOKENS: u32 = 560;
const GEMMA_MODEL_IMAGE_MIN_TOKENS: u32 = 70;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelKind {
    Gemma,
    UiVenus,
}

impl ModelKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Gemma => "gemma",
            Self::UiVenus => "uivenus",
        }
    }

    const fn prompt_version(self) -> &'static str {
        match self {
            Self::Gemma => GEMMA_PROMPT_VERSION,
            Self::UiVenus => UIVENUS_PROMPT_VERSION,
        }
    }

    fn parse(self, text: &str) -> Parsed {
        match self {
            Self::Gemma => match lupa_mind::grounding::parse(text) {
                Some(point) => Parsed::Point {
                    x: f64::from(point.x) / 1000.0,
                    y: f64::from(point.y) / 1000.0,
                },
                None => Parsed::ParseFail,
            },
            Self::UiVenus => parse_uivenus(text),
        }
    }
}

pub(crate) struct ModelSpec {
    pub(crate) kind: ModelKind,
    pub(crate) model_path: PathBuf,
    pub(crate) mmproj_path: PathBuf,
    image_max_tokens: Option<u32>,
    n_batch: Option<u32>,
    n_ubatch: Option<u32>,
}

fn selected_kinds() -> Result<Vec<ModelKind>, String> {
    let raw = env::var("LUPA_EVAL_GROUNDING_MODELS")
        .unwrap_or_else(|_| "gemma,uivenus".to_string());
    let mut kinds = Vec::new();
    for part in raw.split(',') {
        let label = part.trim().to_ascii_lowercase();
        if label.is_empty() {
            continue;
        }
        let kind = match label.as_str() {
            "gemma" => ModelKind::Gemma,
            "uivenus" | "ui-venus" | "ui_venus" => ModelKind::UiVenus,
            other => return Err(format!("unknown grounding model: {other}")),
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() {
        return Err("no grounding models selected".to_string());
    }
    Ok(kinds)
}

pub(crate) fn model_spec(kind: ModelKind) -> ModelSpec {
    match kind {
        ModelKind::Gemma => {
            let export = lupa_core::paths::train().join("gemma/runs/export/gemma-4-E2B-it-lupa-Q4_0.gguf");
            let default_model = if export.is_file() {
                export
            } else {
                lupa_core::paths::models().join("omni/gemma-4-E2B-it-Q4_0.gguf")
            };
            let model_path = env::var_os("LUPA_EVAL_GEMMA_GGUF")
                .map(PathBuf::from)
                .unwrap_or(default_model);
            let mmproj_path = env::var_os("LUPA_EVAL_GEMMA_MMPROJ")
                .map(PathBuf::from)
                .unwrap_or_else(|| lupa_core::paths::models().join("omni/mmproj-gemma-4-E2B-it-Q8_0.gguf"));
            let omni = lupa_omni::Config::default();
            let image_max_tokens = u32::try_from(omni.image_max_tokens)
                .ok()
                .filter(|value| *value > 0)
                .unwrap_or(GEMMA_DEFAULT_IMAGE_MAX_TOKENS);
            ModelSpec {
                kind,
                model_path,
                mmproj_path,
                image_max_tokens: Some(image_max_tokens),
                n_batch: Some(omni.n_batch),
                n_ubatch: Some(omni.n_ubatch),
            }
        }
        ModelKind::UiVenus => {
            let base = lupa_core::paths::models().join("llm/ui-venus-1.5-2b");
            let model_path = env::var_os("LUPA_EVAL_UIVENUS_GGUF")
                .map(PathBuf::from)
                .unwrap_or_else(|| base.join("UI-Venus-1.5-2B.Q4_K_M.gguf"));
            let mmproj_path = env::var_os("LUPA_EVAL_UIVENUS_MMPROJ")
                .map(PathBuf::from)
                .unwrap_or_else(|| base.join("UI-Venus-1.5-2B.mmproj-f16.gguf"));
            ModelSpec {
                kind,
                model_path,
                mmproj_path,
                image_max_tokens: None,
                n_batch: None,
                n_ubatch: None,
            }
        }
    }
}

fn prompt_for(kind: ModelKind, instruction: &str) -> String {
    match kind {
        ModelKind::Gemma => lupa_mind::grounding::prompt(instruction),
        ModelKind::UiVenus => {
            let inst = instruction.strip_suffix('.').unwrap_or(instruction);
            format!(
                "Output the center point of the position corresponding to the following instruction: \n\
                 {inst}. \n\n\
                 The output should just be the coordinates of a point, in the format [x,y]. \
                 Additionally, if the task is infeasible (e.g., the task is not related to the image), \
                 the output should be [-1,-1]."
            )
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Parsed {
    Point { x: f64, y: f64 },
    Infeasible,
    ParseFail,
}


fn bracket_number_lists(text: &str) -> Vec<Vec<f64>> {
    let mut lists = Vec::new();
    let mut search = 0usize;
    while let Some(found) = text[search..].find('[') {
        let start = search + found;
        let Some(close_rel) = text[start + 1..].find(']') else {
            break;
        };
        let end = start + 1 + close_rel;
        let inner = &text[start + 1..end];
        let parsed = inner
            .split(',')
            .map(|part| part.trim().parse::<f64>())
            .collect::<Result<Vec<_>, _>>();
        if let Ok(values) = parsed
            && !values.is_empty()
        {
            lists.push(values);
        }
        search = end + 1;
    }
    lists
}

fn all_numbers(text: &str) -> Vec<f64> {
    let bytes = text.as_bytes();
    let mut numbers = Vec::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let start = cursor;
        if bytes[cursor] == b'-' {
            cursor += 1;
        }
        let digits = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor == digits {
            cursor = start + 1;
            continue;
        }
        if cursor < bytes.len() && bytes[cursor] == b'.' {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
        }
        if let Ok(value) = text[start..cursor].parse::<f64>() {
            numbers.push(value);
        }
    }
    numbers
}

fn parse_uivenus(text: &str) -> Parsed {
    let trimmed = text.trim();
    let lists = bracket_number_lists(trimmed);
    if let Some(values) = lists.iter().find(|values| values.len() == 4) {
        if values[0] == -1.0 && values[1] == -1.0 {
            return Parsed::Infeasible;
        }
        return Parsed::Point {
            x: (values[0] + values[2]) / 2000.0,
            y: (values[1] + values[3]) / 2000.0,
        };
    }
    if let Some(values) = lists.iter().find(|values| values.len() == 2) {
        if values[0] == -1.0 && values[1] == -1.0 {
            return Parsed::Infeasible;
        }
        return Parsed::Point { x: values[0] / 1000.0, y: values[1] / 1000.0 };
    }
    let numbers = all_numbers(trimmed);
    if numbers.len() >= 4 {
        return Parsed::Point {
            x: (numbers[0] + numbers[2]) / 2000.0,
            y: (numbers[1] + numbers[3]) / 2000.0,
        };
    }
    if numbers.len() == 2 {
        return Parsed::Point { x: numbers[0] / 1000.0, y: numbers[1] / 1000.0 };
    }
    Parsed::ParseFail
}

fn point_in_polygon(px: f64, py: f64, polygon: &[f64]) -> bool {
    let n = polygon.len() / 2;
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let xi = polygon[i * 2];
        let yi = polygon[i * 2 + 1];
        let xj = polygon[j * 2];
        let yj = polygon[j * 2 + 1];
        if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn is_correct(item: &GroundingItem, parsed: Parsed) -> bool {
    match item.box_type.as_str() {
        "refusal" => match parsed {
            Parsed::Infeasible => true,
            Parsed::Point { x, y } => x < 0.0 && y < 0.0,
            Parsed::ParseFail => false,
        },
        "polygon" => match (parsed, item.polygon.as_deref()) {
            (Parsed::Point { x, y }, Some(polygon)) => {
                let point = lupa_mind::grounding::GroundPoint {
                    x: (x * 1000.0).round().clamp(0.0, 65535.0) as u16,
                    y: (y * 1000.0).round().clamp(0.0, 65535.0) as u16,
                };
                let Some((px, py)) =
                    lupa_mind::grounding::point_to_window(point, item.width, item.height, 1.0)
                else {
                    return false;
                };
                point_in_polygon(f64::from(px), f64::from(py), polygon)
            }
            _ => false,
        },
        _ => match (parsed, item.bbox) {
            (Parsed::Point { x, y }, Some([bx, by, bw, bh])) => {
                let point = lupa_mind::grounding::GroundPoint {
                    x: (x * 1000.0).round().clamp(0.0, 65535.0) as u16,
                    y: (y * 1000.0).round().clamp(0.0, 65535.0) as u16,
                };
                let Some((px, py)) =
                    lupa_mind::grounding::point_to_window(point, item.width, item.height, 1.0)
                else {
                    return false;
                };
                let (px, py) = (f64::from(px), f64::from(py));
                bx <= px && px <= bx + bw && by <= py && py <= by + bh
            }
            _ => false,
        },
    }
}

fn image_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CachedResponse {
    pub(crate) raw: String,
    #[serde(default)]
    pub(crate) prompt_n: Option<u64>,
    #[serde(default)]
    pub(crate) text_tokens: Option<u64>,
    #[serde(default)]
    pub(crate) image_tokens: Option<u64>,
    #[serde(default)]
    pub(crate) image_max_tokens: Option<u32>,
}

fn gemma_image_tokens(orig_w: u32, orig_h: u32, min_tokens: u32, max_tokens: u32) -> u32 {
    let patch = 16.0f64;
    let merge = 3.0f64;
    let align = patch * merge;
    let patch_area = patch * patch * merge * merge;
    let min_pixels = min_tokens as f64 * patch_area;
    let max_pixels = max_tokens as f64 * patch_area;
    let round_factor = |x: f64| (x / align + 0.5).floor() * align;
    let floor_factor = |x: f64| (x / align).floor() * align;
    let ceil_factor = |x: f64| (x / align).ceil() * align;
    let mut w_bar = round_factor(orig_w as f64).max(align);
    let mut h_bar = round_factor(orig_h as f64).max(align);
    if max_pixels > 0.0 && h_bar * w_bar > max_pixels {
        let beta = (orig_h as f64 * orig_w as f64 / max_pixels).sqrt();
        h_bar = floor_factor(orig_h as f64 / beta).max(align);
        w_bar = floor_factor(orig_w as f64 / beta).max(align);
    } else if min_pixels > 0.0 && h_bar * w_bar < min_pixels {
        let beta = (min_pixels / (orig_h as f64 * orig_w as f64)).sqrt();
        h_bar = ceil_factor(orig_h as f64 * beta);
        w_bar = ceil_factor(orig_w as f64 * beta);
    }
    if max_pixels > 0.0 && w_bar * h_bar > max_pixels {
        let short_edge = if w_bar > h_bar { h_bar } else { w_bar };
        let long_edge = ((max_pixels / short_edge / align).floor() * align).max(align);
        if w_bar > h_bar {
            w_bar = long_edge;
        } else {
            h_bar = long_edge;
        }
    }
    ((w_bar / align) * (h_bar / align)) as u32
}

fn verify_gemma_tokens(
    width: u32,
    height: u32,
    record: &CachedResponse,
    max_tokens: u32,
) -> Result<(), String> {
    let prompt_n = record.prompt_n.ok_or_else(|| "missing prompt_n".to_string())?;
    let text_tokens = record.text_tokens.ok_or_else(|| "missing text_tokens".to_string())?;
    let image_tokens = record.image_tokens.ok_or_else(|| "missing image_tokens".to_string())?;
    let actual = prompt_n
        .checked_sub(text_tokens)
        .ok_or_else(|| format!("prompt_n {prompt_n} < text_tokens {text_tokens}"))?;
    if record.image_max_tokens != Some(max_tokens) {
        return Err(format!(
            "recorded N {:?} != current N {max_tokens}",
            record.image_max_tokens
        ));
    }
    let expected = u64::from(gemma_image_tokens(
        width,
        height,
        GEMMA_MODEL_IMAGE_MIN_TOKENS,
        max_tokens,
    ));
    if actual != image_tokens || actual == 0 || actual > u64::from(max_tokens) {
        return Err(format!(
            "image tokens {actual} (recorded {image_tokens}) outside 1..{max_tokens} for {width}x{height} (prompt_n={prompt_n}, text={text_tokens})"
        ));
    }
    if actual.abs_diff(expected) > 2 {
        return Err(format!(
            "image tokens {actual} != expected {expected} (prompt_n={prompt_n}, text={text_tokens}, max={max_tokens})"
        ));
    }
    Ok(())
}

pub(crate) struct LlamaServer {
    child: Child,
    base: String,
    client: ureq::Agent,
}

impl LlamaServer {
    pub(crate) fn start(spec: &ModelSpec) -> Result<Self, String> {
        for (name, path) in [("model", &spec.model_path), ("mmproj", &spec.mmproj_path)] {
            if !path.is_file() {
                return Err(format!("missing {} for {}: {}", name, spec.kind.label(), path.display()));
            }
        }
        let binary = env::var_os("LUPA_EVAL_LLAMA_SERVER")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                lupa_core::paths::llama_mtmd().join("build/bin/llama-server")
            });
        if !binary.is_file() {
            return Err(format!("missing llama-server: {}", binary.display()));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("pick llama-server port: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("pick llama-server port: {e}"))?
            .port();
        drop(listener);
        let ngl = env::var("LUPA_EVAL_GROUNDING_NGL")
            .ok()
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(99);
        let threads = env::var("LUPA_EVAL_GROUNDING_THREADS")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(4);
        let log_path = root()
            .join("grounding-logs")
            .join(format!("llama-server-{}-{port}.log", spec.kind.label()));
        if let Some(parent) = log_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let log = File::create(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
        let log_err = log
            .try_clone()
            .map_err(|e| format!("{}: {e}", log_path.display()))?;
        let mut command = Command::new(&binary);
        command
            .arg("-m")
            .arg(&spec.model_path)
            .arg("--mmproj")
            .arg(&spec.mmproj_path)
            .args(["--host", "127.0.0.1", "--port"])
            .arg(port.to_string())
            .arg("-ngl")
            .arg(ngl.to_string())
            .arg("-t")
            .arg(threads.to_string())
            .args(["-c", "8192", "-np", "1", "--temp", "0"]);
        if ngl <= 0 {
            command.arg("--no-mmproj-offload").env("CUDA_VISIBLE_DEVICES", "");
        }
        if let Some(budget) = spec.image_max_tokens {
            if let Some(n_ubatch) = spec.n_ubatch
                && n_ubatch < budget
            {
                return Err(format!("n_ubatch {n_ubatch} must be >= image_max_tokens {budget}"));
            }
            command
                .arg("--image-max-tokens")
                .arg(budget.to_string());
        }
        if let Some(n_batch) = spec.n_batch {
            command.arg("-b").arg(n_batch.to_string());
        }
        if let Some(n_ubatch) = spec.n_ubatch {
            command.arg("-ub").arg(n_ubatch.to_string());
        }
        command
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));
        let mut child = command
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", binary.display()))?;
        let base = format!("http://127.0.0.1:{port}");
        let health = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout_read(Duration::from_secs(2))
            .build();
        let timeout = env::var("LUPA_EVAL_GROUNDING_START_TIMEOUT")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(300);
        let deadline = Instant::now() + Duration::from_secs(timeout);
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!(
                    "llama-server for {} exited with {status}; log {}",
                    spec.kind.label(),
                    log_path.display()
                ));
            }
            if health.get(&format!("{base}/health")).call().is_ok() {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "llama-server for {} not ready after {timeout}s; log {}",
                    spec.kind.label(),
                    log_path.display()
                ));
            }
            sleep(Duration::from_millis(250));
        }
        let client = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(900))
            .build();
        Ok(Self { child, base, client })
    }

    fn gemma_text_tokens(&self, prompt: &str) -> Result<u64, String> {
        let body = json!({
            "messages": [{
                "role": "user",
                "content": [{"type": "text", "text": prompt}],
            }],
            "chat_template_kwargs": {"enable_thinking": false, "thinking": false},
        });
        let response = self
            .client
            .post(&format!("{}/apply-template", self.base))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
            .map_err(|e| e.to_string())?;
        let text = response.into_string().map_err(|e| e.to_string())?;
        let value: Value =
            serde_json::from_str(&text).map_err(|e| format!("bad apply-template json: {e}"))?;
        let rendered = value
            .get("prompt")
            .and_then(Value::as_str)
            .ok_or_else(|| "apply-template missing prompt".to_string())?;
        let token_body = json!({
            "content": rendered,
            "add_special": true,
            "parse_special": true,
        });
        let response = self
            .client
            .post(&format!("{}/tokenize", self.base))
            .set("Content-Type", "application/json")
            .send_string(&token_body.to_string())
            .map_err(|e| e.to_string())?;
        let text = response.into_string().map_err(|e| e.to_string())?;
        let value: Value =
            serde_json::from_str(&text).map_err(|e| format!("bad tokenize json: {e}"))?;
        let count = value
            .get("tokens")
            .and_then(Value::as_array)
            .map(|tokens| tokens.len() as u64)
            .ok_or_else(|| "tokenize missing tokens".to_string())?;
        Ok(count + 2)
    }

    fn chat(
        &self,
        prompt: &str,
        image_path: &Path,
        image: &[u8],
        grammar: Option<&str>,
        max_tokens: u32,
    ) -> Result<(String, Option<u64>), String> {
        let mime = image_mime(image_path);
        let data_uri = format!("data:{mime};base64,{}", STANDARD.encode(image));
        let messages = vec![json!({
            "role": "user",
            "content": [
                {"type": "image_url", "image_url": {"url": data_uri}},
                {"type": "text", "text": prompt},
            ]
        })];
        self.complete_messages(messages, grammar, max_tokens)
    }

    pub(crate) fn complete_messages(
        &self,
        messages: Vec<Value>,
        grammar: Option<&str>,
        max_tokens: u32,
    ) -> Result<(String, Option<u64>), String> {
        let mut body = json!({
            "model": "x",
            "messages": messages,
            "temperature": 0.0,
            "top_p": 1.0,
            "top_k": 1,
            "seed": 1,
            "max_tokens": max_tokens,
            "cache_prompt": false,
            "stream": false,
            "chat_template_kwargs": {"enable_thinking": false, "thinking": false},
        });
        if let Some(grammar) = grammar {
            body["grammar"] = json!(grammar);
        }
        let response = self
            .client
            .post(&format!("{}/v1/chat/completions", self.base))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
            .map_err(|e| e.to_string())?;
        let text = response.into_string().map_err(|e| e.to_string())?;
        let value: Value =
            serde_json::from_str(&text).map_err(|e| format!("bad response json: {e}"))?;
        let content = match value.pointer("/choices/0/message/content") {
            Some(Value::String(content)) => content.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<String>(),
            _ => return Err(format!("unexpected llama-server response: {value}")),
        };
        let prompt_n = value
            .pointer("/timings/prompt_n")
            .and_then(Value::as_u64);
        Ok((content, prompt_n))
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Accuracy {
    pub(crate) total: usize,
    pub(crate) correct: usize,
}

impl Accuracy {
    pub(crate) fn add(&mut self, ok: bool) {
        self.total += 1;
        if ok {
            self.correct += 1;
        }
    }

    pub(crate) fn ratio(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.correct as f64 / self.total as f64
        }
    }
}

fn metric_slug(text: &str) -> String {
    let slug = text
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();
    let slug = slug.trim_matches('_');
    if slug.is_empty() { "none".to_string() } else { slug.to_string() }
}

fn push_accuracy(
    out: &mut SuiteOutput,
    id: String,
    accuracy: Accuracy,
    detail: String,
) {
    out.push(
        id,
        accuracy.ratio(),
        accuracy.total,
        Some(format!(
            "correct={} total={} {detail}",
            accuracy.correct, accuracy.total
        )),
    );
}

fn chat_with_retry(
    server: &LlamaServer,
    prompt: &str,
    image_path: &Path,
    image: &[u8],
    grammar: Option<&str>,
    max_tokens: u32,
) -> Result<(String, Option<u64>), String> {
    let mut last_error = String::new();
    for attempt in 0..3 {
        match server.chat(prompt, image_path, image, grammar, max_tokens) {
            Ok(reply) => return Ok(reply),
            Err(error) => {
                last_error = error;
                if attempt < 2 {
                    sleep(Duration::from_millis(300 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last_error)
}

fn run_benchmark(benchmark: Benchmark) -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let dir = benchmark.dir();
    let mut items = benchmark.load().map_err(|e| {
        Skip::new(format!(
            "{} dataset (run eval/scripts/fetch_grounding.py): {e}",
            benchmark.slug()
        ))
    })?;
    if let Ok(limit) = env::var("LUPA_EVAL_GROUNDING_LIMIT")
        && let Ok(limit) = limit.parse::<usize>()
        && limit > 0
        && limit < items.len()
    {
        items.truncate(limit);
    }
    let kinds = selected_kinds().map_err(Skip::new)?;
    let cache_root = root().join("grounding-cache");
    let mut out = SuiteOutput::new(items.len());
    let mut model_overall: BTreeMap<&'static str, f64> = BTreeMap::new();

    for kind in kinds {
        let spec = model_spec(kind);
        let model_hash = grounding_cache::model_hash(&[
            ("model", &spec.model_path),
            ("mmproj", &spec.mmproj_path),
        ])
        .map_err(Skip::new)?;
        let sampling = match (spec.image_max_tokens, spec.n_batch, spec.n_ubatch) {
            (Some(max_tokens), Some(n_batch), Some(n_ubatch)) => format!(
                "{}|image_max_tokens={max_tokens}|n_batch={n_batch}|n_ubatch={n_ubatch}",
                decode_config(DECODE_MAX_TOKENS)
            ),
            _ => decode_config(DECODE_MAX_TOKENS),
        };
        let grammar = (kind == ModelKind::Gemma).then(lupa_mind::grounding::grammar);
        let grammar_text = grammar.as_ref().map(|grammar| grammar.as_str()).unwrap_or("");
        let cache_paths: Vec<PathBuf> = items
            .iter()
            .map(|item| {
                let prompt = prompt_for(kind, &item.instruction);
                let key = format!("{}:{}", benchmark.slug(), item.id);
                grounding_cache::path_for(
                    &cache_root,
                    &model_hash,
                    &key,
                    &prompt,
                    grammar_text,
                    &sampling,
                )
            })
            .collect();
        let mut records: Vec<Option<CachedResponse>> = cache_paths
            .iter()
            .map(|path| {
                grounding_cache::read(path)
                    .and_then(|text| serde_json::from_str::<CachedResponse>(&text).ok())
            })
            .collect();
        if let Some(max_tokens) = spec.image_max_tokens {
            for (item, record) in items.iter().zip(&records) {
                if let Some(record) = record {
                    verify_gemma_tokens(item.width, item.height, record, max_tokens)
                        .map_err(Skip::new)?;
                }
            }
        }
        if records.iter().any(Option::is_none) {
            let server = LlamaServer::start(&spec).map_err(Skip::new)?;
            for (index, item) in items.iter().enumerate() {
                if records[index].is_some() {
                    continue;
                }
                let image_path = item.image_path(&dir);
                let image = fs::read(&image_path)
                    .map_err(|e| Skip::new(format!("{}: {e}", image_path.display())))?;
                let prompt = prompt_for(kind, &item.instruction);
                let (raw, prompt_n) = chat_with_retry(
                    &server,
                    &prompt,
                    &image_path,
                    &image,
                    (kind == ModelKind::Gemma).then_some(grammar_text),
                    DECODE_MAX_TOKENS,
                )
                .map_err(|e| {
                    Skip::new(format!(
                        "{} {} {}: {e}",
                        benchmark.slug(),
                        kind.label(),
                        item.id
                    ))
                })?;
                let record = if let Some(max_tokens) = spec.image_max_tokens {
                    let prompt_n = prompt_n.ok_or_else(|| {
                        Skip::new(format!("{} {}: missing prompt_n", benchmark.slug(), item.id))
                    })?;
                    let text_tokens = server.gemma_text_tokens(&prompt).map_err(|e| {
                        Skip::new(format!("{} {} text tokens: {e}", benchmark.slug(), item.id))
                    })?;
                    let image_tokens = prompt_n.checked_sub(text_tokens).ok_or_else(|| {
                        Skip::new(format!(
                            "{} {}: prompt_n {prompt_n} < text_tokens {text_tokens}",
                            benchmark.slug(),
                            item.id
                        ))
                    })?;
                    let record = CachedResponse {
                        raw,
                        prompt_n: Some(prompt_n),
                        text_tokens: Some(text_tokens),
                        image_tokens: Some(image_tokens),
                        image_max_tokens: Some(max_tokens),
                    };
                    verify_gemma_tokens(item.width, item.height, &record, max_tokens)
                        .map_err(Skip::new)?;
                    record
                } else {
                    CachedResponse {
                        raw,
                        prompt_n,
                        text_tokens: None,
                        image_tokens: None,
                        image_max_tokens: None,
                    }
                };
                let encoded =
                    serde_json::to_string(&record).map_err(|e| Skip::new(e.to_string()))?;
                grounding_cache::write(&cache_paths[index], &encoded).map_err(Skip::new)?;
                records[index] = Some(record);
            }
        }
        let parsed: Vec<Parsed> = records
            .iter()
            .map(|record| {
                kind.parse(record.as_ref().map(|record| record.raw.as_str()).unwrap_or(""))
            })
            .collect();
        let mut overall = Accuracy::default();
        let mut by_group: BTreeMap<String, Accuracy> = BTreeMap::new();
        let mut by_ui: BTreeMap<String, Accuracy> = BTreeMap::new();
        let mut by_group_ui: BTreeMap<(String, String), Accuracy> = BTreeMap::new();
        let mut by_platform: BTreeMap<String, Accuracy> = BTreeMap::new();
        let mut by_box: BTreeMap<String, Accuracy> = BTreeMap::new();
        let mut parse_fail = 0usize;
        for (item, &prediction) in items.iter().zip(&parsed) {
            let ok = is_correct(item, prediction);
            if prediction == Parsed::ParseFail {
                parse_fail += 1;
            }
            overall.add(ok);
            match benchmark {
                Benchmark::ScreenSpotV2 => {
                    by_platform.entry(metric_slug(&item.platform)).or_default().add(ok);
                    by_ui.entry(metric_slug(&item.ui_type)).or_default().add(ok);
                    by_group_ui
                        .entry((metric_slug(&item.platform), metric_slug(&item.ui_type)))
                        .or_default()
                        .add(ok);
                }
                Benchmark::ScreenSpotPro => {
                    by_group.entry(metric_slug(&item.group)).or_default().add(ok);
                    by_ui.entry(metric_slug(&item.ui_type)).or_default().add(ok);
                    by_group_ui
                        .entry((metric_slug(&item.group), metric_slug(&item.ui_type)))
                        .or_default()
                        .add(ok);
                    by_platform.entry(metric_slug(&item.platform)).or_default().add(ok);
                }
                Benchmark::OSworldG => {
                    if item.groups.is_empty() {
                        by_group.entry("unclassified".to_string()).or_default().add(ok);
                    } else {
                        for group in &item.groups {
                            by_group.entry(metric_slug(group)).or_default().add(ok);
                        }
                    }
                    let box_label = if item.box_type == "refusal" {
                        "refusal"
                    } else {
                        "grounding"
                    };
                    by_box.entry(box_label.to_string()).or_default().add(ok);
                }
                Benchmark::UiVision => {
                    by_group.entry(metric_slug(&item.group)).or_default().add(ok);
                    by_ui.entry(metric_slug(&item.ui_type)).or_default().add(ok);
                    by_group_ui
                        .entry((metric_slug(&item.group), metric_slug(&item.ui_type)))
                        .or_default()
                        .add(ok);
                }
            }
        }
        let prefix = format!("{}.{}", benchmark.metric_prefix(), kind.label());
        let model_name = spec
            .model_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("unknown");
        let budget_tag = match (spec.image_max_tokens, spec.n_batch, spec.n_ubatch) {
            (Some(max_tokens), Some(n_batch), Some(n_ubatch)) => format!(
                " image_max_tokens={max_tokens} n_batch={n_batch} n_ubatch={n_ubatch}"
            ),
            _ => String::new(),
        };
        let token_stats = if let Some(budget) = spec.image_max_tokens {
            let n_batch = spec.n_batch.unwrap_or(0);
            let n_ubatch = spec.n_ubatch.unwrap_or(0);
            let mut values: Vec<u64> = records
                .iter()
                .filter_map(|record| record.as_ref().and_then(|record| record.image_tokens))
                .collect();
            values.sort_unstable();
            let median = if values.is_empty() {
                0
            } else {
                values[values.len() / 2]
            };
            format!(
                " image_max_tokens={budget} n_batch={n_batch} n_ubatch={n_ubatch} image_tokens_checked={} image_tokens_min={} image_tokens_median={median} image_tokens_max={}",
                values.len(),
                values.first().copied().unwrap_or(0),
                values.last().copied().unwrap_or(0)
            )
        } else {
            String::new()
        };
        let base_detail = format!(
            "model={} backend=llama-server prompt={} parse_fail={}{token_stats}",
            model_name,
            kind.prompt_version(),
            parse_fail
        );
        let breakdown_detail = format!("model={model_name}{budget_tag}");
        model_overall.insert(kind.label(), overall.ratio());
        push_accuracy(
            &mut out,
            format!("{prefix}.accuracy"),
            overall,
            base_detail,
        );
        for (platform, accuracy) in &by_platform {
            push_accuracy(
                &mut out,
                format!("{prefix}.platform.{platform}.accuracy"),
                *accuracy,
                breakdown_detail.clone(),
            );
        }
        for (group, accuracy) in &by_group {
            push_accuracy(
                &mut out,
                format!("{prefix}.group.{group}.accuracy"),
                *accuracy,
                breakdown_detail.clone(),
            );
        }
        for (ui_type, accuracy) in &by_ui {
            push_accuracy(
                &mut out,
                format!("{prefix}.ui_type.{ui_type}.accuracy"),
                *accuracy,
                breakdown_detail.clone(),
            );
        }
        for ((group, ui_type), accuracy) in &by_group_ui {
            push_accuracy(
                &mut out,
                format!("{prefix}.group.{group}.ui_type.{ui_type}.accuracy"),
                *accuracy,
                breakdown_detail.clone(),
            );
        }
        for (box_label, accuracy) in &by_box {
            push_accuracy(
                &mut out,
                format!("{prefix}.{box_label}.accuracy"),
                *accuracy,
                breakdown_detail.clone(),
            );
        }
        if benchmark == Benchmark::UiVision && !by_group.is_empty() {
            let average = by_group
                .values()
                .map(|accuracy| accuracy.ratio())
                .sum::<f64>()
                / by_group.len() as f64;
            out.push(
                format!("{prefix}.subsets_avg.accuracy"),
                average,
                items.len(),
                Some(format!(
                    "subsets={} model={model_name}{budget_tag}",
                    by_group.len()
                )),
            );
        }
    }

    if let (Some(gemma), Some(uivenus)) =
        (model_overall.get("gemma"), model_overall.get("uivenus"))
    {
        out.push(
            format!("{}.gemma_vs_uivenus.accuracy", benchmark.metric_prefix()),
            gemma - uivenus,
            items.len(),
            Some(format!(
                "gemma={gemma:.4} uivenus={uivenus:.4} delta={:+.4}",
                gemma - uivenus
            )),
        );
    }
    Ok(out)
}

pub fn run_screenspot_v2() -> SuiteResult {
    run_benchmark(Benchmark::ScreenSpotV2)
}

pub fn run_screenspot_pro() -> SuiteResult {
    run_benchmark(Benchmark::ScreenSpotPro)
}

pub fn run_osworld_g() -> SuiteResult {
    run_benchmark(Benchmark::OSworldG)
}

pub fn run_ui_vision() -> SuiteResult {
    run_benchmark(Benchmark::UiVision)
}

struct MixEngine {
    client: EngineClient,
    events: Events,
    server: Option<ServerHandle>,
    socket: PathBuf,
}

impl MixEngine {
    fn start() -> Result<Self, String> {
        let socket = root().join(format!("grounding-mix-engine-{}.sock", std::process::id()));
        let _ = fs::remove_file(&socket);
        let ep = Ep::from_env();
        let config = EngineConfig {
            socket: socket.clone(),
            idle_timeout: Duration::from_secs(600),
            ep,
            placement_overrides: lupa_engine::overrides_from_env(),
            ..EngineConfig::default()
        };
        let server = EngineServer::bind(config, Box::new(RealProvider::new(ep)))
            .map_err(|e| format!("engine bind: {e}"))?;
        let handle = server.spawn();
        let deadline = Instant::now() + Duration::from_secs(30);
        let client = loop {
            match EngineClient::connect_to(&socket) {
                Ok(client) => break client,
                Err(error) => {
                    if Instant::now() >= deadline {
                        handle.stop();
                        let _ = fs::remove_file(&socket);
                        return Err(format!(
                            "engine connect {}: {error}",
                            socket.display()
                        ));
                    }
                    sleep(Duration::from_millis(20));
                }
            }
        };
        let events = client.events();
        if let Err(error) = client.warm_omni(true) {
            let _ = client.unload();
            drop(client);
            handle.stop();
            let _ = fs::remove_file(&socket);
            return Err(format!("warm omni: {error}"));
        }
        Ok(Self {
            client,
            events,
            server: Some(handle),
            socket,
        })
    }

    fn ask(
        &self,
        id: u64,
        prompt: &str,
        grammar: &str,
        frame: &Rgba,
        scale: f32,
    ) -> Result<String, String> {
        let t_ns = id.saturating_mul(1_000_000_000);
        self.client
            .send_omni_frame(t_ns, frame)
            .map_err(|e| format!("send omni frame {id}: {e}"))?;
        sleep(Duration::from_millis(100));
        self.client
            .omni_ask_with(id, prompt, Some(grammar), scale, true)
            .map_err(|e| format!("omni ask {id}: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            match self.events.recv_timeout(Duration::from_millis(500)) {
                Some(EngineEvent::OmniAnswer {
                    id: got, text, ..
                }) if got == id => return Ok(text),
                Some(_) => {}
                None if Instant::now() >= deadline => {
                    return Err(format!("grounding mix ask timeout id={id} scale={scale}"));
                }
                None => {}
            }
        }
    }
}

impl Drop for MixEngine {
    fn drop(&mut self) {
        let _ = self.client.unload();
        if let Some(server) = self.server.take() {
            server.stop();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

fn engine_sampling(config: &lupa_omni::Config, scale: f32) -> String {
    format!(
        "engine-omni-v2|max_new_tokens={}|n_ctx={}|ground_n_ctx={}|n_batch={}|n_ubatch={}|image_max_tokens={}|lora_scale={scale:.1}",
        config.max_new_tokens,
        config.n_ctx,
        config.ground_n_ctx,
        config.n_batch,
        config.n_ubatch,
        config.image_max_tokens,
    )
}

fn decode_rgba(path: &Path, width: u32, height: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let max_pixels = 4_000_000u64;
    let pixels = u64::from(width) * u64::from(height);
    let (dst_width, dst_height, resize) = if pixels > max_pixels {
        let scale = (max_pixels as f64 / pixels as f64).sqrt();
        let w = ((f64::from(width) * scale).floor() as u32).max(1);
        let h = ((f64::from(height) * scale).floor() as u32).max(1);
        (w, h, Some(format!("{w}x{h}!")))
    } else {
        (width, height, None)
    };
    let run = |program: &str| {
        let mut command = Command::new(program);
        command.arg(path);
        if let Some(resize) = &resize {
            command.args(["-resize", resize]);
        }
        command.args(["-depth", "8", "rgba:-"]).output()
    };
    let output = match run("magick") {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => run("convert")
            .map_err(|error| format!("decode image {}: {error}", path.display()))?,
        Err(error) => return Err(format!("decode image {}: {error}", path.display())),
    };
    if !output.status.success() {
        return Err(format!(
            "decode image {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let expected = (dst_width as usize)
        .checked_mul(dst_height as usize)
        .and_then(|value| value.checked_mul(4))
        .ok_or_else(|| format!("image dimensions overflow: {dst_width}x{dst_height}"))?;
    if output.stdout.len() != expected {
        return Err(format!(
            "decoded {} bytes, expected {expected} for {dst_width}x{dst_height} in {}",
            output.stdout.len(),
            path.display()
        ));
    }
    Ok((output.stdout, dst_width, dst_height))
}

struct MixScore {
    overall: Accuracy,
    by_set: BTreeMap<&'static str, Accuracy>,
    parse_fail: usize,
    misses: Vec<String>,
}

fn score_mix(items: &[MixItem], records: &[Option<CachedResponse>]) -> MixScore {
    let mut overall = Accuracy::default();
    let mut by_set: BTreeMap<&'static str, Accuracy> = BTreeMap::new();
    let mut parse_fail = 0usize;
    let mut misses = Vec::new();
    for (item, record) in items.iter().zip(records) {
        let raw = record.as_ref().map(|record| record.raw.trim()).unwrap_or("");
        let parsed = lupa_mind::grounding::parse(raw);
        let ok = parsed.is_some_and(|point| item.inside(point.x, point.y));
        if parsed.is_none() {
            parse_fail += 1;
        }
        overall.add(ok);
        by_set.entry(item.set.slug()).or_default().add(ok);
        if !ok && misses.len() < 5 {
            misses.push(format!("{}:{} -> {raw}", item.set.slug(), item.id));
        }
    }
    MixScore {
        overall,
        by_set,
        parse_fail,
        misses,
    }
}

fn mix_set_detail(by_set: &BTreeMap<&'static str, Accuracy>) -> String {
    MixSet::ALL
        .iter()
        .map(|set| {
            let accuracy = by_set.get(set.slug()).copied().unwrap_or_default();
            format!("{}={}/{}", set.slug(), accuracy.correct, accuracy.total)
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub fn run_grounding_mix() -> SuiteResult {
    if !super::models_enabled() {
        return Err(super::model_skip());
    }
    let items =
        grounding_mix::load().map_err(|e| Skip::new(format!("grounding mix dataset: {e}")))?;
    if items.is_empty() {
        return Err(Skip::new("no grounding mix items"));
    }
    let config = lupa_omni::Config::default();
    let model_hash = grounding_cache::model_hash(&[
        ("model", &config.model_path),
        ("mmproj", &config.mmproj_path),
        ("lora", &config.lora_path),
    ])
    .map_err(Skip::new)?;
    let cache_root = root().join("grounding-mix-cache");
    let grammar = lupa_mind::grounding::grammar();
    let grammar_text = grammar.as_str();
    let cache_paths = |sampling: &str| -> Vec<PathBuf> {
        items
            .iter()
            .map(|item| {
                let prompt = lupa_mind::grounding::prompt(&item.instruction);
                grounding_cache::path_for(
                    &cache_root,
                    &model_hash,
                    &item.key(),
                    &prompt,
                    grammar_text,
                    sampling,
                )
            })
            .collect()
    };
    let read_records = |paths: &[PathBuf]| -> Vec<Option<CachedResponse>> {
        paths
            .iter()
            .map(|path| {
                grounding_cache::read(path)
                    .and_then(|text| serde_json::from_str::<CachedResponse>(&text).ok())
            })
            .collect()
    };
    let base_paths = cache_paths(&engine_sampling(&config, MIX_BASE_SCALE));
    let route_paths = cache_paths(&engine_sampling(&config, MIX_ROUTE_SCALE));
    let mut base_records = read_records(&base_paths);
    let mut route_records = read_records(&route_paths);
    if base_records.iter().any(Option::is_none) || route_records.iter().any(Option::is_none) {
        let engine = MixEngine::start().map_err(Skip::new)?;
        let mut next_id = 1u64;
        for (index, item) in items.iter().enumerate() {
            let need_base = base_records[index].is_none();
            let need_route = route_records[index].is_none();
            if !need_base && !need_route {
                continue;
            }
            let (rgba, width, height) =
                decode_rgba(&item.image_path, item.width, item.height).map_err(Skip::new)?;
            let frame = Rgba::new(width, height, rgba);
            let prompt = lupa_mind::grounding::prompt(&item.instruction);
            if need_base {
                let raw = engine
                    .ask(next_id, &prompt, grammar_text, &frame, MIX_BASE_SCALE)
                    .map_err(|e| {
                        Skip::new(format!("{} {} base: {e}", item.set.slug(), item.id))
                    })?;
                next_id += 1;
                let record = CachedResponse {
                    raw,
                    prompt_n: None,
                    text_tokens: None,
                    image_tokens: None,
                    image_max_tokens: None,
                };
                let encoded =
                    serde_json::to_string(&record).map_err(|e| Skip::new(e.to_string()))?;
                grounding_cache::write(&base_paths[index], &encoded).map_err(Skip::new)?;
                base_records[index] = Some(record);
            }
            if need_route {
                let raw = engine
                    .ask(next_id, &prompt, grammar_text, &frame, MIX_ROUTE_SCALE)
                    .map_err(|e| {
                        Skip::new(format!("{} {} route: {e}", item.set.slug(), item.id))
                    })?;
                next_id += 1;
                let record = CachedResponse {
                    raw,
                    prompt_n: None,
                    text_tokens: None,
                    image_tokens: None,
                    image_max_tokens: None,
                };
                let encoded =
                    serde_json::to_string(&record).map_err(|e| Skip::new(e.to_string()))?;
                grounding_cache::write(&route_paths[index], &encoded).map_err(Skip::new)?;
                route_records[index] = Some(record);
            }
        }
    }
    let base_score = score_mix(&items, &base_records);
    let route_score = score_mix(&items, &route_records);
    let model_name = config
        .model_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");
    let lora_name = config
        .lora_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");
    let mut out = SuiteOutput::new(items.len());
    out.push(
        "grounding.gemma.accuracy",
        route_score.overall.ratio(),
        route_score.overall.total,
        Some(format!(
            "model={model_name} backend=engine-omni proto={} prompt={GEMMA_PROMPT_VERSION} lora={lora_name} lora_scale={MIX_ROUTE_SCALE:.1} base_scale={MIX_BASE_SCALE:.1} base={}/{} base_acc={:.4} route={}/{} route_acc={:.4} base_parse_fail={} route_parse_fail={} base_sets=[{}] route_sets=[{}] image_max_tokens={} n_batch={} n_ubatch={} max_new_tokens={} base_misses={:?} route_misses={:?}",
            lupa_engine::protocol::PROTO_VERSION,
            base_score.overall.correct,
            base_score.overall.total,
            base_score.overall.ratio(),
            route_score.overall.correct,
            route_score.overall.total,
            route_score.overall.ratio(),
            base_score.parse_fail,
            route_score.parse_fail,
            mix_set_detail(&base_score.by_set),
            mix_set_detail(&route_score.by_set),
            config.image_max_tokens,
            config.n_batch,
            config.n_ubatch,
            config.max_new_tokens,
            base_score.misses,
            route_score.misses,
        )),
    );
    for set in MixSet::ALL {
        if let Some(accuracy) = route_score.by_set.get(set.slug()) {
            out.push(
                format!("grounding.gemma.{}.accuracy", set.slug()),
                accuracy.ratio(),
                accuracy.total,
                Some(format!(
                    "model={model_name} lora_scale={MIX_ROUTE_SCALE:.1}"
                )),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_match_runtime_format() {
        let gemma = prompt_for(ModelKind::Gemma, "click save");
        assert_eq!(gemma, lupa_mind::grounding::prompt("click save"));
        assert_eq!(gemma, lupa_mind::grounding::PROMPT_TEMPLATE.replace("{instruction}", "click save"));
        assert!(gemma.contains("Output only a JSON object {\"x\": <int>, \"y\": <int>}"));
        lupa_mind::validate_grammar(lupa_mind::grounding::grammar().as_str())
            .expect("grounding grammar valid");
        let venus = prompt_for(ModelKind::UiVenus, "click save.");
        assert_eq!(
            venus,
            "Output the center point of the position corresponding to the following instruction: \nclick save. \n\nThe output should just be the coordinates of a point, in the format [x,y]. Additionally, if the task is infeasible (e.g., the task is not related to the image), the output should be [-1,-1]."
        );
    }

    #[test]
    fn gemma_parse_matches_runtime() {
        assert_eq!(
            ModelKind::Gemma.parse("{\"x\": 275, \"y\": 182}"),
            Parsed::Point { x: 0.275, y: 0.182 }
        );
        assert_eq!(ModelKind::Gemma.parse("[275,182]"), Parsed::ParseFail);
        assert_eq!(ModelKind::Gemma.parse("no point"), Parsed::ParseFail);
    }

    #[test]
    fn gemma_image_token_formula_matches_runtime_cap() {
        assert_eq!(gemma_image_tokens(960, 540, 70, 560), 220);
        assert_eq!(gemma_image_tokens(1920, 1080, 70, 560), 527);
        assert_eq!(gemma_image_tokens(5120, 1440, 70, 560), 528);
        assert_eq!(gemma_image_tokens(100, 100, 70, 560), 81);
    }

    #[test]
    fn uivenus_parse_matches_runtime() {
        assert_eq!(
            parse_uivenus("[940, 965]"),
            Parsed::Point { x: 0.94, y: 0.965 }
        );
        assert_eq!(parse_uivenus("[-1,-1]"), Parsed::Infeasible);
        assert_eq!(
            parse_uivenus("[100,200,300,400]"),
            Parsed::Point { x: 0.2, y: 0.3 }
        );
        assert_eq!(parse_uivenus("no point"), Parsed::ParseFail);
    }

    fn fixture(box_type: &str) -> GroundingItem {
        GroundingItem {
            id: "x".to_string(),
            platform: "desktop".to_string(),
            ui_type: "text".to_string(),
            group: "Dev".to_string(),
            groups: Vec::new(),
            application: String::new(),
            image: String::new(),
            instruction: String::new(),
            width: 200,
            height: 100,
            box_type: box_type.to_string(),
            bbox: Some([50.0, 20.0, 40.0, 30.0]),
            polygon: Some(vec![10.0, 10.0, 90.0, 10.0, 90.0, 50.0, 10.0, 50.0]),
        }
    }

    #[test]
    fn metric_checks_bbox_polygon_and_refusal() {
        assert!(is_correct(&fixture("bbox"), Parsed::Point { x: 0.25, y: 0.25 }));
        assert!(!is_correct(&fixture("bbox"), Parsed::Point { x: 0.9, y: 0.9 }));
        assert!(is_correct(&fixture("polygon"), Parsed::Point { x: 0.25, y: 0.25 }));
        assert!(!is_correct(&fixture("polygon"), Parsed::Point { x: 0.9, y: 0.9 }));
        assert!(is_correct(&fixture("refusal"), Parsed::Infeasible));
        assert!(is_correct(&fixture("refusal"), Parsed::Point { x: -0.001, y: -0.001 }));
        assert!(!is_correct(&fixture("refusal"), Parsed::Point { x: 0.2, y: 0.2 }));
        assert!(!is_correct(&fixture("refusal"), Parsed::ParseFail));
    }

    #[test]
    fn gemma_token_assert_catches_silent_cap() {
        let item = fixture("bbox");
        let expected = u64::from(gemma_image_tokens(
            item.width,
            item.height,
            GEMMA_MODEL_IMAGE_MIN_TOKENS,
            560,
        ));
        let record = CachedResponse {
            raw: "[500,500]".to_string(),
            prompt_n: Some(expected + 20),
            text_tokens: Some(20),
            image_tokens: Some(expected),
            image_max_tokens: Some(560),
        };
        assert!(verify_gemma_tokens(item.width, item.height, &record, 560).is_ok());
        let capped = CachedResponse {
            prompt_n: Some(20 + expected - 40),
            image_tokens: Some(expected - 40),
            ..record.clone()
        };
        assert!(verify_gemma_tokens(item.width, item.height, &capped, 560).is_err());
        let wrong_budget = CachedResponse {
            image_max_tokens: Some(280),
            ..record
        };
        assert!(verify_gemma_tokens(item.width, item.height, &wrong_budget, 560).is_err());
    }
}
