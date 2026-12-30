use crate::{Backend, Record, now_ms};
use anyhow::{Result, bail};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::Mutex;

#[derive(Default)]
pub struct Ram(Mutex<(u64, Vec<Record>)>);

fn words(s: &str) -> Vec<String> { s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect() }

impl Ram {
    fn run(&self, method: &str, a: &Value) -> Result<Value> {
        let mut g = self.0.lock().unwrap();
        let kinds: Vec<&str> = a["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let fits = |r: &Record| (kinds.is_empty() || kinds.contains(&r.kind.as_str())) && a["session"].as_u64().is_none_or(|s| s == r.session)
            && a["app"].as_str().is_none_or(|x| r.app.is_empty() || r.app.eq_ignore_ascii_case(x));
        let limit = a["limit"].as_u64().unwrap_or(20) as usize;
        let out = |v: Vec<&Record>| json!({"records": v.into_iter().map(|r| { let mut j = serde_json::to_value(r).unwrap(); j["score"] = json!(r.score); j }).collect::<Vec<_>>()});
        Ok(match method {
            "add" => {
                let mut ids = vec![];
                for v in a["records"].as_array().into_iter().flatten() {
                    let mut r: Record = serde_json::from_value(v.clone())?;
                    if r.at == 0 { r.at = now_ms() }
                    let old = g.1.iter().position(|o| (r.id != 0 && o.id == r.id) || (!r.source.is_empty() && o.source == r.source));
                    match old { Some(i) => { r.id = g.1[i].id; ids.push(r.id); g.1[i] = r } None => { g.0 += 1; r.id = g.0; ids.push(r.id); g.1.push(r) } }
                }
                json!({"ids": ids})
            }
            "get" => match g.1.iter().find(|r| Some(r.id) == a["id"].as_u64()) { Some(r) => serde_json::to_value(r)?, None => bail!("NoRecord") },
            "forget" => { let ids: Vec<u64> = a["ids"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect(); g.1.retain(|r| !ids.contains(&r.id)); json!({"forgotten": ids.len()}) }
            "list" => { let mut v: Vec<&Record> = g.1.iter().filter(|r| fits(r)).collect(); v.sort_by_key(|r| std::cmp::Reverse((r.at, r.id))); v.truncate(limit); out(v) }
            "search" => {
                let q = words(a["query"].as_str().unwrap_or(""));
                for r in g.1.iter_mut() { let w = words(&format!("{} {} {}", r.title, r.text, r.app)); r.score = q.iter().filter(|x| w.contains(x)).count() as f32 }
                let mut v: Vec<&Record> = g.1.iter().filter(|r| r.score > 0.0 && fits(r)).collect();
                v.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.at.cmp(&a.at)));
                v.truncate(limit);
                out(v)
            }
            _ => bail!("no {method}"),
        })
    }
}

impl Backend for Ram {
    fn call<'a>(&'a self, method: &'a str, args: Value) -> BoxFuture<'a, Result<Value>> { let r = self.run(method, &args); Box::pin(async move { r }) }
}
