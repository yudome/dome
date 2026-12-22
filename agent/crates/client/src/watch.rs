use crate::{Client, Error, Lines, Result, send};
use serde_json::{Map, Value, json};
use tokio::{net::unix::OwnedWriteHalf, time::timeout};

pub struct Watch { lines: Lines, w: OwnedWriteHalf, rev: Option<u64>, pub state: Map<String, Value> }

impl Client {
    pub async fn watch(&self) -> Result<Watch> {
        let (lines, w) = self.dial().await?;
        let mut watch = Watch { lines, w, rev: None, state: Map::new() };
        watch.resync().await?;
        timeout(self.answer, watch.next()).await.map_err(|_| Error::Unavailable("no snapshot".into()))??;
        Ok(watch)
    }
}

impl Watch {
    async fn resync(&mut self) -> Result<()> {
        self.rev = None;
        send(&mut self.w, &json!({"sync": true, "delta": true})).await.map_err(|e| Error::Unavailable(e.to_string()))
    }

    pub async fn next(&mut self) -> Result<Vec<String>> {
        loop {
            let v = self.lines.next().await.map_err(Error::Unavailable)?;
            let Value::Object(mut m) = v else { continue };
            let Some(rev) = m.remove("rev").and_then(|r| r.as_u64()) else { continue };
            let (kind, base) = (m.remove("t"), m.remove("base").and_then(|b| b.as_u64()));
            m.remove("ts");
            let keys = m.keys().cloned().collect();
            if kind.is_none() {
                if self.rev.is_some_and(|r| rev < r) { continue }
                self.state = m;
            } else {
                let Some(have) = self.rev else { continue };
                if rev <= have { continue }
                if base != Some(have) { self.resync().await?; continue }
                self.state.extend(m);
            }
            self.rev = Some(rev);
            return Ok(keys);
        }
    }
}
