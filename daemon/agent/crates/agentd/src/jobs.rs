use crate::*;
use crate::park::Parked;
use serde::{Deserialize, Serialize};
use std::os::unix::fs::OpenOptionsExt;

#[derive(Serialize, Deserialize)]
struct Waiting { q: String, was: Parked }

struct Away { on: Stop, asked: Arc<Mutex<String>> }

impl Confirm for Away {
    fn ask<'a>(&'a self, from: Front, q: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.query(from, Query { q: q.into(), ..Default::default() }).await.is_some() })
    }
    fn query(&self, _: Front, query: Query) -> BoxFuture<'_, Option<String>> {
        let picks = query.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join(", ");
        *self.asked.lock().unwrap() = if picks.is_empty() { query.q } else { format!("{} ({picks})", query.q) };
        self.on.all();
        Box::pin(std::future::pending())
    }
}

struct Told { yes: Mutex<Option<String>>, live: Arc<dyn Confirm> }

impl Confirm for Told {
    fn ask<'a>(&'a self, from: Front, q: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.query(from, Query { q: q.into(), ..Default::default() }).await.is_some() })
    }
    fn query(&self, from: Front, query: Query) -> BoxFuture<'_, Option<String>> {
        let said = self.yes.lock().unwrap().take();
        if said.is_some_and(|q| q == query.q) && query.choices.is_empty() && !query.fill { return Box::pin(async { Some(String::new()) }) }
        self.live.query(from, query)
    }
}

fn file(job: u64) -> std::path::PathBuf { dome_tools::jobs::waiting(&state_dir(), job) }

fn keep(job: u64, w: &Waiting) -> Result<()> {
    let (p, new) = (file(job), file(job).with_extension("new"));
    std::fs::create_dir_all(p.parent().unwrap())?;
    let _ = std::fs::remove_file(&new);
    let f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
    serde_json::to_writer(&f, w)?;
    f.sync_all()?;
    Ok(std::fs::rename(new, p)?)
}

fn said(text: &str) -> Option<bool> {
    let t = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    if recall::onward(&t) || ["yes", "y", "yes please", "ok", "okay", "do it", "go ahead", "sí", "si", "dale", "hazlo"].contains(&t.as_str()) { return Some(true) }
    ["no", "n", "no thanks", "don't", "no gracias"].contains(&t.as_str()).then_some(false)
}

impl Daemon {
    pub async fn job(&self, job: u64, a: Ask) -> Result<String> {
        if !self.jobs.lock().unwrap().insert(job) { return Ok(String::new()) }
        let _ = std::fs::remove_file(file(job));
        let r = self.apart(job, a, None).await;
        self.jobs.lock().unwrap().remove(&job);
        r
    }

    pub(crate) async fn answered(&self, a: &Ask) -> Option<Result<String>> {
        let yes = said(&a.text)?;
        let job = self.asking.lock().unwrap().filter(|(turn, _)| self.turns.lock().unwrap().last().is_some_and(|t| t.id == *turn))?.1;
        let w: Waiting = serde_json::from_slice(&std::fs::read(file(job)).ok()?).ok()?;
        if a.local || !a.answers || !self.jobs.lock().unwrap().insert(job) { return None }
        *self.asking.lock().unwrap() = None;
        let _ = std::fs::remove_file(file(job));
        let r = if yes { self.apart(job, a.clone(), Some(w)).await } else {
            let id = self.begin(a);
            let text = "All right, I left it.".to_string();
            let _ = self.s.events.send(Event::Reply { text: text.clone(), done: true, at: None });
            self.finish(id, End::Completed, text.clone());
            Ok(text)
        };
        self.jobs.lock().unwrap().remove(&job);
        Some(r)
    }

    async fn apart(&self, job: u64, a: Ask, was: Option<Waiting>) -> Result<String> {
        self.busy.fetch_add(1, Ordering::SeqCst);
        self.touch();
        let (since, clock, id) = (self.s.stop.now(), Instant::now(), self.begin(&a));
        let task = format!("{}/{id}", self.session.lock().unwrap());
        let row = self.wrote(&task, &a.text, a.from, false, None).await;
        let r = self.alone(job, &a, was, since, &task, row, id).await;
        self.close(id, &task, &a.text, a.from, false, clock, r).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn alone(&self, job: u64, a: &Ask, was: Option<Waiting>, since: u64, task: &str, row: u64, id: u64) -> Result<Done> {
        let mut h = self.hist.lock().await;
        let (park, asked) = (Park::default(), Arc::new(Mutex::new(String::new())));
        let on = park.on.clone();
        let confirm: Arc<dyn Confirm> = match &was {
            Some(w) => Arc::new(Told { yes: Mutex::new(Some(w.q.clone())), live: self.confirm.clone() }),
            None => Arc::new(Away { on: on.clone(), asked: asked.clone() }),
        };
        let first = was.as_ref().map_or_else(|| a.clone(), |w| w.was.ask.clone());
        let log = was.as_ref().map(|w| w.was.log.clone()).unwrap_or_default();
        let cx = Ctx { s: Arc::new(self.s.apart(confirm, park)), cwd: first.cwd.clone().unwrap_or_else(home), from: a.from, since, task: task.into(), private: self.cfg.only_local, log: Arc::new(Mutex::new(log)) };
        if cx.stopped() { return Ok(Done { text: String::new(), end: End::Cancelled, usage: Usage::default() }) }
        let model = if self.cfg.only_local { self.agent.model.pick(true)? } else { self.agent.model.pick(false).unwrap_or_else(|_| self.agent.model.clone()) };
        if !model.local() && self.budget.day_tokens > 0 && self.spend.today().total() >= self.budget.day_tokens {
            let text = "Today's token budget is used up, so the planned job did not run.".to_string();
            let _ = self.s.events.send(Event::Reply { text: text.clone(), done: true, at: None });
            return Ok(Done { text, end: End::Refused, usage: Usage::default() });
        }
        self.agent.model.room().await;
        let mut work = vec![];
        let mut r = {
            let work = &mut work;
            let run = async {
                match was {
                    Some(w) => { *work = w.was.work; self.agent.go_on(&model, &cx, work, w.was.left, 0).await }
                    None => { let text = format!("{}{}", a.text, self.context(&a.text, None).await); self.agent.run_after(&model, &cx, work, text, None).await }
                }
            };
            tokio::pin!(run);
            tokio::select! {
                r = &mut run => r,
                _ = self.s.park.asked() => { on.all(); run.await }
            }
        };
        let left = cx.s.park.left.lock().unwrap().take();
        if let Some(left) = left {
            let (q, log) = (asked.lock().unwrap().clone(), cx.log.lock().unwrap().clone());
            let text = if q.is_empty() { "A restart stopped this planned job. Go on with it? (yes or no)".to_string() } else { format!("The planned job {:?} needs your yes: {q} (yes or no)", first.text) };
            keep(job, &Waiting { q, was: Parked { at: dome_memory::now_ms(), ask: first, task: task.into(), row, tried: true, work, left, log } })?;
            *self.asking.lock().unwrap() = Some((id, job));
            let _ = self.s.events.send(Event::Reply { text: text.clone(), done: true, at: None });
            r = r.map(|d| Done { text, end: End::Partial, ..d });
        }
        if let Ok(d) = &r {
            for m in [Msg::User(a.text.clone()), Msg::Assistant(Turn { text: if d.text.is_empty() { "(done)".into() } else { d.text.clone() }, ..Default::default() })] { h.open.push(m.clone()); h.all.push(m) }
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_plain_yes_or_no_answers_a_waiting_job() {
        for (t, want) in [("Yes!", Some(true)), ("continue", Some(true)), ("sí", Some(true)), ("No.", Some(false)), ("yes and delete the rest", None), ("no idea, what is it?", None), ("", None)] { assert_eq!(said(t), want, "{t}") }
    }

    #[tokio::test]
    async fn a_yes_counts_once_and_only_for_the_same_question() {
        struct Never;
        impl Confirm for Never {
            fn ask<'a>(&'a self, _: Front, _: &'a str) -> BoxFuture<'a, bool> { Box::pin(async { false }) }
            fn query(&self, _: Front, _: Query) -> BoxFuture<'_, Option<String>> { Box::pin(async { None }) }
        }
        let told = |q: &str| Told { yes: Mutex::new(Some(q.into())), live: Arc::new(Never) };
        let t = told("Delete a?");
        assert!(t.ask(Front::Shell, "Delete a?").await && !t.ask(Front::Shell, "Delete a?").await);
        assert!(!told("Delete a?").ask(Front::Shell, "Delete b?").await && !told("").ask(Front::Shell, "Delete b?").await);
        assert!(told("Which?").query(Front::Shell, Query { q: "Which?".into(), fill: true, ..Default::default() }).await.is_none());
    }
}
