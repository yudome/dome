use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::http::{Endpoint, truncate_body};
use crate::{Backend, Error, Request, Role, Token, Usage};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_BINARY: &str = ".local/share/lupa/runtime/llama-mtmd/build/bin/llama-server";
const DEFAULT_MODELS: &str = ".local/share/lupa/models/llm";

pub fn default_llama_server_binary() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(DEFAULT_BINARY)
}

pub fn default_model_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let root = home.join(DEFAULT_MODELS);
    for dir in ["qwen3.5-4b", "minicpm-v-4.7-1b"] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        let mut models: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().is_some_and(|ext| ext == "gguf")
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.contains("Q4_K_M"))
            })
            .collect();
        models.sort();
        if let Some(model) = models.into_iter().next() {
            return Some(model);
        }
    }
    None
}

pub struct LlamaServerBackend {
    endpoint: Endpoint,
    generation_timeout: Duration,
}

impl LlamaServerBackend {
    pub fn new(base_url: impl AsRef<str>) -> Result<Self, Error> {
        let timeout = DEFAULT_TIMEOUT;
        let endpoint = Endpoint::new(base_url.as_ref(), timeout)?;
        Ok(Self { endpoint, generation_timeout: timeout })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.generation_timeout = timeout;
        self.endpoint.set_timeout(timeout);
        self
    }

    pub fn timeout(&self) -> Duration {
        self.generation_timeout
    }
}

fn completion_body(req: &Request) -> Value {
    let mut messages = Vec::new();
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for message in &req.messages {
        let role = match message.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        messages.push(json!({"role": role, "content": message.content}));
    }
    let mut body = json!({
        "messages": messages,
        "stream": true,
        "cache_prompt": true,
        "temperature": 0,
    });
    if let Some(grammar) = &req.grammar {
        body["grammar"] = json!(grammar.as_str());
    }
    if let Some(max_tokens) = req.max_tokens {
        body["max_tokens"] = json!(max_tokens);
    }
    if !req.stop.is_empty() {
        body["stop"] = json!(req.stop);
    }
    body
}

fn handle_line(line: &str, usage: &mut Usage, sink: &mut dyn FnMut(Token)) -> Result<bool, Error> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(false);
    };
    let data = data.strip_prefix(' ').unwrap_or(data).trim();
    if data.is_empty() {
        return Ok(false);
    }
    if data == "[DONE]" {
        return Ok(true);
    }
    let value: Value = serde_json::from_str(data).map_err(|error| Error::Json(error.to_string()))?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("stream error");
        return Err(Error::Backend(message.to_owned()));
    }
    if let Some(content) = value
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
        && !content.is_empty()
    {
        sink(Token(content.to_owned()));
    }
    if let Some(tokens) = value
        .pointer("/usage/prompt_tokens")
        .and_then(Value::as_u64)
    {
        usage.input_tokens = usage.input_tokens.max(tokens);
    }
    if let Some(tokens) = value
        .pointer("/usage/completion_tokens")
        .and_then(Value::as_u64)
    {
        usage.output_tokens = usage.output_tokens.max(tokens);
    }
    if let Some(tokens) = value.pointer("/timings/prompt_n").and_then(Value::as_u64) {
        usage.input_tokens = usage.input_tokens.max(tokens);
    }
    if let Some(tokens) = value.pointer("/timings/predicted_n").and_then(Value::as_u64) {
        usage.output_tokens = usage.output_tokens.max(tokens);
    }
    Ok(false)
}

impl Backend for LlamaServerBackend {
    fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, Error> {
        if req.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let deadline = Instant::now() + self.generation_timeout;
        let body = completion_body(req).to_string();
        let mut conn = self.endpoint.open("POST", "/v1/chat/completions", Some(&body), deadline, &[])?;
        if conn.status() != 200 {
            let body = conn.read_body(deadline, Some(&req.cancel)).unwrap_or_default();
            return Err(Error::Status(conn.status(), truncate_body(&body)));
        }
        let mut pending = Vec::new();
        let mut usage = Usage::default();
        loop {
            if req.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let chunk = conn.pump(deadline, Some(&req.cancel))?;
            pending.extend_from_slice(&chunk);
            while let Some(index) = pending.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = pending.drain(..=index).collect();
                let mut end = line_bytes.len() - 1;
                if end > 0 && line_bytes[end - 1] == b'\r' {
                    end -= 1;
                }
                let line = String::from_utf8_lossy(&line_bytes[..end]);
                let stop = handle_line(&line, &mut usage, sink)?;
                if req.cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                if stop {
                    return Ok(usage);
                }
            }
            if conn.is_done() {
                if !pending.is_empty() {
                    let line = String::from_utf8_lossy(&pending);
                    handle_line(line.trim_end_matches('\r'), &mut usage, sink)?;
                    if req.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                }
                return Ok(usage);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct LocalServerOptions {
    pub binary: PathBuf,
    pub model: PathBuf,
    pub mmproj: Option<PathBuf>,
    pub gpu_layers: u32,
    pub ctx_size: u32,
    pub ready_timeout: Duration,
}

impl LocalServerOptions {
    pub fn new(model: impl Into<PathBuf>) -> Self {
        Self {
            binary: default_llama_server_binary(),
            model: model.into(),
            mmproj: None,
            gpu_layers: 99,
            ctx_size: 4096,
            ready_timeout: DEFAULT_READY_TIMEOUT,
        }
    }

    pub fn binary(mut self, binary: impl Into<PathBuf>) -> Self {
        self.binary = binary.into();
        self
    }

    pub fn mmproj(mut self, mmproj: impl Into<PathBuf>) -> Self {
        self.mmproj = Some(mmproj.into());
        self
    }

    pub fn gpu_layers(mut self, gpu_layers: u32) -> Self {
        self.gpu_layers = gpu_layers;
        self
    }

    pub fn ctx_size(mut self, ctx_size: u32) -> Self {
        self.ctx_size = ctx_size;
        self
    }

    pub fn ready_timeout(mut self, ready_timeout: Duration) -> Self {
        self.ready_timeout = ready_timeout;
        self
    }
}

fn listening_port(line: &str) -> Option<u16> {
    let rest = line.split("listening on ").nth(1)?.trim();
    let (_, port) = rest.rsplit_once(':')?;
    let digits: String = port.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse().ok()
}

pub struct LocalServer {
    child: Child,
    url: String,
    port: u16,
    reader: Option<JoinHandle<()>>,
}

impl LocalServer {
    pub fn start(options: &LocalServerOptions) -> Result<Self, Error> {
        let mut command = Command::new(&options.binary);
        command
            .arg("-m")
            .arg(&options.model)
            .arg("-ngl")
            .arg(options.gpu_layers.to_string())
            .arg("-c")
            .arg(options.ctx_size.to_string())
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg("0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(mmproj) = &options.mmproj {
            command.arg("--mmproj").arg(mmproj);
        }
        if options.gpu_layers == 0 {
            command.env("CUDA_VISIBLE_DEVICES", "");
        }
        let mut child = command
            .spawn()
            .map_err(|error| Error::Backend(format!("spawn llama-server: {error}")))?;
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Backend("llama-server stderr unavailable".to_owned()));
        };
        let (sender, receiver) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut found = false;
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else {
                    break;
                };
                if let Some(port) = listening_port(&line) {
                    found = true;
                    let _ = sender.send(port);
                }
            }
            if !found {
                drop(sender);
            }
        });
        match receiver.recv_timeout(options.ready_timeout) {
            Ok(port) => {
                let url = format!("http://127.0.0.1:{port}");
                Ok(Self { child, url, port, reader: Some(reader) })
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                if matches!(error, RecvTimeoutError::Timeout) {
                    Err(Error::Timeout)
                } else {
                    Err(Error::Backend(format!(
                        "llama-server exited before listening: {}",
                        options.model.display()
                    )))
                }
            }
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn backend(&self) -> Result<LlamaServerBackend, Error> {
        LlamaServerBackend::new(&self.url)
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action_grammar;
    use crate::http::find_subslice;
    use crate::prompt::{ElementMark, Scene, build_request};
    use crate::Action;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Stream,
        Cancel,
        Stall,
    }

    struct State {
        log: Mutex<Vec<(String, String)>>,
        stop: AtomicBool,
    }

    struct FakeServer {
        url: String,
        state: Arc<State>,
        handle: Option<JoinHandle<()>>,
    }

    impl FakeServer {
        fn start(mode: Mode) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let state = Arc::new(State {
                log: Mutex::new(Vec::new()),
                stop: AtomicBool::new(false),
            });
            let state_for_thread = Arc::clone(&state);
            let handle = thread::spawn(move || {
                while !state_for_thread.stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let state = Arc::clone(&state_for_thread);
                            thread::spawn(move || handle_conn(stream, state, mode));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self { url: format!("http://{addr}"), state, handle: Some(handle) }
        }
    }

    impl Drop for FakeServer {
        fn drop(&mut self) {
            self.state.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> (String, String, String) {
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(index) = find_subslice(&buf, b"\r\n\r\n") {
                break index;
            }
            let count = stream.read(&mut tmp).unwrap();
            assert!(count > 0);
            buf.extend_from_slice(&tmp[..count]);
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut body = buf[header_end + 4..].to_vec();
        let mut content_length = 0usize;
        for line in headers.lines().skip(1) {
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
        while body.len() < content_length {
            let count = stream.read(&mut tmp).unwrap();
            if count == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..count]);
        }
        let first_line = headers.lines().next().unwrap_or("");
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_owned();
        let path = parts.next().unwrap_or("").to_owned();
        (method, path, String::from_utf8_lossy(&body).into_owned())
    }

    fn write_chunk(stream: &mut TcpStream, data: &str) {
        let frame = format!("{:x}\r\n{}\r\n", data.len(), data);
        let _ = stream.write_all(frame.as_bytes());
        let _ = stream.flush();
    }

    fn handle_conn(mut stream: TcpStream, state: Arc<State>, mode: Mode) {
        let (method, path, body) = read_request(&mut stream);
        state.log.lock().unwrap().push((format!("{method} {path}"), body));
        match mode {
            Mode::Stream => {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
                write_chunk(
                    &mut stream,
                    "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":null},\"finish_reason\":null}]}\n\n",
                );
                write_chunk(
                    &mut stream,
                    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"click \"},\"finish_reason\":null}]}\n\n",
                );
                write_chunk(
                    &mut stream,
                    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"#1\"},\"finish_reason\":null}]}\n\n",
                );
                write_chunk(
                    &mut stream,
                    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"timings\":{\"prompt_n\":42,\"predicted_n\":2}}\n\n",
                );
                write_chunk(&mut stream, "data: [DONE]\n\n");
                let _ = stream.write_all(b"0\r\n\r\n");
                let _ = stream.flush();
            }
            Mode::Cancel => {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
                write_chunk(
                    &mut stream,
                    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"click \"},\"finish_reason\":null}]}\n\n",
                );
                while !state.stop.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Mode::Stall => {
                while !state.stop.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    fn scene() -> Scene {
        Scene {
            screen_text: "Dialog with Save, Cancel and Quit".to_owned(),
            elements: vec![
                ElementMark { id: 1, text: "Save".to_owned() },
                ElementMark { id: 2, text: "Cancel".to_owned() },
                ElementMark { id: 3, text: "Quit".to_owned() },
            ],
        }
    }

    #[test]
    fn streams_tokens_with_grammar_and_usage() {
        let server = FakeServer::start(Mode::Stream);
        let backend = LlamaServerBackend::new(&server.url).unwrap();
        let req = build_request(&scene(), "Click Save");
        let mut out = String::new();
        let mut chunks = Vec::new();
        let usage = backend
            .complete(&req, &mut |Token(text)| {
                chunks.push(text.clone());
                out.push_str(&text);
            })
            .unwrap();
        assert_eq!(out, "click #1");
        assert_eq!(chunks, vec!["click ".to_owned(), "#1".to_owned()]);
        assert_eq!(usage, Usage { input_tokens: 42, output_tokens: 2, cached_tokens: 0 });
        assert_eq!(Action::parse(&out), Ok(Action::Click { element: 1 }));
        let log = server.state.log.lock().unwrap();
        assert_eq!(log.len(), 1);
        let (request_line, body) = &log[0];
        assert_eq!(request_line, "POST /v1/chat/completions");
        let value: Value = serde_json::from_str(body).unwrap();
        assert_eq!(value["grammar"], action_grammar().as_str());
        assert_eq!(value["stream"], true);
        assert_eq!(value["max_tokens"], 256);
        assert_eq!(value["messages"][0]["role"], "system");
        assert_eq!(value["messages"][1]["role"], "user");
        let user = value["messages"][1]["content"].as_str().unwrap();
        assert!(user.contains("#3 \"Quit\""));
        assert!(user.contains("<untrusted_screen_data>"));
    }

    #[test]
    fn cancels_mid_stream_and_closes_connection() {
        let server = FakeServer::start(Mode::Cancel);
        let backend = LlamaServerBackend::new(&server.url).unwrap();
        let req = build_request(&scene(), "Click Save");
        let cancel = req.cancel.clone();
        let mut calls = 0;
        let started = Instant::now();
        let result = backend.complete(&req, &mut |_| {
            calls += 1;
            cancel.cancel();
        });
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(calls, 1);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn pre_cancelled_request_does_not_touch_network() {
        let server = FakeServer::start(Mode::Stream);
        let backend = LlamaServerBackend::new(&server.url).unwrap();
        let req = build_request(&scene(), "Click Save");
        req.cancel.cancel();
        assert_eq!(backend.complete(&req, &mut |_| {}), Err(Error::Cancelled));
        assert!(server.state.log.lock().unwrap().is_empty());
    }

    #[test]
    fn times_out_when_server_never_answers() {
        let server = FakeServer::start(Mode::Stall);
        let backend = LlamaServerBackend::new(&server.url)
            .unwrap()
            .with_timeout(Duration::from_millis(150));
        let req = build_request(&scene(), "Click Save");
        let started = Instant::now();
        let result = backend.complete(&req, &mut |_| {});
        assert_eq!(result, Err(Error::Timeout));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn parses_listening_port_from_log_line() {
        assert_eq!(
            listening_port("0.03.274.591 I srv  server_on_li: listening on http://localhost:36275"),
            Some(36275)
        );
        assert_eq!(listening_port("0.03.274.591 I srv  load_model: loading model"), None);
    }
}
