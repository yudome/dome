use crate::{net::{Inbox, put}, screen::LINE};
use anyhow::{Context, Result, ensure};
use iroh::endpoint::{Connection, RecvStream};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc::{UnboundedSender, unbounded_channel}, time::timeout};

pub const BIGGEST: usize = 5 << 20;
const SLOW: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Clip { pub image: bool, pub data: Vec<u8> }

impl Clip {
    pub fn head(&self) -> Value { json!({"kind": if self.image { "image" } else { "text" }, "len": self.data.len()}) }

    pub async fn read(head: &Value, from: &mut Inbox<impl tokio::io::AsyncRead + Unpin>) -> Result<Clip> {
        let len = head["len"].as_u64().context("no length")? as usize;
        ensure!(len <= BIGGEST, "the copy is too big");
        Ok(Clip { image: head["kind"] == "image", data: from.bytes(len).await? })
    }
}

pub async fn send(line: &Connection, clip: &Clip) -> Result<()> {
    ensure!(clip.data.len() <= BIGGEST, "the copy is too big");
    let mut w = line.open_uni().await?;
    put(&mut w, &json!({"clip": clip.head()})).await?;
    timeout(SLOW, w.write_all(&clip.data)).await.context("the other side does not read")??;
    w.finish()?;
    let _ = timeout(SLOW, w.stopped()).await;
    Ok(())
}

async fn take(r: RecvStream) -> Result<Clip> {
    let mut inbox = Inbox::new(r, LINE);
    let head = timeout(SLOW, inbox.next()).await??.context("nothing was said")?;
    timeout(SLOW, Clip::read(&head["clip"], &mut inbox)).await?
}

pub async fn share(line: Connection, program: PathBuf, say: UnboundedSender<Value>) {
    let why = both(&line, &program).await.err().map_or("the clipboard can't be shared".into(), |e| format!("{e:#}"));
    let _ = say.send(json!({"clip": {"trouble": why}}));
}

async fn both(line: &Connection, program: &Path) -> Result<()> {
    let mut child = Command::new(program).arg("clip").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().context("the clipboard can't be read here")?;
    let mut to = child.stdin.take().context("no stdin")?;
    let mut out = Inbox::new(child.stdout.take().context("no stdout")?, LINE);
    let (tell, mut copied) = unbounded_channel::<Clip>();
    let read = async move {
        while let Some(v) = out.next().await? { if tell.send(Clip::read(&v["clip"], &mut out).await?).is_err() { break } }
        anyhow::Ok(())
    };
    let give = async {
        while let Some(mut c) = copied.recv().await {
            while let Ok(newer) = copied.try_recv() { c = newer }
            let _ = send(line, &c).await;
        }
        std::future::pending::<Result<()>>().await
    };
    let get = async {
        loop {
            let Ok(c) = take(line.accept_uni().await?).await else { continue };
            put(&mut to, &c.head()).await?;
            to.write_all(&c.data).await?;
        }
    };
    tokio::select! { r = read => r, r = give => r, r = get => r }
}
