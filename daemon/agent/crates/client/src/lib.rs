mod catalog;
mod watch;

pub use catalog::{Arg, Catalog, Command, Kind};
pub use watch::Watch;

use serde_json::{Value, json};
use std::{fmt, path::PathBuf, time::{Duration, Instant}};
use tokio::{io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader}, net::{UnixStream, unix::{OwnedReadHalf, OwnedWriteHalf}}, time::timeout};

const TRIES: usize = 3;

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Prepared { pub target: String, pub generation: u64, pub confirm: bool, pub reads: bool, #[serde(default)] pub blocked: String }

#[derive(Clone, Debug, PartialEq)]
pub struct Op { pub id: String, pub task: String, pub at: Prepared, pub confirmed_ms: u64 }

const MAX_LINE: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Error { Unavailable(String), Invalid(String), Refused(String), Protocol(String), Unknown(String) }

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Unavailable(e) => write!(f, "yudaemond is not reachable, nothing was sent: {e}"),
            Error::Invalid(e) => write!(f, "not sent: {e}"),
            Error::Refused(e) => write!(f, "yudaemond refused: {e}"),
            Error::Protocol(e) => write!(f, "yudaemond sent an unreadable answer: {e}"),
            Error::Unknown(e) => write!(f, "the outcome is unknown ({e}); check the result before trying again"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq)]
pub enum Reply { Value(Value), Acknowledged }

#[derive(Clone, Debug)]
pub struct Client { pub sock: PathBuf, pub connect: Duration, pub answer: Duration, pub longest: Duration }

pub(crate) struct Lines { r: BufReader<OwnedReadHalf>, buf: Vec<u8> }

impl Lines {
    pub(crate) async fn next(&mut self) -> std::result::Result<Value, String> {
        self.buf.clear();
        let n = (&mut self.r).take(MAX_LINE).read_until(b'\n', &mut self.buf).await.map_err(|e| e.to_string())?;
        if n == 0 { return Err("connection closed".into()) }
        if self.buf.last() != Some(&b'\n') { return Err(if n as u64 == MAX_LINE { "answer too large" } else { "connection closed mid-line" }.into()) }
        serde_json::from_slice(&self.buf).map_err(|e| format!("bad JSON: {e}"))
    }
}

pub(crate) async fn send(w: &mut OwnedWriteHalf, v: &Value) -> std::io::Result<()> { w.write_all(format!("{v}\n").as_bytes()).await }

impl Client {
    pub fn new(sock: PathBuf) -> Self { Client { sock, connect: Duration::from_secs(2), answer: Duration::from_secs(10), longest: Duration::from_secs(30 * 60) } }

    pub(crate) async fn dial(&self) -> Result<(Lines, OwnedWriteHalf)> {
        let s = timeout(self.connect, UnixStream::connect(&self.sock)).await
            .map_err(|_| Error::Unavailable("connect timed out".into()))?.map_err(|e| Error::Unavailable(e.to_string()))?;
        let (r, w) = s.into_split();
        Ok((Lines { r: BufReader::new(r), buf: vec![] }, w))
    }

    async fn request(&self, target: &str, method: &str, args: &Value, op: Option<&Value>) -> Result<Reply> {
        let (mut lines, mut w) = self.dial().await?;
        let mut msg = json!({"call": {"target": target, "method": method, "args": args}});
        if let Some(op) = op { msg["call"]["op"] = op.clone(); }
        let exchange = async {
            send(&mut w, &msg).await.map_err(|e| Error::Unknown(e.to_string()))?;
            loop {
                let v = lines.next().await.map_err(Error::Unknown)?;
                match v.get("ok") {
                    None => continue,
                    Some(Value::Bool(true)) => return match v.get("result") {
                        None | Some(Value::Null) => Ok(Reply::Acknowledged),
                        Some(Value::Object(m)) if m.is_empty() => Ok(Reply::Acknowledged),
                        Some(r) => Ok(Reply::Value(r.clone())),
                    },
                    Some(Value::Bool(false)) => return Err(Error::Refused(v["error"].as_str().unwrap_or("no reason given").into())),
                    Some(_) => return Err(Error::Unknown("bad reply envelope".into())),
                }
            }
        };
        let limit = self.answer + Duration::from_secs(args["seconds"].as_u64().unwrap_or(0).min(60));
        timeout(limit, exchange).await.map_err(|_| Error::Unknown(format!("no answer in {limit:?}")))?
    }

    pub async fn internal(&self, target: &str, method: &str, args: &Value) -> Result<Value> {
        Ok(match self.request(target, method, args, None).await? { Reply::Value(v) => v, Reply::Acknowledged => Value::Null })
    }

    pub async fn commands(&self) -> Result<Catalog> {
        match self.request("daemon", "commands", &json!({}), None).await {
            Ok(Reply::Value(v)) => Catalog::parse(&v),
            Ok(Reply::Acknowledged) => Err(Error::Protocol("empty catalogue".into())),
            Err(Error::Unknown(e)) => Err(Error::Protocol(e)),
            Err(e) => Err(e),
        }
    }

    pub async fn call(&self, cmd: &Command, args: &Value) -> Result<Reply> {
        cmd.check(args)?;
        self.request(&cmd.target, &cmd.method, args, None).await
    }

    pub async fn back(&self, task: &str) -> Result<()> {
        self.request("actions", "allow", &json!({"task": task}), None).await?;
        self.request("lupa", "open", &json!({}), None).await.map(|_| ())
    }

    pub async fn prepare(&self, cmd: &Command, args: &Value) -> Result<Prepared> {
        cmd.check(args)?;
        match self.request("actions", "prepare", &json!({"target": cmd.target, "method": cmd.method, "args": args}), None).await {
            Ok(Reply::Value(v)) => serde_json::from_value(v).map_err(|e| Error::Protocol(e.to_string())),
            Ok(Reply::Acknowledged) => Err(Error::Protocol("no target".into())),
            Err(Error::Unknown(e)) => Err(Error::Protocol(e)),
            Err(e) => Err(e),
        }
    }

    pub async fn act(&self, cmd: &Command, args: &Value, op: &Op) -> Result<Reply> {
        cmd.check(args)?;
        let wait = (self.answer.as_millis() as u64).saturating_sub(500).max(100);
        let v = json!({"id": op.id, "task": op.task, "target": op.at.target, "generation": op.at.generation, "confirmedMs": op.confirmed_ms, "waitMs": wait});
        let (mut last, mut turn, start) = (Error::Unknown("no answer".into()), 0, Instant::now());
        while turn < TRIES {
            if turn > 0 { tokio::time::sleep(Duration::from_millis(200)).await }
            match self.request(&cmd.target, &cmd.method, args, Some(&v)).await {
                Err(Error::Unknown(e)) => last = Error::Unknown(e),
                Err(Error::Unavailable(_)) if turn > 0 => {}
                Err(Error::Refused(e)) if e == "StillRunning" && start.elapsed() < self.longest => { last = Error::Unknown(e); turn = 0 }
                Err(Error::Refused(e)) if e == "StillRunning" || e == "ReplyNotKept" || (turn > 0 && e == "TargetChanged") => last = Error::Unknown(e),
                r => return r,
            }
            turn += 1;
        }
        Err(last)
    }
}
