use crate::{Dome, Lupa, link::News, home::size, look::*, pages::{RED, card, scrolled}, view::{faint, line}};
use dome_remote::{files, net, rights::Right};
use iroh::endpoint::Connection;
use rune::{Color, DragItem, DragOperations, DropFeedback, El, PromisedFile, TextEdit, Tx, el, row, text_input};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, sync::mpsc::{Sender, channel}};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry { pub name: String, pub kind: String }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Folder { pub path: String, pub total: usize, pub items: Vec<Entry> }

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State { #[default] Going, Done, Failed(String) }

#[derive(Clone, Debug, Default)]
pub struct Copy { pub id: u64, pub up: bool, pub whole: bool, pub kept: u64, pub drag: Option<Sender<Option<String>>>, pub path: String, pub folder: String, pub at: u64, pub size: u64, pub waits: bool, pub state: State }

#[derive(Default)]
pub struct Files { pub now: Option<Folder>, pub found: Option<Vec<String>>, pub query: TextEdit, pub picked: Option<String>, pub name: Option<TextEdit>, pub sure: Option<(u64, String)>, pub undo: Option<u64>, pub said: String, pub copies: Vec<Copy>, path: String, want: u64, find: u64, plan: u64, done: u64, back: u64, last: u64 }

pub fn above(path: &str) -> Option<String> { Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()) }
pub fn inside(path: &str, name: &str) -> String { Path::new(path).join(name).to_string_lossy().into_owned() }
fn name(path: &str) -> &str { path.rsplit('/').next().unwrap_or(path) }

fn plain(why: &str) -> String {
    match why {
        w if w.contains("Protected") => "Dome keeps that private.".into(),
        w if w.contains("FileNotFound") => "That is no longer there.".into(),
        w if w.contains("AccessDenied") || w.contains("PermissionDenied") => "You have no access to that.".into(),
        w => w.to_string(),
    }
}

fn downloads() -> PathBuf { std::env::home_dir().unwrap_or_default().join("Downloads") }

pub async fn copy(at: Connection, c: Value, tell: UnboundedSender<Value>) {
    let id = c["id"].clone();
    let (path, folder) = (c["path"].as_str().unwrap_or("").to_string(), c["folder"].as_str().unwrap_or("").to_string());
    let step = |now: Option<(u64, u64)>| { let _ = tell.send(match now { Some((n, size)) => json!({"copied": {"id": id, "at": n, "size": size}}), None => json!({"copied": {"id": id, "waits": true}}) }); };
    let direct = || net::direct(&at);
    let done = if c["whole"] == true { files::copy_folder(&at, c["up"] == true, &path, &folder, direct, step).await } else { files::copy(&at, c["up"] == true, &path, &folder, direct, step).await.map(|_| 0) };
    if at.close_reason().is_some() { return }
    let _ = tell.send(match done { Ok(kept) => json!({"copied": {"id": id, "done": true, "kept": kept}}), Err(e) => json!({"copied": {"id": id, "error": e.to_string()}}) });
}

impl Files {
    pub fn fresh(&self) -> bool { self.now.is_none() && self.want == 0 }
    pub fn demo(&mut self) {
        let e = |name: &str, kind: &str| Entry { name: name.into(), kind: kind.into() };
        self.now = Some(Folder { path: "/home/user/Documents".into(), total: 6, items: vec![e("Invoices", "folder"), e("Photos", "folder"), e("budget.ods", "file"), e("letter.pdf", "file"), e("notes.txt", "file"), e("plan.md", "file")] });
        self.picked = Some("letter.pdf".into());
        self.undo = Some(3);
        self.copies = vec![Copy { id: 1, path: "/home/user/film.mkv".into(), at: 3 << 30, size: 8 << 30, ..Default::default() }, Copy { id: 2, up: true, path: "/tmp/scan.pdf".into(), state: State::Done, ..Default::default() }];
    }
}

impl Lupa {
    pub fn look_files(&mut self) {
        let path = if self.files.path.is_empty() { "~".into() } else { self.files.path.clone() };
        self.files.want = self.call("files", json!({"path": path}));
    }

    pub fn go_to(&mut self, path: String) {
        let f = &mut self.files;
        (f.path, f.picked, f.name, f.sure, f.found, f.said) = (path, None, None, None, None, String::new());
        f.query = TextEdit::default();
        self.look_files();
    }

    pub fn find_files(&mut self) {
        let q = self.files.query.text.trim().to_string();
        if q.is_empty() { self.files.found = None } else { self.files.find = self.call("find", json!({"query": q})) }
    }

    fn change_file(&mut self, args: Value) { self.files.said.clear(); self.files.plan = self.call("change", args); }

    fn apply(&mut self, plan: u64, risky: bool) { self.files.sure = None; self.files.done = self.call("apply", json!({"plan": plan, "risky": risky})); }

    fn dragged(&self, from: &str, name: &str, whole: bool) -> Option<DragItem> {
        let (tell, wake, path, own) = (self.tell.clone(), self.wake.clone()?, from.to_string(), name.to_string());
        let write = move |dest: &Path| landed(dest, &own, |apart| {
            let (drag, done) = channel();
            let gone = || std::io::Error::other("the connection ended");
            tell.send(News::Drag(Copy { whole, path, folder: apart.to_string_lossy().into(), drag: Some(drag), ..Default::default() })).map_err(|_| gone())?;
            wake();
            match done.recv().map_err(|_| gone())? { None => Ok(()), Some(why) => Err(std::io::Error::other(why)) }
        });
        let file = PromisedFile::new(name, write);
        Some(DragItem::new().promised_file(if whole { file.mime(PromisedFile::FOLDER_MIME) } else { file }))
    }

    pub fn give_file(&mut self, path: PathBuf, folder: String) {
        let whole = path.is_dir();
        self.copy_file(Copy { up: true, whole, path: path.to_string_lossy().into(), folder, ..Default::default() });
    }

    pub fn copy_file(&mut self, c: Copy) {
        self.files.last += 1;
        self.files.copies.insert(0, Copy { id: self.files.last, ..c });
        self.send_copy(self.files.last);
    }

    fn send_copy(&mut self, id: u64) {
        let Some(c) = self.files.copies.iter_mut().find(|c| c.id == id) else { return };
        c.state = State::Going;
        let v = json!({"copy": {"id": id, "up": c.up, "whole": c.whole, "path": c.path, "folder": c.folder}});
        self.say(v);
    }

    pub fn go_on(&mut self) { for id in self.files.copies.iter().filter(|c| c.state == State::Going).map(|c| c.id).collect::<Vec<_>>() { self.send_copy(id) } }

    pub fn told_copy(&mut self, v: &Value) {
        let mut landed = false;
        if let Some(c) = self.files.copies.iter_mut().find(|c| c.id == v["id"]) {
            c.waits = v["waits"] == true;
            if let Some(at) = v["at"].as_u64() { c.at = at }
            if let Some(size) = v["size"].as_u64() { c.size = size }
            if v["done"] == true { c.state = State::Done; c.kept = v["kept"].as_u64().unwrap_or(0); landed = c.up; if let Some(d) = c.drag.take() { let _ = d.send(None); } }
            if let Some(e) = v["error"].as_str() { c.state = State::Failed(plain(e)); if let Some(d) = c.drag.take() { let _ = d.send(Some(plain(e))); } }
        }
        if landed { self.look_files() }
    }

    pub fn told_files(&mut self, n: u64, a: &Value) -> bool {
        let f = &mut self.files;
        let (ok, why) = (&a["ok"], a["error"].as_str().map(plain));
        if n == 0 { return false }
        if n == f.want {
            match serde_json::from_value::<Folder>(ok.clone()) { Ok(l) => { f.path = l.path.clone(); f.now = Some(l) } Err(_) => f.said = why.unwrap_or_default() }
        } else if n == f.find {
            f.found = Some(ok["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect());
        } else if n == f.plan {
            let Some(id) = ok["plan"].as_u64() else { f.said = why.unwrap_or_default(); return true };
            if ok["items"] == 0 { f.said = ok["why"][0]["why"].as_str().map_or("Nothing was changed.".into(), plain) }
            else if ok["risk"] == "risky" { f.sure = Some((id, format!("This is outside your home folder ({}).", ok["first"][0]["from"].as_str().unwrap_or("")))) }
            else { self.apply(id, false) }
        } else if n == f.done {
            match why.or_else(|| ok["why"][0]["why"].as_str().map(plain)) { Some(w) => f.said = w, None => { f.undo = ok["undo"].as_u64().filter(|u| *u > 0); f.picked = None; f.name = None } }
            self.look_files();
        } else if n == f.back {
            f.said = why.unwrap_or_default();
            self.look_files();
        } else { return false }
        true
    }
}

fn entry(s: &Dome, k: &Look, path: &str, e: &Entry) -> El {
    let (whole, on) = (inside(path, &e.name), s.files.picked.as_ref() == Some(&e.name));
    let folder = e.kind == "folder";
    let mut r = row().key(format!("file-{}", e.name)).w_full().min_h(40.0).gap(GAP).center_y().flex_wrap()
        .child(words(e.name.as_str(), BODY, k.on).truncate().grow(1.0).min_w(120.0)).drag_out({ let (from, name) = (whole.clone(), e.name.clone()); move |s: &Dome| s.dragged(&from, &name, folder) });
    let pick = e.name.clone();
    if !on {
        if folder { let to = whole.clone(); r = r.child(quiet(&format!("open-{}", e.name), "Open", k.on, k).on_press(move |s: &mut Dome| s.go_to(to.clone()))) }
        return r.child(quiet(&format!("pick-{}", e.name), "More", k.on, k).on_press(move |s: &mut Dome| { s.files.picked = Some(pick.clone()); s.files.name = None }));
    }
    let change = s.rights.has(Right::ChangeFiles);
    if let Some(t) = &s.files.name {
        let keep = move |s: &mut Dome| { let to = s.files.name.as_ref().map_or(String::new(), |t| t.text.trim().to_string()); s.change_file(json!({"do": "rename", "path": whole.clone(), "name": to})) };
        let press = keep.clone();
        return row().key(format!("file-{}", e.name)).w_full().min_h(40.0).gap(GAP).center_y()
            .child(row().h(32.0).px(PAD).radius(PAD).fill(k.on.alpha(0.10)).center_y().grow(1.0).min_w(0.0).child(text_input(t, SMALL).key("new-name").label("New name").color(k.on).grow(1.0).min_w(0.0).on_edit(|s: &mut Dome| s.files.name.get_or_insert_default()).on_submit(move |s: &mut Dome, _: &mut Tx| keep(s))))
            .child(quiet("keep-name", "Rename", k.on, k).on_press(press))
            .child(quiet("no-name", "Cancel", k.on, k).on_press(|s: &mut Dome| s.files.name = None));
    }
    { let from = whole.clone(); r = r.child(quiet("copy-here", "Copy to this computer", k.on, k).on_press(move |s: &mut Dome| { s.files.picked = None; s.copy_file(Copy { whole: folder, path: from.clone(), folder: downloads().to_string_lossy().into(), ..Default::default() }) })) }
    if change {
        r = r.child(quiet("rename", "Rename", k.on, k).on_press(move |s: &mut Dome| s.files.name = Some(naming(&pick))))
            .child(quiet("trash", "Move to trash", k.on, k).on_press(move |s: &mut Dome| s.change_file(json!({"do": "trash", "path": whole.clone()}))));
    }
    r.child(quiet("close-file", "Close", k.on, k).on_press(|s: &mut Dome| s.files.picked = None))
}

fn copying(c: &Copy, k: &Look) -> El {
    let to = if c.up { "to the other computer" } else if Path::new(&c.folder) == downloads() { "to Downloads" } else { "to where you dropped it" };
    let note = match &c.state { State::Going if c.waits => "Waits until both computers reach each other directly".into(), State::Going if c.size > 0 => format!("{} of {}, {to}", size(c.at as f64), size(c.size as f64)), State::Going => format!("{}, {to}", size(c.at as f64)), State::Done if c.kept > 0 => format!("Copied {to}. Already there and left alone: {}.", c.kept), State::Done => format!("Copied {to}"), State::Failed(w) => w.clone() };
    let id = c.id;
    let end = match c.state { State::Failed(_) => Some(quiet(&format!("again-{id}"), "Try again", k.on, k).on_press(move |s: &mut Dome| s.send_copy(id))), State::Done => Some(quiet(&format!("clear-{id}"), "Clear", k.on, k).on_press(move |s: &mut Dome| s.files.copies.retain(|c| c.id != id))), State::Going => None };
    line(name(&c.path), &note, k, end).key(format!("copy-{id}"))
}

pub fn files(s: &Dome, k: &Look) -> El {
    let f = &s.files;
    let Some(l) = &f.now else { return scrolled("files", vec![words(if f.said.is_empty() { "Looking" } else { f.said.as_str() }, BODY, k.ink).wrap()]) };
    let mut top = row().w_full().gap(GAP).center_y().child(words(l.path.as_str(), TITLE, k.ink).truncate().grow(1.0).min_w(0.0));
    if let Some(id) = f.undo { top = top.child(quiet("undo", "Undo", k.ink, k).on_press(move |s: &mut Dome| { s.files.undo = None; s.files.back = s.call("undo", json!({"id": id})) })) }
    if let Some(up) = above(&l.path) { top = top.child(quiet("up", "Up", k.ink, k).on_press(move |s: &mut Dome| s.go_to(up.clone()))) }
    let mut all = vec![top];
    if !f.said.is_empty() { all.push(words(f.said.as_str(), SMALL, k.ink).wrap()) }
    if let Some((id, why)) = &f.sure {
        let id = *id;
        all.push(card("sure", k).child(line("Change it anyway?", why, k, Some(row().gap(GAP).child(quiet("sure-no", "Cancel", k.on, k).on_press(|s: &mut Dome| s.files.sure = None)).child(button("sure-yes", "Change it", Color::srgb(RED), Color::WHITE, k).on_press(move |s: &mut Dome| s.apply(id, true)))))));
    }
    if !f.copies.is_empty() { all.push(f.copies.iter().take(8).fold(card("copies", k), |c, one| c.child(copying(one, k)))) }
    let find = row().w_full().h(32.0).px(PAD).radius(PAD).fill(k.on.alpha(0.10)).center_y()
        .child(text_input(&f.query, SMALL).key("find-file").label("Find a file").placeholder("Find a file by name", k.on.alpha(0.72)).color(k.on).grow(1.0).min_w(0.0).on_edit(|s: &mut Dome| &mut s.files.query).on_submit(|s: &mut Dome, _: &mut Tx| s.find_files()));
    let mut list = card("list", k).gap(0.0).child(find).child(el().h(GAP));
    if let Some(found) = &f.found {
        for p in found { let (to, one) = (above(p).unwrap_or_default(), name(p).to_string()); list = list.child(line(name(p), p, k, Some(quiet(&format!("show-{p}"), "Show", k.on, k).on_press(move |s: &mut Dome| { s.go_to(to.clone()); s.files.picked = Some(one.clone()) }))).key(format!("found-{p}"))) }
        if found.is_empty() { list = list.child(faint("Nothing found.", k)) }
    } else {
        for e in &l.items { list = list.child(entry(s, k, &l.path, e)) }
        if l.items.is_empty() { list = list.child(faint("This folder is empty.", k)) }
        if l.total > l.items.len() { list = list.child(faint(format!("{} more are here. Search to find them.", l.total - l.items.len()), k)) }
    }
    if s.rights.has(Right::ChangeFiles) { list = list.child(faint("Drop files here to copy them into this folder.", k).pt(GAP)) }
    all.push(list);
    let page = scrolled("files", all);
    if !s.rights.has(Right::ChangeFiles) { return page }
    page.on_drop_files(|s: &mut Dome, paths, _| { let Some(to) = s.files.now.as_ref().map(|l| l.path.clone()) else { return }; for p in paths { s.give_file(p.into(), to.clone()) } })
        .drop_feedback(|_: &Dome, _| DropFeedback::copy().accepts(DragOperations::COPY | DragOperations::MOVE))
}

fn landed(dest: &Path, name: &str, copy: impl FnOnce(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let apart = dest.with_file_name(format!(".{}.dome-drag", dome_remote::keys::word().map_err(std::io::Error::other)?));
    std::fs::create_dir(&apart)?;
    let done = copy(&apart).and_then(|_| std::fs::rename(apart.join(name), dest));
    let _ = std::fs::remove_dir_all(&apart);
    done
}

fn naming(name: &str) -> TextEdit {
    let mut t = TextEdit::new(name);
    t.set_selection(0, name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len()));
    t.focused = true;
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_is_typed_over_the_old_one_but_not_its_ending() {
        for (name, end) in [("beta.txt", 4), ("work", 4), (".bashrc", 7), ("a.tar.gz", 5)] {
            let t = naming(name);
            assert_eq!((t.focused, t.anchor, t.focus), (true, 0, end), "{name}");
        }
    }

    #[test]
    fn a_dragged_file_lands_where_it_was_dropped_or_not_at_all() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Lupa::default();
        let dest = d.path().join("a (2).txt");
        let (drag, done) = channel();
        let to = dest.clone();
        let t = std::thread::spawn(move || landed(&to, "a.txt", |apart| { drag.send(apart.to_path_buf()).unwrap(); std::thread::sleep(std::time::Duration::from_millis(50)); Ok(()) }));
        std::fs::write(done.recv().unwrap().join("a.txt"), "x").unwrap();
        t.join().unwrap().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"x");
        assert!(landed(&d.path().join("b"), "b", |_| Err(std::io::Error::other("no"))).is_err());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "nothing is left behind");
        let (drag, done) = channel();
        s.hear(News::Drag(Copy { path: "/home/user/a".into(), drag: Some(drag), ..Default::default() }));
        s.told_copy(&json!({"id": 1, "error": "AccessDenied"}));
        assert_eq!(done.recv().unwrap().as_deref(), Some("You have no access to that."));
    }

    #[test]
    fn a_copy_cut_by_the_line_goes_on_and_a_failed_one_waits() {
        let mut s = Lupa::default();
        for n in ["a", "b"] { s.copy_file(Copy { path: format!("/home/user/{n}"), folder: "/tmp".into(), ..Default::default() }) }
        s.told_copy(&json!({"id": 1, "at": 500}));
        s.told_copy(&json!({"id": 1, "waits": true}));
        assert!(s.files.copies.iter().any(|c| c.id == 1 && c.waits && c.at == 500));
        s.told_copy(&json!({"id": 1, "at": 500}));
        assert!(!s.files.copies.iter().any(|c| c.waits));
        s.told_copy(&json!({"id": 2, "error": "b is already there"}));
        s.go_on();
        let by = |id| s.files.copies.iter().find(|c| c.id == id).unwrap();
        assert_eq!((by(1).at, by(1).state.clone()), (500, State::Going));
        assert_eq!(by(2).state, State::Failed("b is already there".into()));
    }

    #[test]
    fn a_risky_change_waits_for_a_yes_and_a_plain_one_does_not() {
        let mut s = Lupa::default();
        s.change_file(json!({"do": "trash", "path": "/etc/x"}));
        let n = s.files.plan;
        s.told_files(n, &json!({"ok": {"plan": 7, "items": 1, "risk": "risky"}}));
        assert_eq!((s.files.sure.as_ref().map(|r| r.0), s.files.done), (Some(7), 0));
        s.change_file(json!({"do": "trash", "path": "/home/user/x"}));
        let n = s.files.plan;
        s.told_files(n, &json!({"ok": {"plan": 8, "items": 1, "risk": "undoable"}}));
        assert!(s.files.done > n);
        let n = s.files.done;
        s.told_files(n, &json!({"ok": {"undo": 3, "done": 1, "left": 0, "failed": 0, "why": []}}));
        assert_eq!(s.files.undo, Some(3));
    }
}
