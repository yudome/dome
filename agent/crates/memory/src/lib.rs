use anyhow::{Result, bail};
use std::{fs, path::{Path, PathBuf}, sync::Mutex, time::{SystemTime, UNIX_EPOCH}};
use tantivy::{Index, IndexReader, IndexWriter, TantivyDocument, Term, collector::TopDocs, doc,
    query::QueryParser, schema::*};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub id: String, pub title: String, pub kind: String, pub app: String,
    pub tags: String, pub uses: u32, pub wins: u32, pub updated: u64, pub body: String,
}

impl Memory {
    pub fn new(kind: &str, title: &str, app: &str, body: &str) -> Self {
        Self { kind: kind.into(), title: title.into(), app: app.into(), body: body.into(), ..Default::default() }
    }
    pub fn trusted(&self) -> bool { self.kind != "skill" || self.wins >= 2 }
    fn to_md(&self) -> String {
        format!("---\ntitle: {}\nkind: {}\napp: {}\ntags: {}\nuses: {}\nwins: {}\nupdated: {}\n---\n{}\n",
            self.title, self.kind, self.app, self.tags, self.uses, self.wins, self.updated, self.body.trim())
    }
    fn parse(id: &str, s: &str) -> Option<Self> {
        let (head, body) = s.strip_prefix("---\n")?.split_once("\n---\n")?;
        let mut m = Memory { id: id.into(), body: body.trim().into(), ..Default::default() };
        for (k, v) in head.lines().filter_map(|l| l.split_once(": ").or(l.split_once(':'))) {
            let v = v.trim().to_string();
            match k {
                "title" => m.title = v, "kind" => m.kind = v, "app" => m.app = v, "tags" => m.tags = v,
                "uses" => m.uses = v.parse().ok()?, "wins" => m.wins = v.parse().ok()?,
                "updated" => m.updated = v.parse().ok()?, _ => {}
            }
        }
        Some(m)
    }
}

pub struct Store { dir: PathBuf, index: Index, reader: IndexReader, writer: Mutex<IndexWriter>, f: [Field; 4] }

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

fn slug(s: &str) -> String {
    let s: String = s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).take(8).collect::<Vec<_>>().join("-")
}

pub fn looks_secret(s: &str) -> bool {
    let l = s.to_lowercase();
    ["password", "passwd", "api_key", "apikey", "secret", "token:", "bearer "].iter().any(|w| l.contains(w))
        || s.split_whitespace().any(|w| w.len() >= 24 && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c))
            && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic()))
}

impl Store {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?; }
        let mut sb = Schema::builder();
        let f = [sb.add_text_field("id", STRING | STORED), sb.add_text_field("text", TEXT),
            sb.add_text_field("app", STRING), sb.add_text_field("kind", STRING)];
        let index = Index::create_in_ram(sb.build());
        let writer = index.writer(15_000_000)?;
        let reader = index.reader()?;
        let s = Store { dir, index, reader, writer: Mutex::new(writer), f };
        for e in fs::read_dir(&s.dir)?.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "md") {
                let id = p.file_stem().unwrap().to_string_lossy().to_string();
                if let Some(m) = Memory::parse(&id, &fs::read_to_string(&p)?) { s.add_doc(&m, false)? }
            }
        }
        s.commit()?;
        Ok(s)
    }

    pub fn dir(&self) -> &Path { &self.dir }

    fn add_doc(&self, m: &Memory, replace: bool) -> Result<()> {
        let [id, text, app, kind] = self.f;
        let w = self.writer.lock().unwrap();
        if replace { w.delete_term(Term::from_field_text(id, &m.id)); }
        w.add_document(doc!(id => m.id.clone(), text => format!("{} {} {} {}", m.title, m.app, m.tags, m.body),
            app => m.app.to_lowercase(), kind => m.kind.clone()))?;
        Ok(())
    }

    fn commit(&self) -> Result<()> { self.writer.lock().unwrap().commit()?; self.reader.reload()?; Ok(()) }

    pub fn get(&self, id: &str) -> Option<Memory> {
        Memory::parse(id, &fs::read_to_string(self.dir.join(format!("{id}.md"))).ok()?)
    }

    fn save_file(&self, m: &Memory) -> Result<()> {
        let p = self.dir.join(format!("{}.md", m.id));
        fs::write(&p, m.to_md())?;
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?; }
        Ok(())
    }

    pub fn write(&self, mut m: Memory) -> Result<String> {
        if looks_secret(&m.title) || looks_secret(&m.body) { bail!("refused: looks like a secret") }
        let same = self.search(&m.title, Some(&m.app), 3).into_iter()
            .find(|o| o.kind == m.kind && o.app.eq_ignore_ascii_case(&m.app) && slug(&o.title) == slug(&m.title));
        match same {
            Some(o) => { m.id = o.id; m.uses = o.uses; m.wins = o.wins; }
            None => {
                let base = slug(&format!("{} {}", m.kind, m.title));
                m.id = base.clone();
                let mut n = 2;
                while self.dir.join(format!("{}.md", m.id)).exists() { m.id = format!("{base}-{n}"); n += 1; }
            }
        }
        m.updated = now();
        self.save_file(&m)?;
        self.add_doc(&m, true)?;
        self.commit()?;
        Ok(m.id)
    }

    pub fn search(&self, q: &str, app: Option<&str>, k: usize) -> Vec<Memory> {
        if k == 0 { return vec![] }
        let [id, text, appf, _] = self.f;
        let clean: String = q.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
        let mut qs = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(a) = app.filter(|a| !a.is_empty()) { qs = format!("{qs} app:\"{}\"^2", a.to_lowercase()) }
        if qs.trim().is_empty() { return vec![] }
        let mut p = QueryParser::for_index(&self.index, vec![text]);
        p.set_conjunction_by_default();
        let parse = |p: &QueryParser| p.parse_query_lenient(&qs).0;
        let s = self.reader.searcher();
        let mut hits = s.search(&parse(&p), &TopDocs::with_limit(k).order_by_score()).unwrap_or_default();
        if hits.is_empty() {
            p = QueryParser::for_index(&self.index, vec![text, appf]);
            hits = s.search(&parse(&p), &TopDocs::with_limit(k).order_by_score()).unwrap_or_default();
        }
        hits.into_iter().filter_map(|(_, a)| {
            let d: TantivyDocument = s.doc(a).ok()?;
            self.get(d.get_first(id)?.as_str()?)
        }).collect()
    }

    pub fn record(&self, id: &str, ok: bool) -> Result<()> {
        let Some(mut m) = self.get(id) else { bail!("no memory {id}") };
        m.uses += 1;
        m.wins += ok as u32;
        if m.uses >= 4 && m.wins == 0 { return self.remove(id) }
        self.save_file(&m)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        fs::remove_file(self.dir.join(format!("{id}.md")))?;
        self.writer.lock().unwrap().delete_term(Term::from_field_text(self.f[0], id));
        self.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_search_dedupe_reopen() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let a = s.write(Memory::new("lesson", "kitty paste", "kitty", "paste with Ctrl+Shift+V, not Ctrl+V")).unwrap();
        s.write(Memory::new("skill", "move pdfs", "thunar", "select *.pdf, drag to Documents/PDFs")).unwrap();
        let b = s.write(Memory::new("lesson", "Kitty paste!", "kitty", "use Ctrl+Shift+V")).unwrap();
        assert_eq!(a, b, "same title updates instead of copying");
        assert_eq!(s.get(&a).unwrap().body, "use Ctrl+Shift+V");
        assert_eq!(s.search("how do I paste", Some("kitty"), 3)[0].id, a);
        assert_eq!(s.search("pdfs documents", None, 3)[0].kind, "skill");
        drop(s);
        let s = Store::open(d.path()).unwrap();
        assert_eq!(s.search("paste", None, 5).len(), 1, "index rebuilt from files");
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(d.path()).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(fs::metadata(d.path().join(format!("{a}.md"))).unwrap().permissions().mode() & 0o777, 0o600); }
    }

    #[test]
    fn record_trust_and_drop() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let id = s.write(Memory::new("skill", "open screenshot", "", "find newest in Pictures/Screenshots")).unwrap();
        assert!(!s.get(&id).unwrap().trusted());
        s.record(&id, true).unwrap(); s.record(&id, true).unwrap();
        assert!(s.search("screenshot", None, 0).is_empty());
        let hit = &s.search("screenshot", None, 1)[0];
        assert!(hit.trusted());
        assert_eq!((hit.uses, hit.wins), (2, 2));
        let bad = s.write(Memory::new("skill", "broken thing", "", "never works")).unwrap();
        for _ in 0..4 { let _ = s.record(&bad, false); }
        assert!(s.get(&bad).is_none() && s.search("broken", None, 3).is_empty());
    }

    #[test]
    fn refuses_secrets() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        assert!(s.write(Memory::new("preference", "github", "", "token is ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4")).is_err());
        assert!(s.write(Memory::new("preference", "login", "", "my password is hunter2")).is_err());
        assert!(!looks_secret("paste with Ctrl+Shift+V"));
    }
}
