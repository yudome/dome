use anyhow::{Result, bail};
use opentunnel::{Client, ClientOptions, Storage, Tunnel};
use std::{path::PathBuf, time::Duration};
use tokio::time::sleep;

const NAME: &str = "lupa";
const LOOK: Duration = Duration::from_millis(200);
const AGAIN: Duration = Duration::from_secs(15);
const LONGEST: u32 = 300;

#[derive(Clone)]
pub struct Away(PathBuf);

impl Away {
    pub fn new(dir: PathBuf) -> Self { Away(dir) }
    fn wish(&self) -> PathBuf { self.0.join("away") }
    fn place(&self) -> PathBuf { self.0.join("address") }
    fn trouble(&self) -> PathBuf { self.0.join("trouble") }

    pub fn wanted(&self) -> bool { self.wish().exists() }
    pub fn address(&self) -> Option<String> { std::fs::read_to_string(self.place()).ok() }

    pub fn open(&self) -> Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let _ = std::fs::remove_file(self.trouble());
        Ok(std::fs::write(self.wish(), "")?)
    }

    pub fn close(&self) -> Result<()> {
        match std::fs::remove_file(self.wish()) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()), _ => Ok(()) }
    }

    pub async fn ready(&self) -> Result<String> {
        for _ in 0..LONGEST {
            if let Some(a) = self.address() { return Ok(a) }
            if let Ok(why) = std::fs::read_to_string(self.trouble()) { bail!("could not open an address for this PC: {why}") }
            sleep(LOOK).await;
        }
        bail!("the address for this PC is not ready yet, try again in a minute")
    }

    async fn dig(&self, client: &Client, port: u16) -> Result<Tunnel> {
        let host = client.ensure(NAME).await?.hostname;
        std::fs::write(self.place(), &host)?;
        let t = client.connect(NAME, [("@".to_string(), format!("127.0.0.1:{port}").as_str().into())].into())?;
        tokio::time::timeout(Duration::from_secs(60), t.ready()).await??;
        Ok(t)
    }

    pub async fn keep(self, port: u16) {
        let client = Client::new(ClientOptions { storage: Some(Storage::at(self.0.join("tunnel"))), ..Default::default() });
        let _ = std::fs::remove_file(self.place());
        let mut open: Option<Tunnel> = None;
        loop {
            match (self.wanted(), &open) {
                (true, None) => match self.dig(&client, port).await {
                    Ok(t) => { let _ = std::fs::remove_file(self.trouble()); open = Some(t) }
                    Err(e) => { eprintln!("lupa-server: {e:#}"); let _ = std::fs::remove_file(self.place()); let _ = std::fs::write(self.trouble(), e.to_string()); sleep(AGAIN).await }
                },
                (true, Some(t)) if matches!(t.status().state, opentunnel::State::Stopped) => { let _ = std::fs::remove_file(self.place()); open = None }
                (false, Some(_)) => { let _ = std::fs::remove_file(self.place()); if let Some(t) = open.take() { let _ = t.close().await; } }
                _ => {}
            }
            sleep(LOOK).await;
        }
    }
}
