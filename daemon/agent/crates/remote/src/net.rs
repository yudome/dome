use anyhow::{Context, Result, ensure};
use iroh::{Endpoint, PublicKey, RelayMode, RelayUrl, SecretKey, endpoint::{Connection, presets}};
use serde_json::Value;
use std::{path::Path, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

pub const ALPN: &[u8] = b"dome";
pub const VERSION: u64 = 1;
const WAIT: Duration = Duration::from_secs(10);

pub enum Reach { Near, Free, Own(RelayUrl) }

impl Reach {
    pub fn read(relay: &str) -> Result<Self> { Ok(if relay.trim().is_empty() { Reach::Free } else { Reach::Own(relay.trim().parse().context("the relay address does not look right")?) }) }
}

pub fn identity(dir: &Path) -> Result<SecretKey> {
    let p = dir.join("identity");
    crate::keys::locked(dir, || match std::fs::read_to_string(&p) {
        Ok(s) => s.trim().parse().ok().with_context(|| format!("{} is damaged", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let k = SecretKey::generate();
            crate::keys::keep(&p, crate::keys::hex(&k.to_bytes()).as_bytes())?;
            Ok(k)
        }
        Err(e) => Err(e.into()),
    })
}

pub async fn bind(me: SecretKey, reach: &Reach) -> Result<Endpoint> {
    let b = match reach {
        Reach::Near => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
        Reach::Free => Endpoint::builder(presets::N0),
        Reach::Own(url) => Endpoint::builder(presets::N0).relay_mode(RelayMode::custom([url.clone()])),
    };
    Ok(b.secret_key(me).alpns(vec![ALPN.to_vec()]).bind().await?)
}

pub fn direct(line: &Connection) -> bool { line.paths().iter().any(|p| p.is_selected() && p.is_ip()) }

pub fn link(dir: &Path) -> Result<String> {
    let pc = identity(dir)?.public();
    Ok(format!("dome://{pc}/{}", crate::keys::Keys::new(dir.into()).code()?))
}

pub fn read_link(text: &str) -> Option<(PublicKey, String)> {
    let (pc, code) = text.trim().strip_prefix("dome://")?.trim_end_matches('/').split_once('/')?;
    (!code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then(|| Some((pc.parse().ok()?, code.into())))?
}

pub struct Inbox<R> { r: BufReader<R>, buf: Vec<u8>, pub max: usize }

impl<R: AsyncRead + Unpin> Inbox<R> {
    pub fn new(r: R, max: usize) -> Self { Inbox { r: BufReader::new(r), buf: vec![], max } }
    pub fn rest(&mut self) -> &mut BufReader<R> { &mut self.r }
    pub async fn bytes(&mut self, len: usize) -> Result<Vec<u8>> {
        let mut all = vec![0; len];
        self.r.read_exact(&mut all).await?;
        Ok(all)
    }
    pub async fn next(&mut self) -> Result<Option<Value>> {
        let room = self.max.saturating_sub(self.buf.len()) as u64;
        (&mut self.r).take(room).read_until(b'\n', &mut self.buf).await?;
        if self.buf.last() != Some(&b'\n') {
            ensure!(self.buf.len() < self.max, "the message is too long");
            return Ok(None);
        }
        let v = serde_json::from_slice(&self.buf);
        self.buf.clear();
        Ok(Some(v.context("the message is not JSON")?))
    }
}

pub async fn put(w: &mut (impl AsyncWrite + Unpin), v: &Value) -> Result<()> {
    Ok(tokio::time::timeout(WAIT, w.write_all(format!("{v}\n").as_bytes())).await.context("the other side does not read")??)
}
