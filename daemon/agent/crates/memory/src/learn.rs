use crate::{Find, Record, Store, now_ms, redact, slug, tongue, worth};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const TRUST: u32 = 2;
const CLEAR: f32 = 0.9;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step { pub tool: String, pub args: Value }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Body {
    pub steps: Vec<Step>, pub says: Vec<String>, pub seen: Vec<Vec<String>>, pub cwd: String,
    pub wins: u32, pub losses: u32, pub row: u32, pub corrections: u32, pub state: String, pub version: u32,
    pub last_ok: i64, pub last_bad: i64, pub from: Vec<u64>, pub pinned: bool, pub why: String,
}

#[derive(Clone, Debug)]
pub struct Known { pub id: u64, pub record: Record, pub body: Body, pub slots: Vec<String>, pub said: Option<String> }

impl Known {
    pub fn trusted(&self) -> bool {
        self.said.is_none() && self.body.wins >= TRUST && self.body.state != "retired" && (self.slots.is_empty() || self.body.seen.contains(&self.slots) || self.body.seen.len() >= TRUST as usize)
    }
    pub fn steps(&self) -> Vec<Step> { self.body.steps.iter().map(|s| Step { tool: s.tool.clone(), args: fill(&s.args, &self.slots) }).collect() }
}

pub fn clear(v: &[Known]) -> bool {
    let [a, b, ..] = v else { return true };
    let now = now_ms();
    a.body.pinned != b.body.pinned || a.trusted() != b.trusted() || worth(&a.record, now) - worth(&b.record, now) >= CLEAR
}

fn hour(k: &Known, now: i64) -> f32 {
    let apart = (now - k.body.last_ok).rem_euclid(86_400_000) as f32 / 86_400_000.0;
    0.1 * (1.0 - 2.0 * apart.min(1.0 - apart))
}

const POLITE: &[&str] = &["please", "por favor", "can you", "could you", "would you", "puedes", "podrías", "hey", "lupa", "again", "otra vez", "de nuevo", "now", "ahora"];

pub fn words(text: &str) -> Vec<String> { typed(text).iter().map(|w| w.to_lowercase()).collect() }

fn typed(text: &str) -> Vec<String> {
    let mut t = text.split_whitespace().map(|w| w.trim_matches(|c: char| ",.!?¡¿;:\"'“”".contains(c))).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    loop {
        let n = t.len();
        for p in POLITE {
            if let Some(r) = t.get(..p.len()).filter(|h| h.to_lowercase() == *p).map(|_| &t[p.len()..]).filter(|r| r.is_empty() || r.starts_with(' ')) { t = r.trim().into() }
            if let Some(r) = t.len().checked_sub(p.len()).and_then(|i| t.get(i..).filter(|h| h.to_lowercase() == *p).map(|_| &t[..i])).filter(|r| r.is_empty() || r.ends_with(' ')) { t = r.trim().into() }
        }
        if t.len() == n { break }
    }
    t.split(' ').filter(|w| !w.is_empty()).map(String::from).collect()
}

fn spans(text: &str, word: &str) -> Vec<(usize, usize)> {
    let low = text.to_lowercase();
    if low.len() != text.len() { return vec![] }
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    low.match_indices(word).filter(|(i, w)| edge(low[..*i].chars().next_back()) && edge(low[i + w.len()..].chars().next())).map(|(i, w)| (i, i + w.len())).collect()
}

const FIXED: &[&str] = &["do", "action", "exact", "preview"];

fn each(v: &Value, f: &mut dyn FnMut(&str) -> String) -> Value {
    match v {
        Value::String(s) => f(s).into(),
        Value::Array(a) => a.iter().map(|x| each(x, f)).collect(),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), if FIXED.contains(&k.as_str()) { x.clone() } else { each(x, f) })).collect()),
        v => v.clone(),
    }
}

pub fn fill(v: &Value, slots: &[String]) -> Value {
    each(v, &mut |s| slots.iter().enumerate().fold(s.to_string(), |s, (i, w)| s.replace(&format!("{{{i}}}"), w)))
}

fn unsaid(text: &str, steps: &[Step]) -> bool {
    let said = split(text);
    steps.iter().filter(|s| s.tool == "files").flat_map(|s| s.args["paths"].as_array().into_iter().flatten()).filter_map(Value::as_str).any(|p| {
        let name = p.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if name.contains(['*', '?', '$', '~']) { return false }
        let stem = match name.rsplit_once('.') { Some((s, _)) if !s.is_empty() => s, _ => name };
        !split(stem).iter().all(|w| said.contains(w))
    })
}

const PLAIN: &[&str] = &["move", "copy", "put", "take", "send", "the", "a", "an", "my", "all", "every", "any", "of", "from", "in", "into", "to", "on", "and", "folder", "file", "files",
    "mueve", "copia", "pon", "manda", "pasa", "el", "la", "los", "las", "mi", "mis", "todos", "todas", "todo", "toda", "de", "del", "desde", "en", "a", "al", "y", "carpeta", "archivo", "archivos"];
const MANY: &[&str] = &["all", "every", "files", "todos", "todas", "archivos"];

fn same(said: &str, w: &str) -> bool { said.strip_prefix(w).is_some_and(|r| ["", "s", "es"].contains(&r)) }

fn widen(text: &str, steps: &[Step]) -> Option<Vec<Step>> {
    let said = split(text);
    let into = |s: &Step, k: &str| s.args[k].as_str().map(|t| t.trim_end_matches('/').to_string());
    let made = |s: &Step| into(s, "to").or_else(|| s.args["paths"][0].as_str().map(|t| t.trim_end_matches('/').into()));
    let (mut out, mut known, mut many): (Vec<Step>, Vec<String>, bool) = (vec![], vec![], said.iter().any(|w| MANY.contains(&w.as_str())));
    for s in steps {
        let mut s = s.clone();
        if s.tool == "files" && s.args["do"] == "folder" && steps.iter().any(|m| ["move", "copy"].iter().any(|d| m.args["do"] == *d) && into(m, "to") == made(&s)) { continue }
        if s.tool == "files" {
            let mut to = into(&s, "to")?;
            if !["move", "copy"].contains(&s.args["do"].as_str()?) { return None }
            let mut paths: Vec<String> = vec![];
            for p in s.args["paths"].as_array()? {
                let (dir, name) = p.as_str()?.rsplit_once('/')?;
                let (stem, ext) = name.rsplit_once('.')?;
                if let Some((dir, last)) = to.rsplit_once('/') && last.contains('.') { if last != name { return None } to = dir.into() }
                let (head, low) = (split(stem).into_iter().next()?, ext.to_lowercase());
                if name.contains(['*', '?', '[']) || !said.iter().any(|w| same(w, &low)) { return None }
                let named = name.to_lowercase().starts_with(&head) && said.iter().any(|w| same(w, &head));
                many |= said.iter().any(|w| (same(w, &low) && *w != low) || named && same(w, &head) && *w != head);
                let wide = format!("{dir}/{}*.{ext}", if named { name.get(..head.len())? } else { "" });
                known.extend(split(dir));
                known.push(low);
                if named { known.push(head) }
                if !paths.contains(&wide) { paths.push(wide) }
            }
            known.extend(split(&to));
            s.args["paths"] = json!(paths);
            s.args["to"] = json!(to);
        }
        if out.last() != Some(&s) { out.push(s) }
    }
    (many && said.iter().all(|w| PLAIN.contains(&w.as_str()) || known.iter().any(|k| same(w, k)))).then_some(out)
}

fn split(s: &str) -> Vec<String> { s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect() }

pub struct Shape { pub say: String, pub steps: Vec<Step>, pub slots: Vec<String> }

pub fn shape(text: &str, steps: &[Step]) -> Option<Shape> {
    let ws = typed(text);
    if ws.is_empty() || ws.len() > 24 || steps.is_empty() || steps.len() > 8 { return None }
    if text.contains(['{', '}']) || steps.iter().any(|s| s.args.to_string().contains("{0}")) { return None }
    let (mut slots, mut say): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for w in &ws {
        let low = w.to_lowercase();
        if let Some(i) = slots.iter().position(|s| s.to_lowercase() == low) { say.push(format!("{{{i}}}")); continue }
        let (mut hit, mut other) = (false, false);
        if w.chars().count() > 1 && w.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
            for s in steps { each(&s.args, &mut |a| { for (l, r) in spans(a, &low) { hit = true; other |= a.contains('/') && a[l..r] != **w; } String::new() }); }
        }
        if hit && !other { say.push(format!("{{{}}}", slots.len())); slots.push(w.clone()) } else { say.push(low) }
    }
    if say.iter().all(|w| w.starts_with('{')) { return None }
    let steps = steps.iter().map(|s| Step { tool: s.tool.clone(), args: each(&s.args, &mut |a| {
        let mut a = a.to_string();
        for (i, w) in slots.iter().enumerate() { for (l, r) in spans(&a, &w.to_lowercase()).into_iter().rev() { a.replace_range(l..r, &format!("{{{i}}}")) } }
        a
    }) }).collect();
    Some(Shape { say: say.join(" "), steps, slots })
}

pub fn fit(say: &str, ws: &[String]) -> Option<Vec<String>> {
    let p: Vec<&str> = say.split(' ').collect();
    if p.len() != ws.len() { return None }
    let mut got: BTreeMap<usize, String> = BTreeMap::new();
    for (p, w) in p.iter().zip(ws) {
        match p.strip_prefix('{').and_then(|x| x.strip_suffix('}')).and_then(|x| x.parse().ok()) {
            Some(i) => {
                if !w.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) || w.contains("..") || tongue::STOP.contains(&w.to_lowercase().as_str()) { return None }
                if got.insert(i, w.clone()).is_some_and(|o| o.to_lowercase() != w.to_lowercase()) { return None }
            }
            None if *p == w.to_lowercase() => {}
            None => return None,
        }
    }
    Some(got.into_values().collect())
}

fn source(steps: &[Step], cwd: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in json!([steps, cwd]).to_string().bytes() { h = (h ^ b as u64).wrapping_mul(0x100000001b3) }
    format!("exp:{h:016x}")
}

fn read(r: Record, slots: Vec<String>) -> Option<Known> { Some(Known { id: r.id, body: serde_json::from_value(r.body.clone()).ok()?, record: r, slots, said: None }) }

impl Store {
    async fn experiences(&self, ws: &[String]) -> Result<Vec<Record>> {
        self.search(&ws.join(" "), Find { kinds: &["experience"], limit: 50, ..Default::default() }).await
    }

    async fn all(&self) -> Result<Vec<Record>> { self.list(Find { kinds: &["experience"], limit: 200, ..Default::default() }).await }

    pub async fn known(&self, text: &str, cwd: &str) -> Result<Vec<Known>> {
        let (ws, said) = (words(text), typed(text));
        if ws.is_empty() { return Ok(vec![]) }
        let here = |r: Record| read(r, vec![]).filter(|k| k.body.cwd == cwd && k.body.state != "retired");
        let mut v: Vec<Known> = self.experiences(&ws).await?.into_iter().filter_map(here).filter_map(|mut k| {
            k.slots = k.body.says.iter().find_map(|s| fit(s, &said))?;
            Some(k)
        }).collect();
        let open = |k: &Known| k.slots.len();
        let least = v.iter().map(open).min().unwrap_or(0);
        v.retain(|k| open(k) == least);
        if v.is_empty() && tongue::known(&ws) {
            v = self.all().await?.into_iter().filter_map(here).filter_map(|mut k| {
                let tried = [vec![vec![]], k.body.seen.clone()].concat();
                k.slots = tried.into_iter().find(|t| k.body.says.iter().any(|s| fill(&json!(s), t).as_str().is_some_and(|s| tongue::alike(&words(s), &ws))))?;
                k.said = Some(ws.join(" "));
                Some(k)
            }).collect();
        }
        let now = now_ms();
        let order = |k: &Known| worth(&k.record, now) + hour(k, now);
        v.sort_by(|a, b| (b.body.pinned, b.trusted()).cmp(&(a.body.pinned, a.trusted())).then(order(b).total_cmp(&order(a))));
        let mut seen: Vec<Vec<Step>> = vec![];
        v.retain(|k| { let s = k.steps(); let new = !seen.contains(&s); if new { seen.push(s) } new });
        Ok(v)
    }

    async fn put(&self, k: &Known) -> Result<u64> {
        let mut r = k.record.clone();
        r.at = now_ms();
        r.text = k.body.says.join("\n");
        r.body = serde_json::to_value(&k.body)?;
        self.add(r).await
    }

    pub async fn learn(&self, text: &str, steps: &[Step], cwd: &str, turn: u64) -> Result<Option<u64>> {
        let wide = if unsaid(text, steps) { let Some(w) = widen(text, steps) else { return Ok(None) }; Some(w) } else { None };
        let steps = wide.as_deref().unwrap_or(steps);
        let Some(sh) = shape(text, steps) else { return Ok(None) };
        if redact(text) != text || redact(&json!(steps).to_string()) != json!(steps).to_string() { return Ok(None) }
        let source = source(&sh.steps, cwd);
        let near = self.experiences(&words(text)).await?;
        for r in &near {
            if r.source == source { continue }
            let Some(mut k) = read(r.clone(), vec![]) else { continue };
            if k.body.cwd != cwd || !k.body.says.contains(&sh.say) || k.body.pinned { continue }
            k.body.says.retain(|s| *s != sh.say);
            k.body.corrections += 1;
            if k.body.says.is_empty() { k.body.says.push(sh.say.clone()); k.body.state = "retired".into() }
            self.put(&k).await?;
        }
        let same = self.all().await?.into_iter().find(|r| r.source == source);
        let mut k = match same.and_then(|r| read(r, vec![])) {
            Some(k) => k,
            None => Known { id: 0, slots: vec![], said: None, body: Body { steps: sh.steps.clone(), cwd: cwd.into(), version: 1, ..Default::default() },
                record: Record { kind: "experience".into(), title: words(text).join(" "), source, ..Default::default() } },
        };
        if !k.body.says.contains(&sh.say) { k.body.says.push(sh.say.clone()) }
        if wide.is_none() || k.body.wins + 1 < TRUST { win(&mut k.body, &sh.slots, turn) }
        Ok(Some(self.put(&k).await?))
    }

    pub async fn won(&self, k: &Known, turn: u64) -> Result<u64> {
        let mut now = self.again(k).await?;
        if let Some(say) = &k.said { now = self.link(now, say).await? }
        let s = now.slots.clone();
        win(&mut now.body, &s, turn);
        self.put(&now).await
    }

    pub async fn lost(&self, k: &Known, why: &str) -> Result<()> {
        let mut k = self.again(k).await?;
        k.body.losses += 1;
        k.body.row += 1;
        k.body.last_bad = now_ms();
        k.body.why = why.chars().take(200).collect();
        if k.body.row >= 2 && !k.body.pinned { k.body.state = "retired".into() }
        self.put(&k).await.map(|_| ())
    }

    pub async fn corrected(&self, id: u64) -> Result<()> {
        let Some(mut k) = read(self.get(id).await?, vec![]) else { return Ok(()) };
        k.body.corrections += 1;
        k.body.wins = 0;
        k.body.seen.clear();
        k.body.state = if k.body.corrections >= 2 && !k.body.pinned { "retired" } else { "trial" }.into();
        self.put(&k).await.map(|_| ())
    }

    pub async fn alias(&self, say: &str, means: &str, cwd: &str) -> Result<bool> {
        let v = self.known(means, cwd).await?;
        let say = words(say).join(" ");
        if say.is_empty() || !clear(&v) { return Ok(false) }
        let Some(k) = v.into_iter().next().filter(|k| k.said.is_none()) else { return Ok(false) };
        self.put(&self.link(k, &say).await?).await?;
        Ok(true)
    }

    async fn link(&self, mut k: Known, say: &str) -> Result<Known> {
        if !k.slots.is_empty() {
            let steps = k.steps();
            let cwd = k.body.cwd.clone();
            let source = source(&steps, &cwd);
            let old = self.all().await?.into_iter().find(|r| r.source == source).and_then(|r| read(r, vec![])).filter(|o| o.body.state != "retired");
            if let Some(mut o) = old { if !o.body.says.iter().any(|s| s == say) { o.body.says.push(say.into()) } return Ok(o) }
            k.body = Body { steps, cwd, version: 1, wins: k.body.wins, state: k.body.state, last_ok: k.body.last_ok, from: k.body.from, ..Default::default() };
            k.slots.clear();
            k.record = Record { kind: "experience".into(), title: say.into(), source, ..Default::default() };
        }
        if !k.body.says.iter().any(|s| s == say) { k.body.says.push(say.into()) }
        Ok(k)
    }

    async fn again(&self, k: &Known) -> Result<Known> { Ok(read(self.get(k.id).await?, k.slots.clone()).unwrap_or_else(|| k.clone())) }
}

fn win(b: &mut Body, slots: &[String], turn: u64) {
    b.wins += 1;
    b.row = 0;
    b.last_ok = now_ms();
    b.state = if b.wins >= TRUST { "trusted" } else { "trial" }.into();
    if !slots.is_empty() && !b.seen.iter().any(|s| s == slots) { b.seen.push(slots.to_vec()); if b.seen.len() > 20 { b.seen.remove(0); } }
    if turn != 0 && !b.from.contains(&turn) { b.from.push(turn); if b.from.len() > 20 { b.from.remove(0); } }
}

pub fn told(text: &str) -> Option<(String, String)> {
    let low = text.trim().to_lowercase();
    for (p, mid) in [("when i say ", ","), ("cuando diga ", ","), ("cuando digo ", ",")] {
        if let Some((a, b)) = low.strip_prefix(p).and_then(|r| r.split_once(mid)) {
            let clean = |s: &str| s.trim().trim_matches(|c: char| "\"'“”.".contains(c)).to_string();
            let b = clean(b);
            let b = ["i mean ", "do ", "quiero decir ", "haz "].iter().find_map(|x| b.strip_prefix(x)).unwrap_or(&b).to_string();
            if !clean(a).is_empty() && !b.is_empty() { return Some((clean(a), b)) }
        }
    }
    None
}

pub fn title_of(text: &str) -> String { slug(text).replace('-', " ") }

#[cfg(test)]
mod tests {
    use super::*;
    fn mv(what: &str, to: &str) -> Vec<Step> { vec![Step { tool: "files".into(), args: json!({"do":"move","paths":[format!("$DOWNLOAD/*{what}*")],"to":format!("$DOCUMENTS/{to}")}) }] }

    #[test]
    fn a_file_the_user_did_not_name_is_not_a_habit() {
        let step = |p: &str| [Step { tool: "files".into(), args: json!({"do":"move","paths":[p],"to":"~/Papers"}) }];
        for (t, p) in [("move the pdf files in downloads to papers", "$DOWNLOAD/p0.pdf"), ("put my invoice away", "/home/user/invoice-7.pdf")] { assert!(unsaid(t, &step(p)), "{p}") }
        for (t, p) in [("move the pdf files in downloads to papers", "$DOWNLOAD/*.pdf"), ("move report-may.pdf to papers", "~/report-may.pdf"), ("move the build folder", "~/x/build/"), ("move my downloads", "$DOWNLOAD")] { assert!(!unsaid(t, &step(p)), "{p}") }
    }

    #[tokio::test]
    async fn several_files_of_a_kind_become_a_pattern_that_waits_for_a_yes() {
        let step = |p: &[&str]| vec![Step { tool: "files".into(), args: json!({"do":"move","paths":p,"to":"$DOCUMENTS/Bills"}) }];
        let ask = "Move the invoice pdfs from Downloads to Documents/Bills";
        let wide = |t: &str, p: &[&str]| widen(t, &step(p)).map(|s| s[0].args["paths"].clone());
        assert_eq!(wide(ask, &["$DOWNLOAD/Invoice-jan.pdf", "$DOWNLOAD/Invoice-feb.pdf"]), Some(json!(["$DOWNLOAD/Invoice*.pdf"])));
        assert_eq!(wide("move all pdf files from downloads to bills", &["$DOWNLOAD/p0.pdf"]), Some(json!(["$DOWNLOAD/*.pdf"])));
        for t in ["move the invoice pdf to bills", "move the March invoice pdfs to bills", "move my invoices to bills", "move the invoice pdfs except January to bills"] { assert!(wide(t, &["$DOWNLOAD/invoice-mar.pdf"]).is_none(), "{t}") }
        assert!(widen("trash the invoice pdfs", &[Step { tool: "files".into(), args: json!({"do":"trash","paths":["$DOWNLOAD/invoice-1.pdf"]}) }]).is_none());
        let file = |d: &str, p: &str, to: &str| Step { tool: "files".into(), args: json!({"do":d,"paths":[p],"to":to}) };
        let folder = Step { tool: "files".into(), args: json!({"do":"folder","paths":["$DOCUMENTS/Bills"]}) };
        let exact = widen(ask, &[folder.clone(), file("move", "$DOWNLOAD/invoice-jan.pdf", "$DOCUMENTS/Bills/invoice-jan.pdf"), file("move", "$DOWNLOAD/invoice-feb.pdf", "$DOCUMENTS/Bills/")]).unwrap();
        assert_eq!(exact, [file("move", "$DOWNLOAD/invoice*.pdf", "$DOCUMENTS/Bills")], "the folder comes with the move and no file keeps another one's name");
        assert!(widen(ask, &[file("move", "$DOWNLOAD/invoice-jan.pdf", "$DOCUMENTS/Bills/first.pdf")]).is_none());
        let m = Store::ram();
        for (t, p) in [(1, "$DOWNLOAD/invoice-jan.pdf"), (2, "$DOWNLOAD/invoice-feb.pdf"), (3, "$DOWNLOAD/invoice-mar.pdf")] { m.learn(ask, &step(&[p]), "", t).await.unwrap().unwrap(); }
        let k = m.known(ask, "").await.unwrap().remove(0);
        assert!(!k.trusted() && k.steps()[0].args["paths"] == json!(["$DOWNLOAD/invoice*.pdf"]), "nobody has agreed to the pattern yet");
        m.won(&k, 4).await.unwrap();
        assert!(m.known(ask, "").await.unwrap()[0].trusted());
    }

    #[test]
    fn words_shared_with_the_action_become_slots() {
        let s = shape("Please move my invoices to taxes!", &mv("invoices", "taxes")).unwrap();
        assert_eq!((s.say.as_str(), s.slots.as_slice()), ("move my {0} to {1}", &["invoices".to_string(), "taxes".into()][..]));
        assert_eq!(s.steps[0].args["to"], "$DOCUMENTS/{1}");
        assert_eq!(fit(&s.say, &words("move my receipts to archive")), Some(vec!["receipts".into(), "archive".into()]));
        assert!(fit(&s.say, &words("move my receipts to archive tomorrow")).is_none());
        assert!(fit(&s.say, &words("move my ../.. to archive")).is_none());
        assert_eq!(fill(&s.steps[0].args, &["a".into(), "b".into()])["paths"][0], "$DOWNLOAD/*a*");
        assert!(fit(&s.say, &words("trash my invoices to taxes")).is_none(), "the verb never varies");
        assert!(shape("firefox", &[Step { tool: "open".into(), args: json!({"app":"firefox"}) }]).is_none());
    }

    #[tokio::test]
    async fn two_wins_make_it_trusted_and_new_values_need_their_own_proof() {
        let m = Store::ram();
        m.learn("move my invoices to taxes", &mv("invoices", "taxes"), "/h", 1).await.unwrap().unwrap();
        let k = m.known("move my invoices to taxes", "/h").await.unwrap().remove(0);
        assert!(!k.trusted() && k.steps() == mv("invoices", "taxes"));
        assert!(m.known("move my invoices to taxes", "/elsewhere").await.unwrap().is_empty());
        m.won(&k, 2).await.unwrap();
        assert!(m.known("move my invoices to taxes again", "/h").await.unwrap()[0].trusted());
        let other = m.known("move my receipts to archive", "/h").await.unwrap().remove(0);
        assert!(!other.trusted(), "values never tried still ask");
        m.won(&other, 3).await.unwrap();
        assert!(m.known("move my photos to trips", "/h").await.unwrap()[0].trusted());
        assert_eq!(m.known("move my photos to trips", "/h").await.unwrap()[0].body.from, [1, 2, 3]);
    }

    #[tokio::test]
    async fn another_way_to_say_it_joins_the_same_experience_and_a_changed_one_starts_over() {
        let m = Store::ram();
        let open = |a: &str| vec![Step { tool: "open".into(), args: json!({"app": a}) }];
        let a = m.learn("start the music", &open("spotify"), "", 1).await.unwrap().unwrap();
        let b = m.learn("pon la música", &open("spotify"), "", 2).await.unwrap().unwrap();
        assert_eq!(a, b);
        assert!(m.known("pon la música", "").await.unwrap()[0].trusted());
        m.learn("start the music", &open("rhythmbox"), "", 3).await.unwrap();
        let k = m.known("start the music", "").await.unwrap();
        assert_eq!((k.len(), k[0].trusted(), &k[0].steps()[0].args["app"]), (1, false, &json!("rhythmbox")));
        assert!(m.known("pon la música", "").await.unwrap()[0].trusted(), "the other phrase keeps its meaning");
        assert!(m.alias("tunes", "pon la música", "").await.unwrap());
        assert!(m.known("tunes", "").await.unwrap()[0].trusted());
        assert_eq!(told("When I say \"tunes\", play some music."), Some(("tunes".into(), "play some music".into())));
    }

    #[tokio::test]
    async fn failures_and_corrections_take_trust_away() {
        let m = Store::ram();
        let s = vec![Step { tool: "desktop".into(), args: json!({"action":"workspaces.focus","args":{"focus":4}}) }];
        for t in 1..3 { m.learn("show my mail", &s, "", t).await.unwrap(); }
        let k = m.known("show my mail", "").await.unwrap().remove(0);
        m.lost(&k, "TargetGone").await.unwrap();
        assert!(m.known("show my mail", "").await.unwrap()[0].trusted(), "one failure is not the end");
        m.lost(&k, "TargetGone").await.unwrap();
        assert!(m.known("show my mail", "").await.unwrap().is_empty());
        assert_eq!(m.get(k.id).await.unwrap().body["state"], "retired", "kept for review");
        let id = m.learn("hide it all", &s, "/x", 4).await.unwrap().unwrap();
        m.corrected(id).await.unwrap();
        assert!(!m.known("hide it all", "/x").await.unwrap()[0].trusted());
        assert!(m.learn("log in with token ghp_a1B2c3D4e5F6g7H8i9J0k1L2", &s, "", 5).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn paths_keep_their_spelling() {
        let m = Store::ram();
        let trash = |p: &str| vec![Step { tool: "files".into(), args: json!({"do":"trash","paths":[p]}) }];
        m.learn("Please trash Notes.txt in my documents folder", &trash("/home/user/Documents/Notes.txt"), "", 1).await.unwrap();
        let at = async |t: &str| m.known(t, "").await.unwrap().first().map(|k| k.steps()[0].args["paths"][0].as_str().unwrap().to_string());
        assert_eq!(at("trash Notes.txt in my documents folder").await.unwrap(), "/home/user/Documents/Notes.txt");
        assert_eq!(at("PLEASE trash Old.txt in my Documents folder").await.unwrap(), "/home/user/Documents/Old.txt");
        assert!(at("trash Notes.txt in my music folder").await.is_none());
    }

    fn invoices(paths: &str, to: &str) -> Vec<Step> { vec![Step { tool: "files".into(), args: json!({"do":"move","paths":[paths],"to":to}) }] }
    const DAY: i64 = 86_400_000;
    async fn habit(m: &Store, text: &str, to: &str, change: impl Fn(&mut Body)) -> u64 {
        let id = m.learn(text, &invoices("$DOWNLOAD/*.pdf", to), "", 0).await.unwrap().unwrap();
        let mut k = read(m.get(id).await.unwrap(), vec![]).unwrap();
        (k.body.wins, k.body.state) = (2, "trusted".into());
        k.body.says.push("tidy up the papers".into());
        change(&mut k.body);
        m.put(&k).await.unwrap()
    }

    #[tokio::test]
    async fn the_better_proven_habit_comes_first_and_a_close_call_is_not_decided() {
        type Change = fn(&mut Body);
        let cases: &[(&str, Change, Change, bool)] = &[
            ("used often", |b| b.wins = 9, |b| b.last_ok -= 60 * DAY, true),
            ("used lately", |_| {}, |b| b.last_ok -= 90 * DAY, false),
            ("used lately and more", |b| b.wins = 6, |b| b.last_ok -= 90 * DAY, true),
            ("never corrected", |_| {}, |b| b.corrections = 1, true),
            ("never failed", |b| b.wins = 4, |b| { b.wins = 4; b.losses = 3 }, true),
            ("pinned", |b| b.pinned = true, |b| b.wins = 9, true),
            ("trusted", |_| {}, |b| b.wins = 1, true),
            ("one win more", |b| b.wins = 3, |_| {}, false),
            ("a day newer", |_| {}, |b| b.last_ok -= DAY, false),
            ("both pinned", |b| { b.pinned = true; b.wins = 3 }, |b| b.pinned = true, false),
            ("only the hour of the day", |b| b.last_ok -= 3 * DAY, |b| b.last_ok -= 2 * DAY + DAY / 2, false),
        ];
        for (name, good, other, sure) in cases {
            for swap in [false, true] {
                let m = Store::ram();
                if swap { habit(&m, "file the papers", "/other", other).await; }
                let best = habit(&m, "store the papers", "/good", good).await;
                if !swap { habit(&m, "file the papers", "/other", other).await; }
                let v = m.known("tidy up the papers", "").await.unwrap();
                assert_eq!((v.len(), v[0].id, clear(&v)), (2, best, *sure), "{name}");
            }
        }
        let m = Store::ram();
        habit(&m, "store the papers", "/same", |_| {}).await;
        m.learn("file the papers", &invoices("$DOWNLOAD/*.pdf", "/same"), "/elsewhere", 0).await.unwrap();
        assert_eq!(m.known("tidy up the papers", "").await.unwrap().len(), 1, "what was learned in another folder stays there");
        habit(&m, "store the papers", "/x", |_| {}).await;
        habit(&m, "file the papers", "/y", |_| {}).await;
        assert!(!m.alias("desk", "tidy up the papers", "").await.unwrap(), "a name for one of several is not guessed");
    }

    #[tokio::test]
    async fn two_ways_to_the_same_steps_are_no_choice() {
        let m = Store::ram();
        m.learn("move alpha to beta", &mv("alpha", "beta"), "", 0).await.unwrap();
        let mut k = m.known("move alpha to beta", "").await.unwrap().remove(0);
        k.record = Record { kind: "experience".into(), source: "exp:other".into(), ..Default::default() };
        m.put(&k).await.unwrap();
        assert_eq!(m.known("move alpha to beta", "").await.unwrap().len(), 1);
    }

    #[test]
    fn a_word_that_turns_the_request_around_is_never_a_value() {
        for t in ["move no pdfs to bills", "move not pdfs to bills", "move except pdfs to bills", "move only pdfs to bills", "move invoice pdfs to nunca", "move SIN pdfs to bills"] { assert!(fit("move {0} pdfs to {1}", &words(t)).is_none(), "{t}") }
        assert!(fit("move {0} pdfs to {1}", &words("move invoice pdfs to bills")).is_some());
    }

    #[tokio::test]
    async fn the_other_language_finds_it_asks_once_and_then_knows_it() {
        let (en, es) = ("move the invoice pdfs from downloads to bills", "mueve los pdf de facturas de descargas a bills");
        for (first, second, file) in [(en, es, "$DOWNLOAD/invoice*.pdf"), (es, en, "$DOWNLOAD/facturas*.pdf")] {
            let m = Store::ram();
            for t in 1..3 { m.learn(first, &invoices(file, "$DOCUMENTS/Bills"), "", t).await.unwrap().unwrap(); }
            assert!(m.known(first, "").await.unwrap()[0].trusted());
            assert!(m.known(second, "/elsewhere").await.unwrap().is_empty());
            let k = m.known(second, "").await.unwrap().remove(0);
            assert_eq!((k.trusted(), k.steps()), (false, invoices(file, "$DOCUMENTS/Bills")), "{second}");
            assert!(!m.known(second, "").await.unwrap()[0].trusted(), "looking is not a yes");
            let id = m.won(&k, 3).await.unwrap();
            let k = m.known(second, "").await.unwrap().remove(0);
            assert_eq!((k.id, k.trusted(), k.steps()), (id, true, invoices(file, "$DOCUMENTS/Bills")));
            assert!(m.known(first, "").await.unwrap()[0].trusted());
            m.corrected(id).await.unwrap();
            assert!(!m.known(second, "").await.unwrap()[0].trusted(), "a correction reaches the new phrase");
        }
    }

    #[tokio::test]
    async fn a_second_phrase_for_the_same_steps_keeps_the_first() {
        let m = Store::ram();
        for t in 1..3 { m.learn("move the invoice pdfs to bills", &invoices("$DOWNLOAD/invoice*.pdf", "$DOCUMENTS/Bills"), "", t).await.unwrap(); }
        for a in ["paperwork", "papeleo"] { assert!(m.alias(a, "move the invoice pdfs to bills", "").await.unwrap()) }
        for a in ["paperwork", "papeleo"] { assert!(m.known(a, "").await.unwrap()[0].trusted(), "{a}") }
    }
}
