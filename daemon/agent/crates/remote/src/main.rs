use anyhow::{Context, Result, bail};
use dome_remote::{Gate, keys::{CODE_SECS, Keys}, net::{self, Reach}, rights::{Preset, Right, Rights}, serve};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use tokio::{io::{AsyncReadExt, stdin, stdout}, sync::watch};

fn say(v: Value) { println!("{v}") }

fn listed(keys: &Keys) -> Result<Value> {
    Ok(keys.devices()?.iter().map(|d| json!({"id": d.id, "name": d.name, "added": d.added, "seen": d.seen, "preset": d.rights.preset(), "may": d.rights})).collect())
}

fn wanted(now: Rights, words: &[&str]) -> Result<Rights> {
    words.iter().try_fold(now, |r, w| {
        if let Some(p) = Preset::named(w) { return Ok(p.rights()) }
        let (on, name) = match w.split_at_checked(1) { Some(("+", n)) => (true, n), Some(("-", n)) => (false, n), _ => bail!("{w} is not a preset (stats, view, terminal, full) or a right with + or - before it") };
        Ok(r.with(Right::named(name).with_context(|| format!("there is no right {name}"))?, on))
    })
}

fn gate(dir: &Path) -> Gate {
    let run = dome_core::runtime_dir();
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string();
    Gate { keys: Keys::new(dir.into()), agent: run.join("agent.sock"), daemon: yudae_client::Client::new(run.with_file_name("yudaemond.sock")), name, screen: dome_remote::screen::program(), sessions: watch::Sender::default(), shells: Default::default() }
}

async fn run(dir: &Path, relay: &str) -> Result<()> {
    let end = net::bind(net::identity(dir)?, &Reach::read(relay)?).await?;
    let gate = Arc::new(gate(dir));
    let mut sessions = gate.sessions.subscribe();
    tokio::spawn(serve(gate.clone(), end.clone()));
    let tell = async {
        let (mut devices, mut online) = (Value::Null, false);
        let mut look = tokio::time::interval(std::time::Duration::from_secs(1));
        say(json!({"online": false, "sessions": []}));
        loop {
            tokio::select! {
                _ = sessions.changed() => say(json!({"sessions": *sessions.borrow_and_update()})),
                _ = end.online(), if !online => { online = true; say(json!({"online": true})) }
                _ = look.tick() => {}
            }
            let all = gate.keys.devices()?;
            gate.shells.keep(|id| all.iter().any(|d| d.id == id && gate.keys.now(d).is_ok_and(|r| r.has(Right::Terminal))));
            let now = listed(&gate.keys)?;
            if now != devices { say(json!({"devices": now})); devices = now }
        }
    };
    let mut gone = [0; 64];
    let left = async { while stdin().read(&mut gone).await.is_ok_and(|n| n > 0) {} };
    let done = tokio::select! { r = tell => r, _ = left => Ok(()) };
    end.close().await;
    done
}

#[tokio::main]
async fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = dome_core::state_dir().join("server");
    let keys = Keys::new(dir.clone());
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["run"] => run(&dir, "").await?,
        ["run", relay] => run(&dir, relay).await?,
        ["here"] => gate(&dir).here(stdin(), stdout()).await?,
        ["link"] => {
            let link = net::link(&dir)?;
            say(json!({"link": link, "seconds": CODE_SECS}))
        }
        ["devices"] => say(listed(&keys)?),
        ["log"] => say(json!(keys.log()?)),
        ["stop"] => { keys.stop()?; say(json!({})) }
        ["let-in"] => { keys.let_in()?; say(json!({})) }
        ["remove", id] => say(json!({"name": keys.forget(id)?.name})),
        ["rights", id, ref words @ ..] if !words.is_empty() => {
            let now = keys.devices()?.into_iter().find(|d| d.id == id).with_context(|| format!("no computer {id}"))?.rights;
            let d = keys.allow(id, wanted(now, words)?)?;
            say(json!({"name": d.name, "preset": d.rights.preset(), "may": d.rights}))
        }
        _ => bail!("usage: dome-remote run [relay] | here | link | devices | log | rights <id> <preset | +right | -right>... | remove <id> | stop | let-in"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rights_are_named_by_preset_or_one_by_one() {
        let view = Preset::View.rights();
        assert_eq!(wanted(view, &["full"]).unwrap(), Rights::all());
        assert_eq!(wanted(view, &["+input", "-sound"]).unwrap(), view.with(Right::Input, true).with(Right::Sound, false));
        for bad in ["root", "+root", "", "é"] { assert!(wanted(view, &[bad]).is_err(), "{bad}") }
    }
}
