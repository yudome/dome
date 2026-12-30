use crate::{net::Inbox, screen::LINE};
use anyhow::{Context, Result};
use iroh::endpoint::Connection;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, process::Stdio};
use tokio::{process::Command, sync::mpsc::UnboundedSender};

const HEAD: usize = 16;
const BIGGEST: usize = 4 << 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head { pub run: u32, pub n: u32, pub at: i64 }

pub fn pack(h: Head, body: &[u8]) -> Vec<u8> { [&h.run.to_be_bytes()[..], &h.n.to_be_bytes(), &h.at.to_be_bytes(), body].concat() }

pub fn unpack(all: &[u8]) -> Option<(Head, &[u8])> {
    let (head, body) = all.split_at_checked(HEAD)?;
    Some((Head { run: u32::from_be_bytes(head[..4].try_into().ok()?), n: u32::from_be_bytes(head[4..8].try_into().ok()?), at: i64::from_be_bytes(head[8..].try_into().ok()?) }, body))
}

pub async fn play(line: Connection, program: PathBuf, run: u32, say: UnboundedSender<Value>) {
    let why = stream(&line, &program, run).await.err().map_or("the sound stopped".into(), |e| format!("{e:#}"));
    let _ = say.send(json!({"sound": {"trouble": why}}));
}

async fn stream(line: &Connection, program: &Path, run: u32) -> Result<()> {
    let mut child = Command::new(program).arg("sound").stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().context("the sound can't be read here")?;
    let _open = child.stdin.take();
    let mut out = Inbox::new(child.stdout.take().context("no stdout")?, LINE);
    while let Some(v) = out.next().await? {
        anyhow::ensure!(v.get("trouble").is_none(), "there is no sound on that computer");
        let s = &v["sound"];
        let len = s["len"].as_u64().unwrap_or(0) as usize;
        anyhow::ensure!(len <= BIGGEST, "the sound is too big");
        let body = out.bytes(len).await?;
        let head = Head { run, n: s["n"].as_u64().unwrap_or(0) as u32, at: s["at"].as_i64().unwrap_or(0) };
        let _ = line.send_datagram(pack(head, &body).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_comes_back_as_it_was_and_a_short_one_is_refused() {
        let h = Head { run: 7, n: 9, at: -5 };
        assert_eq!(unpack(&pack(h, b"abc")), Some((h, &b"abc"[..])));
        assert_eq!(unpack(&[0; 15]), None);
    }
}
