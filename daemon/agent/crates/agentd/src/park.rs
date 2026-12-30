use crate::*;
use serde::{Deserialize, Serialize};
use std::os::unix::fs::OpenOptionsExt;

const FRESH_MS: i64 = 10 * 60 * 1000;
const GRACE: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize)]
pub struct Parked { pub at: i64, pub ask: Ask, pub task: String, pub row: u64, pub tried: bool, pub work: Vec<Msg>, pub left: Option<Turn>, pub log: Log }

fn file() -> std::path::PathBuf { state_dir().join("parked.json") }

pub fn keep(p: &Parked) -> Result<()> {
    std::fs::create_dir_all(state_dir())?;
    let _ = std::fs::remove_file(file());
    let f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file())?;
    serde_json::to_writer(&f, p)?;
    Ok(f.sync_all()?)
}

pub fn take() -> Option<Parked> {
    let s = std::fs::read(file()).ok()?;
    std::fs::remove_file(file()).ok()?;
    serde_json::from_slice(&s).ok().filter(|p: &Parked| (0..FRESH_MS).contains(&(dome_memory::now_ms() - p.at)))
}

impl Daemon {
    pub async fn leave(&self) {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut term) = signal(SignalKind::terminate()) else { return std::future::pending().await };
        term.recv().await;
        self.pause().await
    }

    pub async fn pause(&self) {
        self.s.park.now();
        let _ = tokio::time::timeout(GRACE, async { while self.busy.load(Ordering::SeqCst) > 0 { tokio::time::sleep(Duration::from_millis(20)).await } }).await;
    }

    pub async fn go_on(&self, p: Parked) -> Result<String> {
        self.busy.fetch_add(1, Ordering::SeqCst);
        let (since, clock) = (self.s.stop.now(), Instant::now());
        let id = p.task.rsplit('/').next().and_then(|i| i.parse().ok()).unwrap_or(0);
        let (a, task, mut work) = (p.ask, p.task, p.work);
        let _ = self.s.events.send(Event::Status { text: "going on after the restart".into() });
        let r = async {
            let mut h = self.hist.lock().await;
            let from = if a.from == Front::Cli { Front::Shell } else { a.from };
            let cx = Ctx { s: self.s.clone(), cwd: a.cwd.clone().unwrap_or_else(home), from, since, task: task.clone(), private: false, log: Arc::new(Mutex::new(p.log)) };
            let model = if self.cfg.only_local { self.agent.model.pick(true)? } else { self.agent.model.pick(false).unwrap_or_else(|_| self.agent.model.clone()) };
            self.agent.model.room().await;
            let start = work.iter().rposition(|m| matches!(m, Msg::User(_))).unwrap_or(0);
            let r = self.agent.go_on(&model, &cx, &mut work, p.left, 0).await;
            self.ended(&cx, &mut h, &a, p.row, p.tried, work, start, r).await
        }.await;
        self.close(id, &task, &a.text, a.from, false, clock, r).await
    }
}
