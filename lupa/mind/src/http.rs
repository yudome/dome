use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::{CancelToken, Error};

const POLL: Duration = Duration::from_millis(100);

pub(crate) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

pub(crate) fn parse_base_url(url: &str) -> Result<(String, String, u16, String), Error> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| Error::Http(format!("unsupported base url: {url}")))?;
    let (host_port, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if host_port.is_empty() {
        return Err(Error::Http("missing host".to_owned()));
    }
    let path = path.trim_end_matches('/').to_owned();
    let (host, port) = if let Some(stripped) = host_port.strip_prefix('[') {
        let end = stripped
            .find(']')
            .ok_or_else(|| Error::Http("invalid ipv6 host".to_owned()))?;
        let host = stripped[..end].to_owned();
        let remainder = &stripped[end + 1..];
        let port = if remainder.is_empty() {
            80
        } else if let Some(port) = remainder.strip_prefix(':') {
            port.parse::<u16>().map_err(|_| Error::Http("invalid port".to_owned()))?
        } else {
            return Err(Error::Http("invalid host".to_owned()));
        };
        (host, port)
    } else if let Some((host, port)) = host_port.rsplit_once(':') {
        let port = port.parse::<u16>().map_err(|_| Error::Http("invalid port".to_owned()))?;
        (host.to_owned(), port)
    } else {
        (host_port.to_owned(), 80)
    };
    if host.is_empty() {
        return Err(Error::Http("missing host".to_owned()));
    }
    Ok((host_port.to_owned(), host, port, path))
}

pub(crate) fn write_all<W: Write>(writer: &mut W, bytes: &[u8]) -> Result<(), Error> {
    writer.write_all(bytes).map_err(|error| Error::Http(error.to_string()))?;
    writer.flush().map_err(|error| Error::Http(error.to_string()))
}

pub(crate) fn truncate_body(body: &[u8]) -> String {
    String::from_utf8_lossy(body).chars().take(300).collect()
}

pub(crate) struct Endpoint {
    host_header: String,
    host: String,
    port: u16,
    base_path: String,
    timeout: Duration,
}

impl Endpoint {
    pub(crate) fn new(base_url: &str, timeout: Duration) -> Result<Self, Error> {
        let (host_header, host, port, base_path) = parse_base_url(base_url)?;
        Ok(Self { host_header, host, port, base_path, timeout })
    }

    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub(crate) fn open(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        deadline: Instant,
        headers: &[(&str, &str)],
    ) -> Result<Conn, Error> {
        let full_path = format!("{}{}", self.base_path, path);
        let addrs: Vec<_> = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|error| Error::Http(error.to_string()))?
            .collect();
        if addrs.is_empty() {
            return Err(Error::Http("no address for host".to_owned()));
        }
        let mut last_error = None;
        let mut stream = None;
        for addr in addrs {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Timeout);
            }
            match TcpStream::connect_timeout(&addr, remaining) {
                Ok(connected) => {
                    stream = Some(connected);
                    break;
                }
                Err(error) => last_error = Some(error.to_string()),
            }
        }
        let Some(stream) = stream else {
            return Err(Error::Http(last_error.unwrap_or_else(|| "connect failed".to_owned())));
        };
        stream.set_read_timeout(Some(POLL)).map_err(|error| Error::Http(error.to_string()))?;
        stream.set_write_timeout(Some(self.timeout)).map_err(|error| Error::Http(error.to_string()))?;
        let _ = stream.set_nodelay(true);

        let mut request = format!(
            "{method} {full_path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
            self.host_header
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = body {
            request.push_str("Content-Type: application/json\r\n");
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        write_all(&mut &stream, request.as_bytes())?;
        if let Some(body) = body {
            write_all(&mut &stream, body.as_bytes())?;
        }
        write_all(&mut &stream, b"")?;

        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(index) = find_subslice(&buf, b"\r\n\r\n") {
                break index;
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            match (&stream).read(&mut tmp) {
                Ok(0) => return Err(Error::Http("connection closed before headers".to_owned())),
                Ok(count) => buf.extend_from_slice(&tmp[..count]),
                Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {}
                Err(error) => return Err(Error::Http(error.to_string())),
            }
        };

        let header_text = String::from_utf8_lossy(&buf[..header_end]);
        let mut lines = header_text.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| Error::Protocol(format!("bad status line: {status_line:?}")))?;
        let mut content_length = None;
        let mut chunked = false;
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "content-length" {
                content_length = value.parse::<u64>().ok();
            } else if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
        }
        let framing = if status == 204 || status == 304 || (100..200).contains(&status) {
            Framing::Length(0)
        } else if chunked {
            Framing::Chunked { remaining: 0, need_size: true, need_crlf: false }
        } else if let Some(length) = content_length {
            Framing::Length(length)
        } else {
            Framing::Close
        };
        let leftover = buf[header_end + 4..].to_vec();
        let done = matches!(framing, Framing::Length(0));
        Ok(Conn::from_stream(stream, leftover, status, framing, done))
    }

    pub(crate) fn request_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), Error> {
        let deadline = Instant::now() + self.timeout;
        let mut conn = self.open(method, path, body, deadline, headers)?;
        let body = conn.read_body(deadline, None)?;
        Ok((conn.status(), body))
    }
}

#[derive(Clone, Copy)]
enum Framing {
    Length(u64),
    Chunked { remaining: u64, need_size: bool, need_crlf: bool },
    Close,
}

pub(crate) struct Conn {
    stream: TcpStream,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    done: bool,
    framing: Framing,
    status: u16,
}

impl Conn {
    fn from_stream(stream: TcpStream, buf: Vec<u8>, status: u16, framing: Framing, done: bool) -> Self {
        Self { stream, buf, pos: 0, eof: false, done, framing, status }
    }

    pub(crate) fn status(&self) -> u16 {
        self.status
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    fn fill(&mut self) -> Result<(), Error> {
        let mut tmp = [0u8; 4096];
        match self.stream.read(&mut tmp) {
            Ok(0) => self.eof = true,
            Ok(count) => self.buf.extend_from_slice(&tmp[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(error) => return Err(Error::Http(error.to_string())),
        }
        Ok(())
    }

    fn decode(&mut self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let mut framing = self.framing;
        match framing {
            Framing::Length(ref mut left) => {
                let available = self.buf.len() - self.pos;
                let take = std::cmp::min(*left as usize, available);
                if take > 0 {
                    out.extend_from_slice(&self.buf[self.pos..self.pos + take]);
                    self.pos += take;
                    *left -= take as u64;
                }
                if *left == 0 {
                    self.done = true;
                }
            }
            Framing::Chunked { ref mut remaining, ref mut need_size, ref mut need_crlf } => loop {
                if *need_crlf {
                    if self.buf.len() - self.pos < 2 {
                        break;
                    }
                    if &self.buf[self.pos..self.pos + 2] != b"\r\n" {
                        return Err(Error::Protocol("missing chunk terminator".to_owned()));
                    }
                    self.pos += 2;
                    *need_crlf = false;
                }
                if *need_size {
                    let available = &self.buf[self.pos..];
                    let Some(index) = find_subslice(available, b"\r\n") else {
                        break;
                    };
                    let line = std::str::from_utf8(&available[..index])
                        .map_err(|_| Error::Protocol("invalid chunk size".to_owned()))?;
                    let hex = line.split(';').next().unwrap_or("").trim();
                    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(Error::Protocol(format!("invalid chunk size: {hex:?}")));
                    }
                    let size = u64::from_str_radix(hex, 16)
                        .map_err(|_| Error::Protocol("chunk size out of range".to_owned()))?;
                    self.pos += index + 2;
                    if size == 0 {
                        self.done = true;
                        break;
                    }
                    *remaining = size;
                    *need_size = false;
                }
                let available = self.buf.len() - self.pos;
                if available == 0 {
                    break;
                }
                let take = usize::try_from(*remaining).unwrap_or(usize::MAX).min(available);
                out.extend_from_slice(&self.buf[self.pos..self.pos + take]);
                self.pos += take;
                *remaining -= take as u64;
                if *remaining == 0 {
                    *need_size = true;
                    *need_crlf = true;
                }
            },
            Framing::Close => {
                let available = self.buf.len() - self.pos;
                if available > 0 {
                    out.extend_from_slice(&self.buf[self.pos..]);
                    self.pos = self.buf.len();
                }
                if self.eof {
                    self.done = true;
                }
            }
        }
        self.framing = framing;
        if self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        } else if self.pos > 8192 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        Ok(out)
    }

    pub(crate) fn pump(&mut self, deadline: Instant, cancel: Option<&CancelToken>) -> Result<Vec<u8>, Error> {
        loop {
            let out = self.decode()?;
            if !out.is_empty() || self.done {
                return Ok(out);
            }
            if let Some(cancel) = cancel
                && cancel.is_cancelled()
            {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            if self.eof {
                if matches!(self.framing, Framing::Close) {
                    self.done = true;
                    return Ok(Vec::new());
                }
                return Err(Error::Protocol("unexpected end of response body".to_owned()));
            }
            self.fill()?;
        }
    }

    pub(crate) fn read_body(&mut self, deadline: Instant, cancel: Option<&CancelToken>) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        loop {
            let chunk = self.pump(deadline, cancel)?;
            if !chunk.is_empty() {
                out.extend_from_slice(&chunk);
            }
            if self.done {
                return Ok(out);
            }
        }
    }
}
