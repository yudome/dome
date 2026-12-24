use anyhow::{Context, Result, ensure};
use ring::{digest::{SHA256, digest}, rand::{SecureRandom, SystemRandom}};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{io::{ErrorKind, Write}, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_SECS: u64 = 300;
const TRIES: u32 = 5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device { pub id: String, pub name: String, hash: String, pub added: u64 }

#[derive(Serialize, Deserialize)]
struct Offer { hash: String, until: u64, left: u32 }

pub struct Keys(PathBuf);

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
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

fn write(p: &Path, v: &impl Serialize) -> Result<()> {
    std::fs::create_dir_all(p.parent().context("no folder")?)?;
    let new = p.with_extension(format!("{}.new", hex(&random::<4>()?)));
    let mut f = std::fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&new)?;
    f.write_all(&serde_json::to_vec(v)?)?;
    f.sync_all()?;
    Ok(std::fs::rename(new, p)?)
}

impl Keys {
    pub fn new(dir: PathBuf) -> Self { Keys(dir) }
    fn list(&self) -> PathBuf { self.0.join("devices.json") }
    fn offer(&self) -> PathBuf { self.0.join("pairing.json") }

    fn locked<T>(&self, act: impl FnOnce() -> Result<T>) -> Result<T> {
        std::fs::create_dir_all(&self.0)?;
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(self.0.join("lock"))?;
        f.lock()?;
        act()
    }

    pub fn devices(&self) -> Result<Vec<Device>> { Ok(read(&self.list())?.unwrap_or_default()) }

    pub fn code(&self) -> Result<String> { self.code_for(CODE_SECS) }

    pub fn code_for(&self, secs: u64) -> Result<String> {
        let c: String = random::<8>()?.iter().map(|b| LETTERS[(b & 31) as usize] as char).collect();
        self.locked(|| write(&self.offer(), &Offer { hash: hash(&c), until: now() + secs, left: TRIES }))?;
        Ok(format!("{}-{}", &c[..4], &c[4..]))
    }

    pub fn pair(&self, code: &str, name: &str) -> Result<(Device, String)> {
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
            let key = hex(&random::<32>()?);
            let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
            ensure!(!name.trim().is_empty(), "the computer needs a name");
            let d = Device { id: hex(&random::<4>()?), name: name.trim().into(), hash: hash(&key), added: now() };
            let mut all = self.devices()?;
            all.push(d.clone());
            write(&self.list(), &all)?;
            Ok((d, key))
        })
    }

    pub fn open(&self, key: &str) -> Result<Device> {
        let h = hash(key);
        self.devices()?.into_iter().find(|d| d.hash == h).context("this computer is not paired")
    }

    pub fn knows(&self, d: &Device) -> bool { self.devices().is_ok_and(|all| all.contains(d)) }

    pub fn forget(&self, id: &str) -> Result<Device> {
        self.locked(|| {
            let mut all = self.devices()?;
            let at = all.iter().position(|d| d.id == id).with_context(|| format!("no computer {id}"))?;
            let d = all.remove(at);
            write(&self.list(), &all)?;
            Ok(d)
        })
    }
}
