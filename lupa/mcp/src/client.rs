use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::PROTOCOL_VERSION;

#[derive(Debug)]
pub enum ClientError {
    Io(io::Error),
    Json(String),
    Rpc { code: i64, message: String },
    Tool(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io: {error}"),
            Self::Json(message) => write!(f, "json: {message}"),
            Self::Rpc { code, message } => write!(f, "rpc error {code}: {message}"),
            Self::Tool(message) => write!(f, "tool error: {message}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct Client {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    next_id: u64,
}

impl Client {
    pub fn connect(path: &Path) -> io::Result<Self> {
        Self::from_stream(UnixStream::connect(path)?)
    }

    pub fn from_stream(stream: UnixStream) -> io::Result<Self> {
        let reader = BufReader::new(stream.try_clone()?);
        Ok(Self { writer: stream, reader, next_id: 1 })
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.writer.set_read_timeout(timeout)
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.writer.set_write_timeout(timeout)
    }

    fn write_value(&mut self, value: &Value) -> Result<(), ClientError> {
        let bytes = serde_json::to_vec(value).map_err(|error| ClientError::Json(error.to_string()))?;
        self.writer.write_all(&bytes)?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()?;
        Ok(())
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut message = json!({ "jsonrpc": "2.0", "id": id, "method": method });
        if !params.is_null() {
            message["params"] = params;
        }
        self.write_value(&message)?;
        loop {
            let mut line = String::new();
            let read = self.reader.read_line(&mut line)?;
            if read == 0 {
                return Err(ClientError::Io(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "server closed connection",
                )));
            }
            let value: Value =
                serde_json::from_str(line.trim()).map_err(|error| ClientError::Json(error.to_string()))?;
            if value.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = value.get("error") {
                return Err(ClientError::Rpc {
                    code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("rpc error")
                        .to_owned(),
                });
            }
            return value
                .get("result")
                .cloned()
                .ok_or_else(|| ClientError::Json("missing result".to_owned()));
        }
    }

    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), ClientError> {
        let mut message = json!({ "jsonrpc": "2.0", "method": method });
        if !params.is_null() {
            message["params"] = params;
        }
        self.write_value(&message)
    }

    pub fn initialize(&mut self, client_name: &str) -> Result<Value, ClientError> {
        let result = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": client_name, "version": env!("CARGO_PKG_VERSION") }
            }),
        )?;
        self.notify("notifications/initialized", Value::Null)?;
        Ok(result)
    }

    pub fn call_tool(&mut self, name: &str, arguments: Value) -> Result<Value, ClientError> {
        let result = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )?;
        if result.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            let message = content_text(&result).unwrap_or("tool error").to_owned();
            return Err(ClientError::Tool(message));
        }
        Ok(result)
    }
}

pub fn content_text(result: &Value) -> Option<&str> {
    result
        .get("content")?
        .as_array()?
        .first()?
        .get("text")?
        .as_str()
}

fn pump<R: BufRead>(stream: UnixStream, reader: &mut R, writer: &mut dyn Write) -> io::Result<()> {
    let mut sock_writer = stream;
    let mut sock_reader = BufReader::new(sock_writer.try_clone()?);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let expects_response = match serde_json::from_str::<Value>(trimmed) {
            Ok(Value::Object(obj)) => obj.contains_key("id"),
            Ok(_) => true,
            Err(_) => true,
        };
        sock_writer.write_all(trimmed.as_bytes())?;
        sock_writer.write_all(b"\n")?;
        sock_writer.flush()?;
        if expects_response {
            let mut response = String::new();
            let read = sock_reader.read_line(&mut response)?;
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "mcp server closed connection",
                ));
            }
            writer.write_all(response.as_bytes())?;
            writer.flush()?;
        }
    }
    Ok(())
}

pub fn bridge_stdio<R: BufRead>(
    path: &Path,
    reader: &mut R,
    writer: &mut dyn Write,
) -> io::Result<()> {
    let stream = UnixStream::connect(path)?;
    pump(stream, reader, writer)
}

pub fn bridge_stream<R: BufRead>(
    stream: UnixStream,
    reader: &mut R,
    writer: &mut dyn Write,
) -> io::Result<()> {
    pump(stream, reader, writer)
}
