use crate::{Config, Llm};
use dome_core::{Fault, Kind, Model, Msg, Result, Spec, Turn};
use futures::future::BoxFuture;
use std::{collections::BTreeMap, sync::{Arc, RwLock}};

pub struct Models { all: BTreeMap<String, Arc<dyn Model>>, now: RwLock<String>, only_local: bool }

impl Models {
    pub fn new(first: Config, more: BTreeMap<String, Config>, only_local: bool) -> Result<Self> {
        let mut all: BTreeMap<String, Arc<dyn Model>> = BTreeMap::new();
        if !first.name.is_empty() || first.local.is_some() { all.insert("default".into(), Arc::new(Llm::new(first)?)); }
        for (name, c) in more { let m = Llm::new(c).map_err(|e| anyhow::anyhow!("models.{name}: {e}"))?; all.insert(name, Arc::new(m)); }
        Self::of(all, only_local)
    }

    pub fn of(all: BTreeMap<String, Arc<dyn Model>>, only_local: bool) -> Result<Self> {
        let fits = |m: &Arc<dyn Model>| !only_local || m.local();
        let now = if all.get("default").is_some_and(fits) { "default".into() } else {
            all.iter().find(|(_, m)| fits(m)).map(|(n, _)| n.clone()).ok_or_else(|| anyhow::anyhow!("no {}model is set", if only_local { "local " } else { "" }))?
        };
        Ok(Models { all, now: RwLock::new(now), only_local })
    }

    fn name(&self) -> String {
        let now = self.now.read().unwrap().clone();
        if !self.all[&now].ready() && self.all.get("default").is_some_and(|d| d.ready() && (!self.only_local || d.local())) { "default".into() } else { now }
    }

    fn at(&self) -> Arc<dyn Model> { self.all[&self.name()].clone() }
}

impl Model for Models {
    fn id(&self) -> String { self.at().id() }
    fn local(&self) -> bool { self.at().local() }
    fn context(&self) -> u32 { self.at().context() }
    fn cost(&self, u: &dome_core::Usage) -> Option<f64> { self.at().cost(u) }
    fn list(&self) -> (String, Vec<String>) { (self.name(), self.all.iter().filter(|(_, m)| m.ready() && (!self.only_local || m.local())).map(|(n, _)| n.clone()).collect()) }

    fn loaded(&self) -> bool { self.at().loaded() }

    fn room(&self) -> BoxFuture<'_, ()> {
        let now = self.at();
        Box::pin(async move {
            if !now.local() { return }
            for m in self.all.values().filter(|m| !Arc::ptr_eq(m, &now)) { m.unload().await }
        })
    }

    fn load(&self) -> BoxFuture<'_, Result<()>> { Box::pin(async move { self.room().await; self.at().load().await }) }
    fn unload(&self) -> BoxFuture<'_, ()> { Box::pin(async move { for m in self.all.values() { m.unload().await } }) }

    fn choose(&self, name: &str) -> Result<()> {
        let m = self.all.get(name).ok_or_else(|| anyhow::anyhow!("no model {name}"))?;
        if self.only_local && !m.local() { return Err(Fault::new(Kind::LocalOnly, "").into()) }
        if !m.ready() { return Err(Fault::new(Kind::Key, "nobody is signed in to ChatGPT").into()) }
        *self.now.write().unwrap() = name.into();
        Ok(())
    }

    fn pick(&self, local: bool) -> Result<Arc<dyn Model>> {
        let m = self.at();
        if m.local() || !(local || self.only_local) { return Ok(m) }
        self.all.values().find(|m| m.loaded()).or_else(|| self.all.values().find(|m| m.local())).cloned().ok_or_else(|| Fault::new(Kind::LocalOnly, "").into())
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
