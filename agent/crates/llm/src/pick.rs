use crate::{Config, Llm, Provider, catalog::{self, Vendor}, chatgpt, key};
use dome_core::{Fault, Kind, Login, Model, Msg, Offer, Result, Spec, Turn};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::{Arc, OnceLock, RwLock}, time::Duration};

const HERE: &str = "local";
const PLAN: &str = "chatgpt";

#[derive(Clone)]
struct Entry { offer: Offer, alias: String, cfg: Config, made: Arc<OnceLock<Arc<dyn Model>>> }

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept { now: String, cloud: String, local: String, plan: Vec<String> }

#[derive(Default)]
struct State { shelf: Vec<Entry>, vendors: Vec<Vendor>, kept: Kept }

pub struct Models { own: Vec<Entry>, state: RwLock<State>, only_local: bool, dir: Option<PathBuf> }

struct Nobody(String);

impl Model for Nobody {
    fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> BoxFuture<'a, Result<Turn>> { Box::pin(async { Err(Fault::new(Kind::Key, self.0.clone()).into()) }) }
}

impl Entry {
    fn made(alias: &str, name: String, cfg: Config, m: Arc<dyn Model>) -> Self {
        let local = m.local();
        let from = if local { "This PC".to_string() } else { cfg.split().map(|(p, _)| p.profile().name.to_string()).unwrap_or_default() };
        let by = if local { HERE.to_string() } else { from.clone() };
        Entry { offer: Offer { id: format!("{by}/{name}"), name, by, from, local }, alias: alias.into(), cfg, made: Arc::new(m.into()) }
    }

    fn of(offer: Offer, cfg: Config) -> Self { Entry { offer, alias: String::new(), cfg, made: Default::default() } }

    fn model(&self) -> Arc<dyn Model> {
        self.made.get_or_init(|| Llm::new(self.cfg.clone()).map_or_else(|e| Arc::new(Nobody(e.to_string())) as Arc<dyn Model>, |m| Arc::new(m))).clone()
    }

    fn ready(&self) -> bool { self.cfg.provider != Some(Provider::ChatGpt) || self.cfg.endpoint.is_some() || chatgpt::signed() }

    fn is(&self, name: &str) -> bool { self.offer.id == name || !self.alias.is_empty() && self.alias == name }
}

impl State {
    fn side(&self, local: bool) -> Option<&Entry> {
        let want = if local { &self.kept.local } else { &self.kept.cloud };
        let fits = |e: &&Entry| e.offer.local == local && e.ready();
        self.shelf.iter().filter(fits).find(|e| e.is(want)).or_else(|| self.shelf.iter().find(fits))
    }

    fn now(&self) -> Option<&Entry> {
        let k = &self.kept;
        let on = |local| self.side(local).or_else(|| self.side(!local));
        self.shelf.iter().find(|e| e.is(&k.now) && e.ready()).or_else(|| if k.now.is_empty() { self.shelf.iter().find(|e| e.ready()) } else { on(k.now == k.local) })
    }

    fn find(&self, name: &str) -> Option<&Entry> {
        let same = |a: &str| a.eq_ignore_ascii_case(name);
        self.shelf.iter().find(|e| e.is(name)).or_else(|| self.shelf.iter().find(|e| same(&e.offer.name) || e.offer.id.split_once('/').is_some_and(|(_, m)| same(m))))
    }
}

impl Models {
    pub fn new(first: Config, more: BTreeMap<String, Config>, only_local: bool) -> Result<Self> {
        let first = Some(("default".to_string(), first)).filter(|(_, c)| !c.name.is_empty() || c.local.is_some());
        let own = first.into_iter().chain(more).map(|(alias, c)| {
            let m = Llm::new(c.clone()).map_err(|e| anyhow::anyhow!("models.{alias}: {e}"))?;
            let name = c.split()?.1;
            let name = if !name.is_empty() { name } else { c.local.as_ref().and_then(|l| l.gguf.file_stem()?.to_str()).unwrap_or(&alias).to_string() };
            Ok(Entry::made(&alias, name, c, Arc::new(m)))
        }).collect::<Result<Vec<_>>>()?;
        Self::with(own, only_local)
    }

    pub fn of(all: BTreeMap<String, Arc<dyn Model>>, only_local: bool) -> Result<Self> {
        Self::with(all.into_iter().map(|(n, m)| Entry::made(&n, n.clone(), Config::default(), m)).collect(), only_local)
    }

    fn with(own: Vec<Entry>, only_local: bool) -> Result<Self> {
        let own: Vec<Entry> = own.into_iter().filter(|e| !only_local || e.offer.local).collect();
        anyhow::ensure!(!only_local || !own.is_empty(), "no local model is set");
        let m = Models { own, state: Default::default(), only_local, dir: None };
        m.stock();
        Ok(m)
    }

    pub fn kept(mut self, dir: PathBuf) -> Self {
        {
            let mut s = self.state.write().unwrap();
            s.kept = std::fs::read(dir.join("model.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            if !self.only_local { s.vendors = catalog::cached(&dir.join("models.json")) }
        }
        self.dir = Some(dir);
        self.stock();
        self
    }

    fn base<'a>(&'a self, v: &Vendor) -> Option<&'a Config> { self.own.iter().map(|e| &e.cfg).find(|c| v.runs(c)) }

    fn stock(&self) {
        let mut s = self.state.write().unwrap();
        let old = std::mem::take(&mut s.shelf);
        let mut shelf: Vec<Entry> = vec![];
        let mut add = |mut e: Entry| {
            if shelf.iter().any(|o| o.offer.id == e.offer.id) {
                if e.alias.is_empty() { return }
                e.offer.id += &format!("#{}", e.alias);
                e.offer.name += &format!(" ({})", e.alias);
            }
            if let Some(o) = old.iter().find(|o| e.alias.is_empty() && o.offer.id == e.offer.id && o.cfg == e.cfg) { e.made = o.made.clone() }
            shelf.push(e)
        };
        for e in &self.own {
            let mut e = e.clone();
            if !e.offer.local && let Some(v) = s.vendors.iter().find(|v| v.runs(&e.cfg)) {
                let model = e.offer.name.clone();
                if let Some(i) = v.items.iter().find(|i| i.id == model) { e.offer.name = i.name.clone() }
                (e.offer.id, e.offer.by, e.offer.from) = (format!("{}/{model}", v.id), v.id.clone(), v.name.clone());
            }
            add(e)
        }
        if !self.only_local {
            let known = s.vendors.iter().find(|v| v.id == "openai");
            for slug in s.kept.plan.iter().filter(|_| chatgpt::signed()) {
                let name = known.and_then(|v| v.items.iter().find(|i| i.id == *slug)).map_or(slug, |i| &i.name).clone();
                add(Entry::of(Offer { id: format!("{PLAN}/{slug}"), name, by: PLAN.into(), from: "ChatGPT".into(), local: false }, Config { provider: Some(Provider::ChatGpt), name: slug.clone(), reasoning: Some("low".into()), ..Default::default() }));
            }
            let harness = crate::harness::there();
            for v in &s.vendors {
                let base = self.base(v).filter(|_| !key::mine(&v.id));
                let (paid, free) = (base.is_some() || key::seen(&v.id, &v.env), v.id == catalog::FREE);
                if !paid && !free { continue }
                for i in v.items.iter().filter(|i| if free && i.free() { harness } else { paid }) { add(Entry::of(Offer { id: format!("{}/{}", v.id, i.id), name: i.name.clone(), by: v.id.clone(), from: v.name.clone(), local: false }, v.config(i, base))) }
            }
        }
        s.shelf = shelf;
    }

    fn save(&self, k: &Kept) { if let Some(d) = &self.dir && let Err(e) = serde_json::to_vec(k).map_err(anyhow::Error::from).and_then(|b| key::write(&d.join("model.json"), &b)) { eprintln!("models: {e}") } }

    fn at(&self) -> Arc<dyn Model> { self.state.read().unwrap().now().map_or_else(|| Arc::new(Nobody("no model yet: log in to a provider first".into())) as _, Entry::model) }

    fn running(&self) -> Vec<Arc<dyn Model>> { self.state.read().unwrap().shelf.iter().filter(|e| e.offer.local).filter_map(|e| e.made.get().cloned()).collect() }
}

impl Model for Models {
    fn id(&self) -> String { self.at().id() }
    fn local(&self) -> bool { self.at().local() }
    fn context(&self) -> u32 { self.at().context() }
    fn cost(&self, u: &dome_core::Usage) -> Option<f64> { self.at().cost(u) }
    fn loaded(&self) -> bool { self.at().loaded() }
    fn now(&self) -> Offer { self.state.read().unwrap().now().map(|e| e.offer.clone()).unwrap_or_default() }
    fn offers(&self) -> Vec<Offer> { self.state.read().unwrap().shelf.iter().filter(|e| e.ready()).map(|e| e.offer.clone()).collect() }

    fn logins(&self) -> Vec<Login> {
        if self.only_local { return vec![] }
        self.state.read().unwrap().vendors.iter().map(|v| Login { id: v.id.clone(), name: v.name.clone(), mine: key::mine(&v.id), set: key::seen(&v.id, &v.env) || self.base(v).is_some() }).collect()
    }

    fn keep(&self, id: &str, key: Option<&str>) -> Result<()> {
        if self.only_local { return Err(Fault::new(Kind::LocalOnly, "").into()) }
        anyhow::ensure!(self.state.read().unwrap().vendors.iter().any(|v| v.id == id), "no provider {id}");
        key::keep(id, key)?;
        self.stock();
        Ok(())
    }

    fn refresh(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Some(dir) = self.dir.as_ref().filter(|_| !self.only_local) else { return };
            let Ok(web) = reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(60)).build() else { return };
            let (vendors, plan) = tokio::join!(async { catalog::fresh(&web, &dir.join("models.json")).await }, async { if chatgpt::signed() { chatgpt::models(&web).await.map(Some) } else { Ok(None) } });
            {
                let mut s = self.state.write().unwrap();
                match vendors { Ok(Some(v)) => s.vendors = v, Ok(None) => {} Err(e) => eprintln!("models: {e}") }
                match plan { Ok(Some(p)) if p != s.kept.plan => { s.kept.plan = p; self.save(&s.kept) } Ok(_) => {} Err(e) => eprintln!("chatgpt: {e}") }
            }
            self.stock();
        })
    }

    fn room(&self) -> BoxFuture<'_, ()> {
        let now = self.at();
        Box::pin(async move {
            if !now.local() { return }
            for m in self.running().iter().filter(|m| !Arc::ptr_eq(m, &now)) { m.unload().await }
        })
    }

    fn load(&self) -> BoxFuture<'_, Result<()>> { Box::pin(async move { self.room().await; self.at().load().await }) }
    fn unload(&self) -> BoxFuture<'_, ()> { Box::pin(async move { for m in self.running() { m.unload().await } }) }

    fn choose(&self, name: &str) -> Result<()> {
        let mut s = self.state.write().unwrap();
        let e = match name { "cloud" | "local" if s.shelf.iter().all(|e| !e.is(name)) => s.side(name == "local").ok_or_else(|| anyhow::anyhow!("{}", if name == "local" { "no local model on this PC" } else { "no cloud model yet: log in to a provider first" }))?, _ => s.find(name).ok_or_else(|| anyhow::anyhow!("no model {name}"))? };
        if !e.ready() { return Err(Fault::new(Kind::Key, "nobody is signed in to ChatGPT").into()) }
        let (id, local) = (if e.alias.is_empty() { e.offer.id.clone() } else { e.alias.clone() }, e.offer.local);
        *(if local { &mut s.kept.local } else { &mut s.kept.cloud }) = id.clone();
        s.kept.now = id;
        self.save(&s.kept);
        Ok(())
    }

    fn pick(&self, local: bool) -> Result<Arc<dyn Model>> {
        let m = self.at();
        if m.local() || !(local || self.only_local) { return Ok(m) }
        self.running().into_iter().find(|m| m.loaded()).or_else(|| self.state.read().unwrap().side(true).map(Entry::model)).ok_or_else(|| Fault::new(Kind::LocalOnly, "").into())
    }

    fn guess<'a>(&'a self, sys: &'a str, text: &'a str, lead: &'a str) -> BoxFuture<'a, Result<Option<(String, f64)>>> {
        let m = self.at();
        Box::pin(async move { m.guess(sys, text, lead).await })
    }

    fn turn<'a>(&'a self, sys: &'a str, hist: &'a [Msg], tools: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync)) -> BoxFuture<'a, Result<Turn>> {
        let m = self.at();
        Box::pin(async move { m.turn(sys, hist, tools, on_text).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shelf(dir: &std::path::Path) -> Models {
        let model = |id: &str| json!({"id": id, "name": id.to_uppercase(), "tool_call": true, "modalities": {"output": ["text"]}});
        let v = |url: &str| json!({"npm": "@ai-sdk/openai-compatible", "api": url, "env": ["LUPA_TEST_NO_SUCH_KEY"], "models": {"a": model("a"), "b": model("b")}});
        std::fs::write(dir.join("models.json"), serde_json::to_vec(&catalog::read(&json!({"mine": v("https://mine.example/v1"), "lupa-test-other": v("https://other.example/v1")}))).unwrap()).unwrap();
        let far = Config { name: "a".into(), endpoint: Some("https://mine.example/v1".into()), key: Some("work".into()), context: Some(7), ..Default::default() };
        let near = Config { name: "q".into(), endpoint: Some("http://localhost:1/v1".into()), ..Default::default() };
        Models::new(far, BTreeMap::from([("home".into(), near)]), false).unwrap().kept(dir.into())
    }

    #[test]
    fn a_provider_with_a_key_brings_all_its_models_and_the_choice_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let m = shelf(d.path());
        let ids = |m: &Models| m.offers().into_iter().map(|o| o.id).collect::<Vec<_>>();
        assert_eq!(ids(&m), ["mine/a", "local/q", "mine/b"]);
        assert_eq!((m.now().name.as_str(), m.context()), ("A", 7), "a model from the settings keeps its settings");
        m.choose("b").unwrap();
        m.choose("local").unwrap();
        assert!(m.now().local && m.now().id == "local/q");
        m.choose("cloud").unwrap();
        assert_eq!(m.now().id, "mine/b", "the slider goes back to the last one used");
        assert_eq!(shelf(d.path()).now().id, "mine/b");
        assert!(m.logins().iter().any(|l| l.id == "mine" && l.set && !l.mine) && m.logins().iter().any(|l| l.id == "lupa-test-other" && !l.set));
        assert!(m.keep("nobody", Some("k")).is_err() && m.choose("lupa-test-other/a").is_err());
    }

    #[test]
    fn a_local_choice_never_turns_into_a_cloud_one() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("model.json"), r#"{"now":"local/gone","local":"local/gone","cloud":"mine/a"}"#).unwrap();
        assert!(shelf(d.path()).now().local);
    }

    #[tokio::test]
    async fn with_nothing_set_it_says_what_to_do() {
        let m = Models::new(Config::default(), BTreeMap::new(), false).unwrap();
        assert!(m.offers().is_empty() && m.turn("", &[], &[], &|_| {}).await.unwrap_err().to_string().contains("log in"));
    }
}
