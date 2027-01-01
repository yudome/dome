use crate::rights::Rights;
use anyhow::{Context, Result, ensure};
use ring::{digest::{SHA256, digest}, rand::{SecureRandom, SystemRandom}};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{io::{ErrorKind, Write}, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_SECS: u64 = 300;
const TRIES: u32 = 5;
const NOTES: usize = 500;
const AGAIN: u64 = 600;
const OUT: &str = "Someone at this computer disconnected you. You can come back after they unlock it there.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(default)] pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] hash: String,
    pub added: u64,
    #[serde(default)] pub seen: u64,
    #[serde(default)] pub rights: Rights,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] out: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note { pub at: u64, pub who: String, pub what: String }

#[derive(Serialize, Deserialize)]
struct Offer { hash: String, until: u64, left: u32 }

#[derive(Clone)]
pub struct Keys(PathBuf);

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
pub fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
fn hash(s: &str) -> String { hex(digest(&SHA256, s.as_bytes()).as_ref()) }
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).map_err(|_| anyhow::anyhow!("no random numbers"))?;
    Ok(b)
}
pub fn word() -> Result<String> { Ok(hex(&random::<8>()?)) }
fn plain(code: &str) -> String { code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect() }

fn read<T: DeserializeOwned>(p: &Path) -> Result<Option<T>> {
    match std::fs::read(p) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b).with_context(|| format!("{} is damaged", p.display()))?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn keep(p: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(p.parent().context("no folder")?)?;
    let new = p.with_extension(format!("{}.new", hex(&random::<4>()?)));
    let mut f = std::fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&new)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(std::fs::rename(new, p)?)
}

fn write(p: &Path, v: &(impl Serialize + ?Sized)) -> Result<()> { keep(p, &serde_json::to_vec(v)?) }

pub fn locked<T>(dir: &Path, act: impl FnOnce() -> Result<T>) -> Result<T> {
    std::fs::create_dir_all(dir)?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(dir.join("lock"))?;
    f.lock()?;
    act()
}

fn known(c: char) -> bool { c.is_ascii_alphanumeric() || " -_.'’".contains(c) || c.is_alphanumeric() && !"\u{115f}\u{1160}\u{3164}\u{ffa0}".contains(c) }

impl Keys {
    pub fn new(dir: PathBuf) -> Self { Keys(dir) }
    fn list(&self) -> PathBuf { self.0.join("devices.json") }
    fn notes(&self) -> PathBuf { self.0.join("log.json") }
    fn offer(&self) -> PathBuf { self.0.join("pairing.json") }

    fn locked<T>(&self, act: impl FnOnce() -> Result<T>) -> Result<T> { locked(&self.0, act) }

    pub fn devices(&self) -> Result<Vec<Device>> { Ok(read(&self.list())?.unwrap_or_default()) }

    pub fn code(&self) -> Result<String> { self.code_for(CODE_SECS) }

    pub fn code_for(&self, secs: u64) -> Result<String> {
        let c: String = random::<8>()?.iter().map(|b| LETTERS[(b & 31) as usize] as char).collect();
        self.locked(|| write(&self.offer(), &Offer { hash: hash(&c), until: now() + secs, left: TRIES }))?;
        Ok(format!("{}-{}", &c[..4], &c[4..]))
    }

    pub fn pair(&self, code: &str, name: &str, key: &str, was: Option<&str>) -> Result<Device> {
        self.locked(|| {
            let mut o: Offer = read(&self.offer())?.context("no code is open")?;
            if now() >= o.until || o.left == 0 {
                std::fs::remove_file(self.offer())?;
                anyhow::bail!("no code is open");
            }
            if hash(&plain(code)) != o.hash {
                o.left -= 1;
                write(&self.offer(), &o)?;
                anyhow::bail!("wrong code");
            }
            std::fs::remove_file(self.offer())?;
            let name: String = name.chars().filter(|c| known(*c)).take(40).collect();
            ensure!(!name.trim().is_empty(), "the computer needs a name");
            let mut all = self.devices()?;
            let old = was.map(hash);
            let at = all.iter().position(|d| d.key == key || old.as_ref().is_some_and(|h| *h == d.hash));
            let id = match at { Some(i) => all.remove(i).id, None => hex(&random::<4>()?) };
            let d = Device { id, name: name.trim().into(), key: key.into(), hash: String::new(), added: now(), seen: now(), rights: Rights::default(), out: false };
            all.push(d.clone());
            write(&self.list(), &all)?;
            self.jot(&d.name, "paired")?;
            Ok(d)
        })
    }

    fn jot(&self, who: &str, what: &str) -> Result<()> {
        let mut all = self.log()?;
        let last = |n: usize, what: &str| all.len().checked_sub(n).is_some_and(|i| all[i].who == who && all[i].what == what && now() < all[i].at + AGAIN);
        if what == "connected" && last(1, "left") && last(2, "connected") { all.truncate(all.len() - 2) }
        all.push(Note { at: now(), who: who.into(), what: what.into() });
        write(&self.notes(), &all[all.len().saturating_sub(NOTES)..])
    }

    pub fn note(&self, who: &str, what: &str) -> Result<()> { self.locked(|| self.jot(who, what)) }

    pub fn log(&self) -> Result<Vec<Note>> { Ok(read(&self.notes())?.unwrap_or_default()) }

    pub fn seen(&self, d: &Device, what: &str) -> Result<()> {
        self.locked(|| {
            let mut all = self.devices()?;
            if let Some(d) = all.iter_mut().find(|k| k.id == d.id && k.key == d.key) { d.seen = now(); write(&self.list(), &all)? }
            self.jot(&d.name, what)
        })
    }

    pub fn open(&self, key: &str) -> Result<Device> {
        let d = self.devices()?.into_iter().find(|d| !key.is_empty() && d.key == key).context("this computer is not paired")?;
        ensure!(!d.out, OUT);
        Ok(d)
    }

    pub fn now(&self, d: &Device) -> Result<Rights> {
        let d = self.devices()?.into_iter().find(|k| k.id == d.id && k.key == d.key).context("this computer is not paired")?;
        ensure!(!d.out, OUT);
        Ok(d.rights)
    }

    pub fn allow(&self, id: &str, rights: Rights) -> Result<Device> {
        self.locked(|| {
            let mut all = self.devices()?;
            let d = all.iter_mut().find(|d| d.id == id).with_context(|| format!("no computer {id}"))?;
            d.rights = rights;
            let d = d.clone();
            write(&self.list(), &all)?;
            self.jot(&d.name, &format!("got the rights {}", rights.preset()))?;
            Ok(d)
        })
    }

    pub fn stop(&self) -> Result<()> { self.shut(true) }

    pub fn let_in(&self) -> Result<()> { self.shut(false) }

    fn shut(&self, out: bool) -> Result<()> {
        self.locked(|| {
            let mut all = self.devices()?;
            if all.iter().all(|d| d.out == out) { return Ok(()) }
            for d in &mut all { d.out = out }
            write(&self.list(), &all)?;
            self.jot("This computer", if out { "disconnected everyone" } else { "was unlocked, others may connect again" })
        })
    }

    pub fn forget(&self, id: &str) -> Result<Device> {
        self.locked(|| {
            let mut all = self.devices()?;
            let at = all.iter().position(|d| d.id == id).with_context(|| format!("no computer {id}"))?;
            let d = all.remove(at);
            write(&self.list(), &all)?;
            self.jot(&d.name, "was removed")?;
            Ok(d)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_plain_and_the_log_keeps_what_matters() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::new(dir.path().into());
        let pair = |name: &str| keys.pair(&keys.code().unwrap(), name, name, None);
        assert_eq!(pair("Ann’s \"Mac\"\u{202e}, (2)\n").unwrap().name, "Ann’s Mac 2");
        assert!(pair("\u{3164}\u{200b}").is_err());
        let d = pair("desk").unwrap();
        for _ in 0..300 { for what in ["connected", "left"] { keys.seen(&d, what).unwrap() } }
        assert_eq!(keys.log().unwrap().iter().map(|n| n.what.as_str()).collect::<Vec<_>>(), ["paired", "paired", "connected", "left"]);
    }
}
