use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::http::{Conn, Endpoint, truncate_body};
use crate::prompt::render_prompt;
use crate::{Backend, CancelToken, Error, Image, Request, Token, Usage};

#[derive(Clone, Debug)]
pub struct SessionSpec {
    pub model: String,
    pub title: Option<String>,
    pub directory: Option<String>,
    pub permissions: Vec<Value>,
}

impl SessionSpec {
    pub fn new(model: impl Into<String>) -> Self {
        Self { model: model.into(), title: None, directory: None, permissions: Vec::new() }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn directory(mut self, directory: impl Into<String>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    pub fn permissions(mut self, permissions: Vec<Value>) -> Self {
        self.permissions = permissions;
        self
    }
}

fn split_model(model: &str) -> Option<(&str, &str)> {
    if model.chars().any(char::is_whitespace) {
        return None;
    }
    let (provider, id) = model.split_once('/')?;
    if provider.is_empty() || id.is_empty() {
        return None;
    }
    Some((provider, id))
}

pub struct Client {
    endpoint: Endpoint,
    auth: Option<String>,
}

impl Client {
    pub fn new(base_url: impl AsRef<str>, password: Option<&str>, timeout: Duration) -> Result<Self, Error> {
        let endpoint = Endpoint::new(base_url.as_ref(), timeout)?;
        let auth = password.map(|password| format!("Basic {}", STANDARD.encode(format!("opencode:{password}").as_bytes())));
        Ok(Self { endpoint, auth })
    }

    pub fn timeout(&self) -> Duration {
        self.endpoint.timeout()
    }

    pub fn model_supports_images(&self, model: &str) -> Result<Option<bool>, Error> {
        let Some((provider, id)) = split_model(model) else {
            return Ok(None);
        };
        let value = self.request_ok("GET", "/api/model", None)?;
        let Some(models) = value.get("data").and_then(Value::as_array) else {
            return Ok(None);
        };
        let Some(entry) = models.iter().find(|entry| {
            entry.get("providerID").and_then(Value::as_str) == Some(provider)
                && entry.get("id").and_then(Value::as_str) == Some(id)
        }) else {
            return Ok(None);
        };
        let supported = entry
            .get("capabilities")
            .and_then(|capabilities| capabilities.get("input"))
            .and_then(Value::as_array)
            .map(|inputs| inputs.iter().any(|input| input.as_str() == Some("image")));
        Ok(supported)
    }

    pub fn discover(timeout: Duration) -> Result<Self, Error> {
        let url = match std::env::var("LUPA_OPENCODE_URL") {
            Ok(url) => url,
            Err(_) => {
                let output = command_output_with_timeout("opencode", &["service", "status"], timeout)?;
                if !output.status.success() {
                    return Err(Error::Http(format!(
                        "opencode service status failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    )));
                }
                let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                if !text.starts_with("http") {
                    return Err(Error::Http(format!("unexpected opencode service status: {text}")));
                }
                text
            }
        };
        let password = match std::env::var("LUPA_OPENCODE_PASSWORD") {
            Ok(password) => Some(password),
            Err(_) => {
                let Some(home) = std::env::var_os("HOME") else {
                    return Self::new(url, None, timeout);
                };
                let config_dir = std::env::var_os("XDG_CONFIG_HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| std::path::PathBuf::from(&home).join(".config"));
                let path = config_dir.join("opencode").join("service.json");
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let value: Value = serde_json::from_str(&text).map_err(|error| Error::Json(error.to_string()))?;
                        value.get("password").and_then(Value::as_str).map(str::to_owned)
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => return Err(Error::Http(error.to_string())),
                }
            }
        };
        Self::new(url, password.as_deref(), timeout)
    }

    pub fn create_session(&self, spec: &SessionSpec) -> Result<String, Error> {
        let Some((provider, id)) = split_model(&spec.model) else {
            return Err(Error::Protocol(format!("model must be provider/model: {}", spec.model)));
        };
        let mut body = json!({"model": {"providerID": provider, "id": id}});
        if let Some(title) = &spec.title {
            body["title"] = json!(title);
        }
        if let Some(directory) = &spec.directory {
            body["location"] = json!({"directory": directory});
        }
        if !spec.permissions.is_empty() {
            body["permissions"] = json!(spec.permissions);
        }
        let value = self.request_ok("POST", "/api/session", Some(&body.to_string()))?;
        value
            .pointer("/data/id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Protocol("session id missing".to_owned()))
    }

    pub fn prompt(&self, session_id: &str, text: &str) -> Result<(), Error> {
        self.prompt_with_image(session_id, text, None)
    }

    pub fn prompt_with_image(
        &self,
        session_id: &str,
        text: &str,
        image: Option<&Image>,
    ) -> Result<(), Error> {
        let mut body = json!({"text": text});
        if let Some(image) = image {
            let (ext, mime) = match image.mime.as_str() {
                "" => ("png", "image/png"),
                "image/jpeg" | "image/jpg" => ("jpg", "image/jpeg"),
                "image/webp" => ("webp", "image/webp"),
                other => ("png", other),
            };
            body["files"] = json!([{
                "uri": format!("data:{mime};base64,{}", STANDARD.encode(&image.data)),
                "source": {"type": "inline"},
                "name": format!("screen.{ext}"),
                "description": "current screen capture"
            }]);
        }
        self.request_ok(
            "POST",
            &format!("/api/session/{session_id}/prompt"),
            Some(&body.to_string()),
        )?;
        Ok(())
    }

    pub fn events(&self, session_id: &str) -> Result<Events, Error> {
        let deadline = Instant::now() + self.timeout();
        let mut conn = self.open("GET", "/api/event", None, deadline)?;
        if conn.status() != 200 {
            let body = conn.read_body(deadline, None).unwrap_or_default();
            return Err(Error::Status(conn.status(), truncate_body(&body)));
        }
        let mut events = Events {
            conn,
            pending: Vec::new(),
            data_lines: Vec::new(),
            session_id: session_id.to_owned(),
        };
        loop {
            match events.next_event(deadline.saturating_duration_since(Instant::now()), None)? {
                Some(event) if event.get("type").and_then(Value::as_str) == Some("server.connected") => return Ok(events),
                Some(_) => {}
                None => return Err(Error::Timeout),
            }
        }
    }

    pub fn interrupt(&self, session_id: &str) -> Result<(), Error> {
        self.request_ok("POST", &format!("/api/session/{session_id}/interrupt"), None)?;
        Ok(())
    }

    pub fn delete_session(&self, session_id: &str) -> Result<(), Error> {
        self.request_ok("DELETE", &format!("/api/session/{session_id}"), None)?;
        Ok(())
    }

    fn open(&self, method: &str, path: &str, body: Option<&str>, deadline: Instant) -> Result<Conn, Error> {
        let headers: Vec<(&str, &str)> = self
            .auth
            .as_deref()
            .map(|auth| vec![("Authorization", auth)])
            .unwrap_or_default();
        self.endpoint.open(method, path, body, deadline, &headers)
    }

    fn request_raw(&self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, Vec<u8>), Error> {
        let headers: Vec<(&str, &str)> = self
            .auth
            .as_deref()
            .map(|auth| vec![("Authorization", auth)])
            .unwrap_or_default();
        self.endpoint.request_raw(method, path, body, &headers)
    }

    fn request_ok(&self, method: &str, path: &str, body: Option<&str>) -> Result<Value, Error> {
        let (status, body) = self.request_raw(method, path, body)?;
        if !(200..300).contains(&status) {
            return Err(Error::Status(status, truncate_body(&body)));
        }
        if body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&body).map_err(|error| Error::Json(error.to_string()))
    }
}

fn command_output_with_timeout(program: &str, args: &[&str], timeout: Duration) -> Result<std::process::Output, Error> {
    let program = program.to_owned();
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = std::process::Command::new(program).args(args).output();
        let _ = sender.send(result);
    });
    match receiver.recv_timeout(timeout) {
        Ok(result) => result.map_err(|error| Error::Http(format!("opencode service status: {error}"))),
        Err(_) => Err(Error::Timeout),
    }
}

pub struct Events {
    conn: Conn,
    pending: Vec<u8>,
    data_lines: Vec<String>,
    session_id: String,
}

impl Events {
    pub fn next_event(&mut self, timeout: Duration, cancel: Option<&CancelToken>) -> Result<Option<Value>, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(cancel) = cancel
                && cancel.is_cancelled()
            {
                return Err(Error::Cancelled);
            }
            while let Some(index) = self.pending.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = self.pending.drain(..=index).collect();
                let mut end = line_bytes.len() - 1;
                if end > 0 && line_bytes[end - 1] == b'\r' {
                    end -= 1;
                }
                let line = String::from_utf8_lossy(&line_bytes[..end]).into_owned();
                if line.is_empty() {
                    if !self.data_lines.is_empty() {
                        let joined = self.data_lines.join("\n");
                        self.data_lines.clear();
                        let value: Value =
                            serde_json::from_str(&joined).map_err(|error| Error::Json(error.to_string()))?;
                        if value.get("type").and_then(Value::as_str) == Some("server.connected") {
                            return Ok(Some(value));
                        }
                        if let Some(session_id) = value.pointer("/data/sessionID").and_then(Value::as_str)
                            && session_id != self.session_id
                        {
                            continue;
                        }
                        return Ok(Some(value));
                    }
                    continue;
                }
                if line.starts_with(':') {
                    continue;
                }
                if let Some(rest) = line.strip_prefix("data:") {
                    let rest = rest.strip_prefix(' ').unwrap_or(rest);
                    self.data_lines.push(rest.to_owned());
                }
            }
            if self.conn.is_done() {
                return Err(Error::Protocol("event stream closed".to_owned()));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            match self.conn.pump(deadline, cancel) {
                Ok(chunk) => {
                    if !chunk.is_empty() {
                        self.pending.extend_from_slice(&chunk);
                    }
                }
                Err(Error::Timeout) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }
}

pub struct OpencodeBackend {
    client: Client,
    model: String,
    generation_timeout: Duration,
    sessions: Mutex<HashMap<ThreadId, String>>,
    image_support: OnceLock<bool>,
}

impl OpencodeBackend {
    pub fn new(
        base_url: impl Into<String>,
        password: Option<&str>,
        model: impl Into<String>,
    ) -> Result<Self, Error> {
        let base_url = base_url.into();
        let client = Client::new(&base_url, password, Duration::from_secs(10))?;
        Self::from_client(client, model)
    }

    pub fn from_client(client: Client, model: impl Into<String>) -> Result<Self, Error> {
        let model = model.into();
        ensure_free_model(&model, Some(&client))?;
        Ok(Self {
            client,
            model,
            generation_timeout: Duration::from_secs(120),
            sessions: Mutex::new(HashMap::new()),
            image_support: OnceLock::new(),
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.generation_timeout = timeout;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    fn create_session(&self) -> Result<String, Error> {
        let spec = SessionSpec::new(self.model.clone())
            .title("lupa-mind")
            .permissions(tool_denies());
        self.client.create_session(&spec)
    }

    fn session_for_thread(&self) -> Result<String, Error> {
        let thread = thread::current().id();
        if let Some(session_id) = self.sessions.lock().unwrap().get(&thread).cloned() {
            return Ok(session_id);
        }
        let session_id = self.create_session()?;
        self.sessions
            .lock()
            .unwrap()
            .insert(thread, session_id.clone());
        Ok(session_id)
    }

    fn delete_session(&self, session_id: &str) {
        let _ = self.client.delete_session(session_id);
    }

    fn interrupt(&self, session_id: &str) {
        let _ = self.client.interrupt(session_id);
    }

    fn run(&self, session_id: &str, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, Error> {
        if req.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let events = self.client.events(session_id)?;
        let result = self.stream(events, session_id, req, sink);
        if result.is_err() {
            self.interrupt(session_id);
        }
        result
    }

    fn stream(
        &self,
        mut events: Events,
        session_id: &str,
        req: &Request,
        sink: &mut dyn FnMut(Token),
    ) -> Result<Usage, Error> {
        if req.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let prompt = render_prompt(req);
        self.client
            .prompt_with_image(session_id, &prompt, req.image.as_ref())?;

        let deadline = Instant::now() + self.generation_timeout;
        let mut usage = Usage::default();
        let mut saw_token = false;
        loop {
            if req.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Timeout);
            }
            let Some(event) = events.next_event(remaining, Some(&req.cancel))? else {
                return Err(Error::Timeout);
            };
            let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
            let data = event.get("data").cloned().unwrap_or(Value::Null);
            if let Some(session_id_value) = data.get("sessionID").and_then(Value::as_str)
                && session_id_value != session_id
            {
                continue;
            }
            if is_tool_event(event_type) {
                return Err(Error::Backend("model attempted tool use".to_owned()));
            }
            match event_type {
                "session.text.delta" => {
                    if let Some(delta) = data.get("delta").and_then(Value::as_str)
                        && !delta.is_empty()
                    {
                        sink(Token(delta.to_owned()));
                        saw_token = true;
                    }
                    if req.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                }
                "session.text.ended" => {
                    if !saw_token
                        && let Some(text) = data.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        sink(Token(text.to_owned()));
                        saw_token = true;
                    }
                    if req.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                }
                "session.step.ended" => {
                    if let Some(tokens) = data.get("tokens") {
                        usage.input_tokens += number(tokens.get("input"));
                        usage.output_tokens +=
                            number(tokens.get("output")) + number(tokens.get("reasoning"));
                        usage.cached_tokens += number(tokens.pointer("/cache/read"));
                    }
                }
                "session.execution.succeeded" => return Ok(usage),
                "session.execution.failed" => {
                    let message = data
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("session execution failed");
                    return Err(Error::Backend(message.to_owned()));
                }
                "session.execution.interrupted" => return Err(Error::Cancelled),
                _ => {}
            }
        }
    }
}

fn tool_denies() -> Vec<Value> {
    vec![
        json!({"action": "*", "resource": "*", "effect": "deny"}),
        json!({"action": "question", "resource": "*", "effect": "allow"}),
    ]
}

fn is_tool_event(event_type: &str) -> bool {
    event_type.starts_with("session.tool.") || event_type == "permission.asked"
}

fn number(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as u64
}

pub fn model_accepts_images(model: &str) -> bool {
    let id = split_model(model)
        .map(|(_, id)| id)
        .unwrap_or(model)
        .to_ascii_lowercase();
    const MARKERS: &[&str] = &["-vl", "vl-", "vision", "llava", "multimodal", "-omni", "gemma"];
    MARKERS.iter().any(|marker| id.contains(marker))
}

impl Backend for OpencodeBackend {
    fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, Error> {
        if req.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let session_id = self.session_for_thread()?;
        self.run(&session_id, req, sink)
    }

    fn accepts_images(&self) -> bool {
        *self.image_support.get_or_init(|| {
            self.client
                .model_supports_images(&self.model)
                .ok()
                .flatten()
                .unwrap_or_else(|| model_accepts_images(&self.model))
        })
    }

    fn end_session(&self) {
        let session_id = self
            .sessions
            .lock()
            .unwrap()
            .remove(&thread::current().id());
        if let Some(session_id) = session_id {
            self.delete_session(&session_id);
        }
    }
}

fn model_is_zero_cost(entry: &Value) -> bool {
    let Some(costs) = entry.get("cost").and_then(Value::as_array) else {
        return false;
    };
    if costs.is_empty() {
        return false;
    }
    costs.iter().all(|cost| {
        let input = cost.get("input").and_then(Value::as_f64);
        let output = cost.get("output").and_then(Value::as_f64);
        if input != Some(0.0) || output != Some(0.0) {
            return false;
        }
        if let Some(cache) = cost.get("cache") {
            let read = cache.get("read").and_then(Value::as_f64).unwrap_or(0.0);
            let write = cache.get("write").and_then(Value::as_f64).unwrap_or(0.0);
            if read != 0.0 || write != 0.0 {
                return false;
            }
        }
        true
    })
}

pub fn ensure_free_model(model: &str, client: Option<&Client>) -> Result<(), Error> {
    let Some((provider, id)) = split_model(model) else {
        return Err(Error::PaidModelRejected(model.to_owned()));
    };
    if id.ends_with("-free") {
        return Ok(());
    }
    if provider != "opencode" {
        return Err(Error::PaidModelRejected(model.to_owned()));
    }
    let Some(client) = client else {
        return Ok(());
    };
    let value = client.request_ok("GET", "/api/model", None)?;
    let models = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Protocol("model list missing".to_owned()))?;
    let found = models.iter().find(|entry| {
        entry.get("providerID").and_then(Value::as_str) == Some(provider)
            && entry.get("id").and_then(Value::as_str) == Some(id)
    });
    if found.is_some_and(model_is_zero_cost) {
        Ok(())
    } else {
        Err(Error::PaidModelRejected(model.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::find_subslice;
    use crate::prompt::{ElementMark, Scene, build_request};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};

    struct LoggedRequest {
        method: String,
        path: String,
        headers: String,
        body: String,
    }

    struct MockState {
        log: Mutex<Vec<LoggedRequest>>,
        prompted: Mutex<bool>,
        prompt_cv: Condvar,
        cancel_mode: bool,
        interrupted: AtomicBool,
    }

    struct MockServer {
        url: String,
        state: Arc<MockState>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl MockServer {
        fn start(cancel_mode: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let state = Arc::new(MockState {
                log: Mutex::new(Vec::new()),
                prompted: Mutex::new(false),
                prompt_cv: Condvar::new(),
                cancel_mode,
                interrupted: AtomicBool::new(false),
            });
            let stop = Arc::new(AtomicBool::new(false));
            let state_for_thread = Arc::clone(&state);
            let stop_for_thread = Arc::clone(&stop);
            let handle = thread::spawn(move || loop {
                if stop_for_thread.load(Ordering::SeqCst) {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = Arc::clone(&state_for_thread);
                        let stop = Arc::clone(&stop_for_thread);
                        thread::spawn(move || handle_conn(stream, state, stop));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            });
            Self { url: format!("http://{addr}"), state, stop, handle: Some(handle) }
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> (String, String, String, String) {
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
        (method, path, headers, String::from_utf8_lossy(&body).into_owned())
    }

    fn write_response(stream: &mut TcpStream, status: u16, body: &str) {
        let reason = match status {
            200 => "OK",
            204 => "No Content",
            _ => "Error",
        };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    }

    fn write_chunk(stream: &mut TcpStream, data: &str) {
        let frame = format!("{:x}\r\n{}\r\n", data.len(), data);
        let _ = stream.write_all(frame.as_bytes());
        let _ = stream.flush();
    }

    fn handle_conn(mut stream: TcpStream, state: Arc<MockState>, stop: Arc<AtomicBool>) {
        let (method, path, headers, body) = read_request(&mut stream);
        state.log.lock().unwrap().push(LoggedRequest {
            method: method.clone(),
            path: path.clone(),
            headers,
            body,
        });
        if path == "/api/event" {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            );
            let _ = stream.flush();
            write_chunk(&mut stream, "data: {\"type\":\"server.connected\",\"data\":{\"stream\":\"s\"}}\n\n");
            let mut prompted = state.prompted.lock().unwrap();
            while !*prompted && !stop.load(Ordering::SeqCst) {
                let (guard, _) = state.prompt_cv.wait_timeout(prompted, Duration::from_millis(50)).unwrap();
                prompted = guard;
            }
            drop(prompted);
            if state.cancel_mode {
                write_chunk(
                    &mut stream,
                    "data: {\"type\":\"session.text.delta\",\"data\":{\"sessionID\":\"ses_mock\",\"assistantMessageID\":\"msg_1\",\"ordinal\":0,\"delta\":\"click \"}}\n\n",
                );
                while !state.interrupted.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                return;
            }
            write_chunk(
                &mut stream,
                "data: {\"type\":\"session.text.delta\",\"data\":{\"sessionID\":\"ses_other\",\"delta\":\"WRONG\"}}\n\n",
            );
            write_chunk(
                &mut stream,
                "data: {\"type\":\"session.text.delta\",\"data\":{\"sessionID\":\"ses_mock\",\"assistantMessageID\":\"msg_1\",\"ordinal\":0,\"delta\":\"click \"}}\n\n",
            );
            write_chunk(
                &mut stream,
                "data: {\"type\":\"session.text.delta\",\"data\":{\"sessionID\":\"ses_mock\",\"assistantMessageID\":\"msg_1\",\"ordinal\":0,\"delta\":\"#1\"}}\n\n",
            );
            write_chunk(
                &mut stream,
                "data: {\"type\":\"session.text.ended\",\"data\":{\"sessionID\":\"ses_mock\",\"assistantMessageID\":\"msg_1\",\"ordinal\":0,\"text\":\"click #1\"}}\n\n",
            );
            write_chunk(
                &mut stream,
                "data: {\"type\":\"session.step.ended\",\"data\":{\"sessionID\":\"ses_mock\",\"assistantMessageID\":\"msg_1\",\"finish\":\"stop\",\"tokens\":{\"input\":10,\"output\":5,\"reasoning\":2,\"cache\":{\"read\":4,\"write\":0}}}}\n\n",
            );
            write_chunk(
                &mut stream,
                "data: {\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"ses_mock\"}}\n\n",
            );
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
            return;
        }
        match (method.as_str(), path.as_str()) {
            ("GET", "/api/model") => write_response(
                &mut stream,
                200,
                r#"{"data":[{"providerID":"opencode","id":"zero-model","cost":[{"input":0,"output":0,"cache":{"read":0,"write":0}}]},{"providerID":"opencode","id":"paid-model","cost":[{"input":1.5,"output":7.5,"cache":{"read":0,"write":0}}]},{"providerID":"opencode","id":"muse-ember-1.1-free","capabilities":{"input":["text","image"]},"cost":[{"input":0,"output":0,"cache":{"read":0,"write":0}}]},{"providerID":"opencode","id":"flint-v1.1-free","capabilities":{"input":["text"]},"cost":[{"input":0,"output":0,"cache":{"read":0,"write":0}}]},{"providerID":"claude-agent","id":"opus","cost":[]}]}"#,
            ),
            ("POST", "/api/session") => write_response(&mut stream, 200, r#"{"data":{"id":"ses_mock"}}"#),
            ("POST", "/api/session/ses_mock/prompt") => {
                {
                    let mut prompted = state.prompted.lock().unwrap();
                    *prompted = true;
                    state.prompt_cv.notify_all();
                }
                write_response(&mut stream, 200, r#"{"data":{"id":"msg_1"}}"#);
            }
            ("POST", "/api/session/ses_mock/interrupt") => {
                state.interrupted.store(true, Ordering::SeqCst);
                write_response(&mut stream, 200, r#"{"data":{"interrupted":true}}"#);
            }
            ("DELETE", "/api/session/ses_mock") => write_response(&mut stream, 204, ""),
            _ => write_response(&mut stream, 404, r#"{"message":"not found"}"#),
        }
    }

    #[test]
    fn allowlist_suffix_and_deferred_opencode_check() {
        for model in [
            "opencode/muse-ember-1.1-free",
            "opencode/subq-savant-1.4-free",
            "opencode/flint-v1.1-free",
            "opencode/hy4-flash-free",
            "opencode/iceman-free",
            "opencode/nemotron-3.5-super-vl-free",
            "opencode/mimo-v2.6-flash-free",
            "opencode/nemotron-3.5-lightning-free",
            "opencode/deepseek-v4.1-flash-free",
            "opencode-go/subq-savant-1.4-free",
            "opencode-go/iceman-contributor-free",
        ] {
            assert_eq!(ensure_free_model(model, None), Ok(()), "{model}");
        }
        assert_eq!(ensure_free_model("opencode/big-pickle", None), Ok(()));
        assert_eq!(
            ensure_free_model("opencode-go/deepseek-v4.1-flash", None),
            Err(Error::PaidModelRejected("opencode-go/deepseek-v4.1-flash".to_owned()))
        );
        assert_eq!(
            ensure_free_model("claude-agent/opus", None),
            Err(Error::PaidModelRejected("claude-agent/opus".to_owned()))
        );
        assert_eq!(
            ensure_free_model("no-slash", None),
            Err(Error::PaidModelRejected("no-slash".to_owned()))
        );
        assert_eq!(
            ensure_free_model("opencode/", None),
            Err(Error::PaidModelRejected("opencode/".to_owned()))
        );
        assert_eq!(
            ensure_free_model("opencode/free with space", None),
            Err(Error::PaidModelRejected("opencode/free with space".to_owned()))
        );
        let server = MockServer::start(false);
        let client = Client::new(&server.url, None, Duration::from_secs(5)).unwrap();
        assert_eq!(ensure_free_model("opencode/zero-model", Some(&client)), Ok(()));
        assert_eq!(
            ensure_free_model("opencode/big-pickle", Some(&client)),
            Err(Error::PaidModelRejected("opencode/big-pickle".to_owned()))
        );
        assert_eq!(
            ensure_free_model("opencode/paid-model", Some(&client)),
            Err(Error::PaidModelRejected("opencode/paid-model".to_owned()))
        );
    }

    #[test]
    fn paid_models_are_rejected_and_zero_cost_opencode_models_pass() {
        let server = MockServer::start(false);
        assert!(OpencodeBackend::new(&server.url, None, "opencode/test-free").is_ok());
        assert!(OpencodeBackend::new(&server.url, None, "opencode/zero-model").is_ok());
        assert_eq!(
            OpencodeBackend::new(&server.url, None, "opencode/paid-model").err(),
            Some(Error::PaidModelRejected("opencode/paid-model".to_owned()))
        );
        assert_eq!(
            OpencodeBackend::new(&server.url, None, "opencode/missing-model").err(),
            Some(Error::PaidModelRejected("opencode/missing-model".to_owned()))
        );
        assert_eq!(
            OpencodeBackend::new(&server.url, None, "opencode-go/paid").err(),
            Some(Error::PaidModelRejected("opencode-go/paid".to_owned()))
        );
        assert_eq!(
            OpencodeBackend::new(&server.url, None, "claude-agent/opus").err(),
            Some(Error::PaidModelRejected("claude-agent/opus".to_owned()))
        );
        assert_eq!(
            OpencodeBackend::new(&server.url, None, "bad model").err(),
            Some(Error::PaidModelRejected("bad model".to_owned()))
        );
    }

    #[test]
    fn streams_tokens_usage_and_reuses_session_for_worker() {
        let server = MockServer::start(false);
        let backend = OpencodeBackend::new(&server.url, Some("pw"), "opencode/test-free").unwrap();
        let scene = Scene {
            screen_text: "Dialog".to_owned(),
            elements: vec![ElementMark { id: 1, text: "Save".to_owned() }],
        };
        let mut req = build_request(&scene, "Click Save");
        req.image = Some(Image::png(vec![137, 80, 78, 71, 13, 10, 26, 10]));
        let mut out = String::new();
        let usage = backend.complete(&req, &mut |Token(text)| out.push_str(&text)).unwrap();
        assert_eq!(out, "click #1");
        assert_eq!(
            usage,
            Usage {
                input_tokens: 10,
                output_tokens: 7,
                cached_tokens: 4,
            }
        );
        let mut out = String::new();
        backend.complete(&req, &mut |Token(text)| out.push_str(&text)).unwrap();
        assert_eq!(out, "click #1");
        {
            let log = server.state.log.lock().unwrap();
            let creates = log
                .iter()
                .filter(|r| r.method == "POST" && r.path == "/api/session")
                .count();
            assert_eq!(creates, 1);
            let prompts = log
                .iter()
                .filter(|r| r.method == "POST" && r.path == "/api/session/ses_mock/prompt")
                .count();
            assert_eq!(prompts, 2);
            assert!(!log.iter().any(|r| r.method == "DELETE"));
            let expected_auth = format!("Basic {}", STANDARD.encode(b"opencode:pw"));
            assert!(log.iter().all(|r| r.headers.contains(&format!("Authorization: {expected_auth}"))));
            let create = log.iter().find(|r| r.method == "POST" && r.path == "/api/session").unwrap();
            assert!(create.body.contains("\"effect\":\"deny\""));
            assert!(create.body.contains("\"action\":\"*\""));
            assert!(create.body.contains("\"providerID\":\"opencode\""));
            assert!(create.body.contains("\"id\":\"test-free\""));
            let prompt = log
                .iter()
                .find(|r| r.path == "/api/session/ses_mock/prompt")
                .unwrap();
            assert!(prompt.body.contains("untrusted_screen_data"));
            assert!(prompt.body.contains("GBNF"));
            assert!(prompt.body.contains("An image of the current screen is attached."));
            assert!(prompt.body.contains("\"files\""));
            assert!(prompt.body.contains("data:image/png;base64,iVBORw0KGgo="));
            assert!(prompt.body.contains("\"inline\""));
            assert!(prompt.body.contains("screen.png"));
        }
        backend.end_session();
        let log = server.state.log.lock().unwrap();
        assert!(log.iter().any(|r| r.method == "DELETE" && r.path == "/api/session/ses_mock"));
    }

    #[test]
    fn prompt_omits_files_without_image() {
        let server = MockServer::start(false);
        let client = Client::new(&server.url, None, Duration::from_secs(5)).unwrap();
        client.prompt("ses_mock", "hello").unwrap();
        let log = server.state.log.lock().unwrap();
        let prompt = log.iter().find(|r| r.path == "/api/session/ses_mock/prompt").unwrap();
        assert!(!prompt.body.contains("\"files\""));
        assert!(!prompt.body.contains("image"));
    }

    #[test]
    fn vision_capable_models_accept_images() {
        assert!(model_accepts_images("opencode/nemotron-3.5-super-vl-free"));
        assert!(!model_accepts_images("opencode/mimo-v2.6-flash-free"));
        assert!(!model_accepts_images("opencode/deepseek-v4.1-flash-free"));
        let server = MockServer::start(false);
        let vision = OpencodeBackend::new(&server.url, None, "opencode/nemotron-3.5-super-vl-free").unwrap();
        assert!(vision.accepts_images());
        let server_vision = OpencodeBackend::new(&server.url, None, "opencode/muse-ember-1.1-free").unwrap();
        assert!(server_vision.accepts_images());
        let server_text = OpencodeBackend::new(&server.url, None, "opencode/flint-v1.1-free").unwrap();
        assert!(!server_text.accepts_images());
        let text = OpencodeBackend::new(&server.url, None, "opencode/test-free").unwrap();
        assert!(!text.accepts_images());
    }

    #[test]
    fn cancels_mid_stream_and_interrupts_llm() {
        let server = MockServer::start(true);
        let backend = OpencodeBackend::new(&server.url, Some("pw"), "opencode/test-free").unwrap();
        let req = build_request(&Scene::default(), "click");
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
        let log = server.state.log.lock().unwrap();
        assert!(log.iter().any(|r| r.method == "POST" && r.path == "/api/session/ses_mock/interrupt"));
        assert!(!log.iter().any(|r| r.method == "DELETE"));
        drop(log);
        backend.end_session();
        let log = server.state.log.lock().unwrap();
        assert!(log.iter().any(|r| r.method == "DELETE" && r.path == "/api/session/ses_mock"));
    }

    #[test]
    fn pre_cancelled_request_does_not_touch_network() {
        let server = MockServer::start(false);
        let backend = OpencodeBackend::new(&server.url, None, "opencode/test-free").unwrap();
        let req = build_request(&Scene::default(), "click");
        req.cancel.cancel();
        assert_eq!(backend.complete(&req, &mut |_| {}), Err(Error::Cancelled));
        assert!(server.state.log.lock().unwrap().is_empty());
    }

    #[test]
    fn tool_events_are_detected() {
        assert!(is_tool_event("session.tool.called"));
        assert!(is_tool_event("session.tool.input.started"));
        assert!(is_tool_event("permission.asked"));
        assert!(!is_tool_event("session.text.delta"));
        assert!(!is_tool_event("session.execution.succeeded"));
    }

    #[test]
    fn client_events_timeout_keeps_stream_alive() {
        let server = MockServer::start(false);
        let client = Client::new(&server.url, Some("pw"), Duration::from_secs(5)).unwrap();
        let mut events = client.events("ses_mock").unwrap();
        assert_eq!(events.next_event(Duration::from_millis(30), None).unwrap(), None);
        client.prompt("ses_mock", "hello").unwrap();
        let first = events.next_event(Duration::from_secs(2), None).unwrap().unwrap();
        assert_eq!(first.get("type").and_then(Value::as_str), Some("session.text.delta"));
        assert_eq!(first.pointer("/data/delta").and_then(Value::as_str), Some("click "));
    }

    #[test]
    fn base_url_parsing_and_base64() {
        assert_eq!(
            crate::http::parse_base_url("http://127.0.0.1:49374").unwrap(),
            ("127.0.0.1:49374".to_owned(), "127.0.0.1".to_owned(), 49374, String::new())
        );
        assert_eq!(
            crate::http::parse_base_url("http://localhost:8080/prefix/").unwrap(),
            ("localhost:8080".to_owned(), "localhost".to_owned(), 8080, "/prefix".to_owned())
        );
        assert!(crate::http::parse_base_url("https://example.com").is_err());
        assert_eq!(STANDARD.encode(b"opencode:pw"), "b3BlbmNvZGU6cHc=");
    }
}
