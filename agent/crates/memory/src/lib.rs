pub mod learn;
pub mod ram;
mod tongue;

pub use ram::Ram;

use anyhow::Result;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::{SystemTime, UNIX_EPOCH}};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub id: u64, pub kind: String, pub at: i64, #[serde(skip_serializing)] pub zone: i32, pub session: u64,
    pub app: String, pub source: String, pub title: String, pub text: String, pub body: Value,
    #[serde(skip_serializing)] pub score: f32,
}

pub trait Backend: Send + Sync {
    fn call<'a>(&'a self, method: &'a str, args: Value) -> BoxFuture<'a, Result<Value>>;
}

pub struct Yud(pub yudae_client::Client);

impl Backend for Yud {
    fn call<'a>(&'a self, method: &'a str, args: Value) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { Ok(self.0.internal("memory", method, &args).await?) })
    }
}

#[derive(Clone)]
pub struct Store(Arc<dyn Backend>);

#[derive(Clone, Debug, Default)]
pub struct Find<'a> { pub kinds: &'a [&'a str], pub app: &'a str, pub session: u64, pub when: &'a str, pub limit: usize }

impl Find<'_> {
    fn args(&self) -> Value {
        let mut v = json!({"limit": self.limit.clamp(1, 200)});
        if !self.kinds.is_empty() { v["kinds"] = json!(self.kinds) }
        if !self.app.is_empty() { v["app"] = self.app.into() }
        if self.session != 0 { v["session"] = self.session.into() }
        if !self.when.is_empty() { v["when"] = self.when.into() }
        v
    }
}

pub fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

pub fn slug(s: &str) -> String {
    let s: String = s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).take(8).collect::<Vec<_>>().join("-")
}

const HINTS: &[&str] = &["password", "passwd", "contraseña", "passphrase", "api_key", "apikey", "api key", "secret", "token", "bearer"];

fn keylike(w: &str) -> bool {
    let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    w.len() >= 20 && !w.contains(['/', '.']) && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_+=".contains(c)) && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic())
}

pub fn looks_secret(s: &str) -> bool { redact(s) != s }

pub fn redact(s: &str) -> String {
    let low = s.to_lowercase();
    let hinted = HINTS.iter().any(|h| low.contains(h));
    let mut after = false;
    s.split_inclusive(char::is_whitespace).map(|part| {
        let w = part.trim_end();
        let l = w.to_lowercase();
        let hint = HINTS.iter().any(|h| l.contains(h.split(' ').next_back().unwrap())) && hinted;
        let assigned = hint && w.find(['=', ':']).is_some_and(|i| i + 1 < w.len());
        let filler = ["is", "es", "=", ":", "la", "the", "my", "for", "para", "to", "de", "of"].contains(&l.as_str());
        let hide = keylike(w) || assigned || (after && !filler && w.chars().any(|c| c.is_ascii_digit() || c.is_ascii_punctuation()));
        after = hint || (after && filler);
        if hide { format!("[hidden]{}", &part[w.len()..]) } else { part.into() }
    }).collect()
}

fn redact_all(v: &mut Value) {
    match v {
        Value::String(s) => *s = redact(s),
        Value::Array(a) => a.iter_mut().for_each(redact_all),
        Value::Object(m) => m.values_mut().for_each(redact_all),
        _ => {}
    }
}

impl Store {
    pub fn new(b: impl Backend + 'static) -> Self { Store(Arc::new(b)) }
    pub fn ram() -> Self { Self::new(Ram::default()) }
    pub fn daemon(sock: PathBuf) -> Self { Self::new(Yud(yudae_client::Client { connect: std::time::Duration::from_millis(500), ..yudae_client::Client::new(sock) })) }

    pub async fn add(&self, mut r: Record) -> Result<u64> {
        r.title = redact(&r.title);
        r.text = redact(&r.text);
        redact_all(&mut r.body);
        let v = self.0.call("add", json!({"records": [r]})).await?;
        v["ids"][0].as_u64().ok_or_else(|| anyhow::anyhow!("the store gave no id"))
    }

    async fn records(&self, method: &str, args: Value) -> Result<Vec<Record>> {
        let mut v = self.0.call(method, args).await?;
        Ok(serde_json::from_value(v["records"].take()).unwrap_or_default())
    }

    pub async fn get(&self, id: u64) -> Result<Record> { Ok(serde_json::from_value(self.0.call("get", json!({"id": id})).await?)?) }
    pub async fn list(&self, f: Find<'_>) -> Result<Vec<Record>> { self.records("list", f.args()).await }
    pub async fn search(&self, q: &str, f: Find<'_>) -> Result<Vec<Record>> {
        let mut a = f.args();
        a["query"] = q.into();
        self.records("search", a).await
    }
    pub async fn forget(&self, ids: &[u64]) -> Result<()> { self.0.call("forget", json!({"ids": ids})).await.map(|_| ()) }
    pub async fn outcome(&self, id: u64, ok: bool) -> Result<()> {
        let mut r = self.get(id).await?;
        let n = |r: &Record, k: &str| r.body[k].as_u64().unwrap_or(0);
        if !r.body.is_object() { r.body = json!({}) }
        let (key, row) = if ok { ("wins", 0) } else { ("losses", n(&r, "row") + 1) };
        r.body[key] = (n(&r, key) + 1).into();
        r.body["row"] = row.into();
        if r.body["pinned"] != true && row >= 2 { r.body["state"] = "retired".into() } else if ok { r.body["state"] = Value::Null }
        self.add(r).await.map(|_| ())
    }

    pub async fn import(&self, dir: &std::path::Path) -> Result<Value> { self.0.call("import", json!({"path": dir})).await }

    pub async fn note(&self, kind: &str, title: &str, app: &str, text: &str, explicit: bool) -> Result<u64> {
        anyhow::ensure!(!looks_secret(title) && !looks_secret(text), "refused: looks like a secret");
        let source = format!("note:{}:{}", app.to_lowercase(), slug(&format!("{kind} {title}")));
        let old = self.search(title, Find { kinds: &[kind], limit: 10, ..Default::default() }).await?.into_iter().find(|r| r.source == source);
        let mut body = json!({"explicit": explicit, "wins": 0, "losses": 0, "version": 1});
        if let Some(o) = old {
            for k in ["pinned", "before"] { if !o.body[k].is_null() { body[k] = o.body[k].clone() } }
            if o.text == text { return Ok(o.id) }
            body["version"] = (o.body["version"].as_u64().unwrap_or(1) + 1).into();
            let mut before: Vec<Value> = body["before"].as_array().cloned().unwrap_or_default();
            before.push(o.text.into());
            if before.len() > 5 { before.remove(0); }
            body["before"] = before.into();
        }
        self.add(Record { kind: kind.into(), title: title.into(), app: app.to_lowercase(), text: text.into(), source, body, ..Default::default() }).await
    }
}

pub fn wins(r: &Record) -> u64 { r.body["wins"].as_u64().unwrap_or(0) }

pub fn worth(r: &Record, now: i64) -> f32 {
    let n = |k: &str| r.body[k].as_f64().unwrap_or(0.0) as f32;
    let age = (now - r.body["last_ok"].as_i64().unwrap_or(r.at)).max(0) as f32 / 86_400_000.0;
    4.0 * (n("wins") + 1.0) / (n("wins") + n("losses") + 2.0 * n("corrections") + 2.0) + n("wins").min(8.0) / 8.0 + 0.5f32.powf(age / 30.0)
}

pub fn rank(v: &mut [Record], app: &str) {
    let now = now_ms();
    let fit = |r: &Record| r.score * (6.0 + worth(r, now) + if !app.is_empty() && r.app.eq_ignore_ascii_case(app) { 2.0 } else { 0.0 });
    v.sort_by(|a, b| fit(b).total_cmp(&fit(a)));
}

pub fn retired(r: &Record) -> bool { r.body["state"] == "retired" }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden_and_plain_words_are_not() {
        for (a, b) in [("token is ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4", "token is [hidden]"), ("my password is hunter2", "my password is [hidden]"), ("API_KEY=abc run it", "[hidden] run it"), ("la contraseña es Gato9!", "la contraseña es [hidden]"),
            ("reset the password page", "reset the password page"), ("paste with Ctrl+Shift+V", "paste with Ctrl+Shift+V"), ("move /home/user/2024-01-report-final-v2.pdf", "move /home/user/2024-01-report-final-v2.pdf")] {
            assert_eq!(redact(a), b);
        }
    }

    #[tokio::test]
    async fn a_note_with_the_same_title_replaces_the_old_one_and_keeps_its_versions() {
        let s = Store::ram();
        let a = s.note("lesson", "kitty paste", "kitty", "use Ctrl+V", false).await.unwrap();
        let b = s.note("lesson", "Kitty paste!", "Kitty", "use Ctrl+Shift+V", false).await.unwrap();
        assert_eq!(a, b);
        let r = s.get(a).await.unwrap();
        assert_eq!((r.text.as_str(), &r.body["version"], &r.body["before"]), ("use Ctrl+Shift+V", &json!(2), &json!(["use Ctrl+V"])));
        assert!(s.note("preference", "login", "", "my password is hunter2", true).await.is_err());
        s.forget(&[a]).await.unwrap();
        assert!(s.get(a).await.is_err());
    }

    #[test]
    fn memories_are_ranked_by_match_then_app_and_outcome() {
        let r = |title: &str, score: f32, app: &str, body: Value| Record { title: title.into(), score, app: app.into(), at: now_ms(), body, ..Default::default() };
        let order = |mut v: Vec<Record>| { rank(&mut v, "kitty"); v.into_iter().map(|r| r.title).collect::<Vec<_>>().join(" ") };
        assert_eq!(order(vec![r("failed", 2.0, "", json!({"wins":0,"losses":1})), r("new", 2.0, "", json!({})), r("proven", 2.0, "", json!({"wins":5})), r("here", 2.0, "kitty", json!({"wins":5}))]), "here proven new failed");
        assert_eq!(order(vec![r("popular", 2.0, "kitty", json!({"wins":50})), r("meant", 4.0, "", json!({}))]), "meant popular");
    }
}
