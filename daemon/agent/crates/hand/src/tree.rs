use anyhow::{Context, Result};
use dome_core::{Element, Rect};
use futures::{StreamExt, future::join_all, stream::FuturesUnordered};
use std::time::Duration;
use tokio::sync::OnceCell;
use zbus::{Connection, zvariant::OwnedObjectPath};

const MOST: usize = 1500;
const WAIT: Duration = Duration::from_millis(900);
const CHECKED: [u32; 6] = [7, 8, 44, 45, 62, 130];
const BUTTONS: [u32; 5] = [35, 43, 88, 129, 37];
const TEXTS: [u32; 8] = [29, 39, 61, 73, 81, 83, 116, 32];
const PASSWORD: u32 = 40;
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const OBJECT: &str = "org.a11y.atspi.Accessible";
type Target = (String, OwnedObjectPath);

#[derive(Clone, Debug, PartialEq)]
pub struct Node { pub role: u32, pub name: String, pub text: String, pub at: Rect, pub checked: bool, pub enabled: bool }

#[derive(Default)]
pub struct Tree(OnceCell<Connection>);

async fn call<B: serde::Serialize + zbus::zvariant::DynamicType + Sync, R: for<'d> zbus::zvariant::DynamicDeserialize<'d>>(c: &Connection, to: &str, path: &str, face: &str, name: &str, body: &B) -> Result<R> {
    let ask = zbus::proxy::Builder::<zbus::Proxy>::new(c).destination(to)?.path(path)?.interface(face)?.cache_properties(zbus::proxy::CacheProperties::No).build().await?;
    let reply = ask.call_with_flags(name, zbus::proxy::MethodFlags::NoAutoStart.into(), body).await?;
    reply.context("no answer")
}

impl Tree {
    async fn bus(&self) -> Result<&Connection> {
        self.0.get_or_try_init(|| async {
            let address: String = call(&Connection::session().await?, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus", "GetAddress", &()).await?;
            anyhow::Ok(zbus::connection::Builder::address(address.as_str())?.build().await?)
        }).await
    }

    pub async fn read(&self, pid: u32, title: &str) -> Vec<Node> {
        tokio::time::timeout(WAIT, self.walk(pid, title)).await.ok().and_then(Result::ok).unwrap_or_default()
    }

    async fn walk(&self, pid: u32, title: &str) -> Result<Vec<Node>> {
        let c = self.bus().await?;
        let apps: Vec<Target> = call(c, "org.a11y.atspi.Registry", ROOT, OBJECT, "GetChildren", &()).await?;
        let pids = join_all(apps.iter().map(|a| call::<_, u32>(c, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetConnectionUnixProcessID", &a.0))).await;
        let app = apps.iter().zip(pids).find(|(_, p)| p.as_ref().is_ok_and(|p| *p == pid)).context("the app has no tree")?.0;
        let frames: Vec<Target> = call(c, &app.0, app.1.as_str(), OBJECT, "GetChildren", &()).await?;
        let names = join_all(frames.iter().map(|f| name(c, f))).await;
        let frame = frames.iter().zip(&names).find(|(_, n)| *n == title).or_else(|| frames.iter().zip(&names).next().filter(|_| frames.len() == 1)).context("no such window")?.0;
        let (mut out, mut left, mut asked) = (vec![], FuturesUnordered::from_iter([visit(c, frame.clone())]), 1);
        while let Some(found) = left.next().await {
            let Ok((node, kids)) = found else { continue };
            out.extend(node);
            for k in kids { if asked < MOST { asked += 1; left.push(visit(c, k)) } }
        }
        Ok(out)
    }
}

async fn name(c: &Connection, t: &Target) -> String {
    call::<_, zbus::zvariant::OwnedValue>(c, &t.0, t.1.as_str(), "org.freedesktop.DBus.Properties", "Get", &(OBJECT, "Name")).await.ok().and_then(|v| String::try_from(v).ok()).unwrap_or_default()
}

async fn visit(c: &Connection, t: Target) -> Result<(Option<Node>, Vec<Target>)> {
    let states: Vec<u32> = call(c, &t.0, t.1.as_str(), OBJECT, "GetState", &()).await?;
    let has = |bit: u32| states.first().is_some_and(|s| s & (1 << bit) != 0);
    if !has(25) { return Ok((None, vec![])) }
    let role: u32 = call(c, &t.0, t.1.as_str(), OBJECT, "GetRole", &()).await?;
    if role == PASSWORD { return Ok((None, vec![])) }
    let (name, at, kids) = tokio::join!(
        name(c, &t),
        call::<_, ((i32, i32, i32, i32),)>(c, &t.0, t.1.as_str(), "org.a11y.atspi.Component", "GetExtents", &1u32),
        call::<_, Vec<Target>>(c, &t.0, t.1.as_str(), OBJECT, "GetChildren", &()));
    let text = if role == 79 || role == 61 {
        call::<_, String>(c, &t.0, t.1.as_str(), "org.a11y.atspi.Text", "GetText", &(0i32, -1i32)).await.unwrap_or_default()
    } else { String::new() };
    let node = at.ok().filter(|a| a.0.2 > 0 && a.0.3 > 0).map(|((x, y, w, h),)| Node { role, name, text, at: Rect { x, y, w, h }, checked: has(4) || has(20), enabled: has(8) || has(24) });
    Ok((node, kids.unwrap_or_default()))
}

fn middle(r: &Rect) -> (i32, i32) { (r.x + r.w / 2, r.y + r.h / 2) }
fn holds(r: &Rect, (x, y): (i32, i32)) -> bool { x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h }
fn intersect(a: &Rect, b: &Rect) -> i32 {
    let (x1, y1) = (a.x.max(b.x), a.y.max(b.y));
    let (x2, y2) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    ((x2 - x1).max(0) * (y2 - y1).max(0) as i32).max(0)
}
fn overlap(a: &Rect, b: &Rect) -> f32 {
    let i = intersect(a, b) as f32;
    let m = (a.w * a.h).min(b.w * b.h) as f32;
    if m > 0.0 { i / m } else { 0.0 }
}

fn kind_of(n: &Node) -> Option<&'static str> {
    if n.role == PASSWORD || n.at.w <= 0 || n.at.h <= 0 { return None }
    if CHECKED.contains(&n.role) { return Some("checkbox") }
    if BUTTONS.contains(&n.role) { return Some(if n.enabled { "btn" } else { "greyed" }) }
    if n.role == 11 { return Some("dropdown") }
    if n.role == 79 || n.role == 60 { return Some(if n.enabled { "field" } else { "greyed" }) }
    if n.role == 26 || n.role == 27 { return Some("icon") }
    if TEXTS.contains(&n.role) { return Some("text") }
    None
}

fn exact(n: &Node) -> &str {
    if !n.name.trim().is_empty() { &n.name } else { &n.text }
}

fn match_score(e: &Element, n: &Node, k: &str) -> Option<f32> {
    let over = overlap(&e.at, &n.at);
    let contains = holds(&n.at, middle(&e.at)) || holds(&e.at, middle(&n.at));
    if over < 0.25 && !contains { return None }
    let mut s = over.max(if contains { 0.45 } else { 0.0 });
    let want = if k == "checkbox" { "" } else { exact(n).trim() };
    if !want.is_empty() && want.eq_ignore_ascii_case(e.label.trim()) { s += 0.4 }
    if k != "text" { s += 0.1 }
    if n.role == 27 || n.role == 26 { s += 0.05 }
    Some(s)
}

pub fn enrich(els: &mut Vec<Element>, nodes: &[Node]) -> bool {
    let mut candidates: Vec<(usize, &Node, &'static str)> = nodes.iter().enumerate().filter_map(|(i, n)| kind_of(n).map(|k| (i, n, k))).collect();
    candidates.sort_by_key(|(_, n, k)| (*k == "text", n.at.w * n.at.h));
    let mut taken = vec![false; candidates.len()];
    let mut matched = false;
    for e in els.iter_mut() {
        if e.kind == "area" { continue }
        let mut best: Option<(usize, f32)> = None;
        for (ci, (_, n, k)) in candidates.iter().enumerate() {
            if taken[ci] { continue }
            if let Some(s) = match_score(e, n, k) {
                if best.is_none_or(|(_, b)| s > b) { best = Some((ci, s)) }
            }
        }
        let Some((ci, _)) = best else { continue };
        taken[ci] = true;
        matched = true;
        let (_, n, k) = candidates[ci];
        let (kind, label) = match k {
            "checkbox" => ("checkbox".to_string(), if n.checked { "on" } else { "off" }.into()),
            "btn" | "greyed" => (k.to_string(), if exact(n).trim().is_empty() { e.label.clone() } else { exact(n).to_string() }),
            "icon" => ("icon".to_string(), if exact(n).trim().is_empty() { e.label.clone() } else { exact(n).to_string() }),
            "field" => ("field".to_string(), if !n.text.trim().is_empty() { n.text.trim().to_string() } else if e.label.is_empty() && !n.name.trim().is_empty() { n.name.trim().to_string() } else { e.label.clone() }),
            "dropdown" => ("dropdown".to_string(), if exact(n).trim().is_empty() { e.label.clone() } else { exact(n).to_string() }),
            _ => ("text".to_string(), if exact(n).trim().is_empty() { e.label.clone() } else { exact(n).to_string() }),
        };
        (e.kind, e.label, e.at, e.sure) = (kind, label, n.at, 1.0);
    }
    for (ci, (_, n, k)) in candidates.iter().enumerate() {
        if taken[ci] { continue }
        if *k == "text" { continue }
        if n.at.w < 4 || n.at.h < 4 { continue }
        if els.iter().any(|e| overlap(&e.at, &n.at) >= 0.2 || holds(&n.at, middle(&e.at)) || holds(&e.at, middle(&n.at))) { continue }
        if *k == "icon" && exact(n).trim().is_empty() { continue }
        let (kind, label) = match *k {
            "checkbox" => ("checkbox", if n.checked { "on" } else { "off" }),
            _ => (*k, exact(n).trim()),
        };
        if label.is_empty() && *k != "icon" && *k != "checkbox" { continue }
        let id = els.iter().map(|e| e.id).max().unwrap_or(0).saturating_add(1);
        els.push(Element { id, kind: kind.into(), label: label.into(), at: n.at, sure: 1.0, changed: false });
        matched = true;
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(kind: &str, label: &str, x: i32, y: i32, w: i32, h: i32) -> Element { Element { id: 1, kind: kind.into(), label: label.into(), at: Rect { x, y, w, h }, sure: 1.0, changed: false } }
    fn node(role: u32, name: &str, x: i32, y: i32, w: i32, h: i32) -> Node { Node { role, name: name.into(), text: String::new(), at: Rect { x, y, w, h }, checked: role == 44, enabled: true } }

    #[test]
    fn a_tree_and_ocr_are_combined_item_by_item() {
        let mut els = vec![
            el("text", "F1le", 4, 2, 32, 24), el("text", "Edit", 47, 2, 34, 24), el("text", "Vlew", 100, 2, 42, 24),
            el("icon", "", 10, 40, 24, 24), el("checkbox", "off", 10, 80, 16, 16), el("btn", "Undo", 60, 40, 50, 24), el("text", "OCR only", 300, 300, 50, 16),
        ];
        let tree = vec![
            node(29, "File", 4, 2, 32, 27), node(29, "Edit", 47, 2, 34, 27), node(29, "View", 100, 2, 42, 27),
            node(26, "Refresh", 5, 35, 34, 34), node(43, "Save", 192, 35, 70, 34), Node { enabled: false, ..node(43, "Undo", 55, 35, 60, 34) },
            Node { checked: false, ..node(130, "Ask for password", 8, 78, 150, 20) }, node(43, "Extra", 500, 500, 60, 24), node(40, "secret", 0, 0, 100, 30),
        ];
        assert!(enrich(&mut els, &tree));
        assert_eq!((els[0].label.as_str(), els[0].kind.as_str()), ("File", "text"));
        assert_eq!((els[2].label.as_str(), els[2].kind.as_str()), ("View", "text"));
        assert_eq!((els[3].label.as_str(), els[3].kind.as_str()), ("Refresh", "icon"));
        assert_eq!((els[4].kind.as_str(), els[4].label.as_str()), ("checkbox", "off"));
        assert_eq!((els[5].kind.as_str(), els[5].label.as_str()), ("greyed", "Undo"));
        assert!(els.iter().any(|e| e.kind == "btn" && e.label == "Extra" && e.id > 0), "a missed control is added");
        assert!(els.iter().any(|e| e.kind == "text" && e.label == "OCR only"), "OCR stays where the tree has nothing");
        assert!(!els.iter().any(|e| e.label.contains("secret")), "password fields are never read");
    }

    #[test]
    fn one_mismatched_item_does_not_drop_the_rest_of_the_tree() {
        let mut els = vec![el("text", "Hello", 20, 20, 40, 16), el("btn", "Apply", 100, 300, 60, 24)];
        let tree = vec![node(29, "Hello", 20, 20, 40, 16), node(43, "Save", 100, 300, 60, 24)];
        assert!(enrich(&mut els, &tree));
        assert_eq!((els[0].label.as_str(), els[1].label.as_str(), els[1].kind.as_str()), ("Hello", "Save", "btn"));
    }

    #[test]
    fn disabled_checks_and_switches_come_from_the_tree() {
        let mut els = vec![el("icon", "", 10, 10, 38, 20), el("text", "x", 10, 60, 20, 16)];
        let tree = vec![Node { checked: true, ..node(130, "Compact", 10, 10, 38, 20) }, Node { enabled: false, ..node(43, "Reset", 50, 50, 80, 32) }];
        assert!(enrich(&mut els, &tree));
        assert_eq!((els[0].kind.as_str(), els[0].label.as_str()), ("checkbox", "on"));
        assert!(els.iter().any(|e| e.kind == "greyed" && e.label == "Reset"));
    }
}
