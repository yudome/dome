use anyhow::{Context, Result};
use dome_core::{Element, Rect};
use futures::{StreamExt, future::join_all, stream::FuturesUnordered};
use std::time::Duration;
use tokio::sync::OnceCell;
use zbus::{Connection, zvariant::OwnedObjectPath};

const MOST: usize = 1500;
const WAIT: Duration = Duration::from_millis(400);
const TICKED: [u32; 5] = [7, 8, 44, 45, 62];
const PRESSED: [u32; 4] = [11, 35, 40, 43];
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const OBJECT: &str = "org.a11y.atspi.Accessible";
type Target = (String, OwnedObjectPath);

#[derive(Clone, Debug, PartialEq)]
pub struct Node { pub role: u32, pub name: String, pub at: Rect, pub checked: bool, pub enabled: bool }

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
    let (role, name, at, kids) = tokio::join!(
        call::<_, u32>(c, &t.0, t.1.as_str(), OBJECT, "GetRole", &()), name(c, &t),
        call::<_, ((i32, i32, i32, i32),)>(c, &t.0, t.1.as_str(), "org.a11y.atspi.Component", "GetExtents", &1u32),
        call::<_, Vec<Target>>(c, &t.0, t.1.as_str(), OBJECT, "GetChildren", &()));
    let node = role.ok().zip(at.ok()).filter(|(_, a)| a.0.2 > 0 && a.0.3 > 0).map(|(role, ((x, y, w, h),))| Node { role, name, at: Rect { x, y, w, h }, checked: has(4) || has(20), enabled: has(8) || has(24) });
    Ok((node, kids.unwrap_or_default()))
}

fn middle(r: &Rect) -> (i32, i32) { (r.x + r.w / 2, r.y + r.h / 2) }
fn holds(r: &Rect, (x, y): (i32, i32)) -> bool { x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h }

fn fits(els: &[Element], nodes: &[Node]) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let (mut good, mut bad) = (0, 0);
    for n in nodes.iter().filter(|n| plain(&n.name).len() > 2 && n.at.w < 400 && n.at.h < 80) {
        let seen: Vec<&Element> = els.iter().filter(|e| plain(&e.label) == plain(&n.name)).collect();
        if seen.is_empty() || nodes.iter().filter(|m| m.name == n.name && m.at != n.at).count() > 0 { continue }
        if seen.iter().any(|e| { let ((a, b), (c, d)) = (middle(&e.at), middle(&n.at)); (b - d).abs() <= 4 && (holds(&n.at, (a, b)) && (a - c).abs() <= n.at.w / 2) }) { good += 1 } else { bad += 1 }
    }
    good >= 3 && good >= bad * 9
}

pub fn enrich(els: &mut [Element], nodes: &[Node]) -> bool {
    if !fits(els, nodes) { return false }
    for e in els {
        let Some(n) = nodes.iter().filter(|n| holds(&n.at, middle(&e.at)) && n.at.w <= e.at.w * 12 && n.at.h <= e.at.h * 3).min_by_key(|n| n.at.w * n.at.h) else { continue };
        if e.kind == "checkbox" && n.role == 43 { (e.kind, e.label) = ("icon".into(), n.name.clone()) }
        else if e.kind == "checkbox" && TICKED.contains(&n.role) { e.label = if n.checked { "on" } else { "off" }.into() }
        else if !n.enabled && (TICKED.contains(&n.role) || PRESSED.contains(&n.role)) { e.kind = "greyed".into() }
        else if e.kind == "icon" && e.label.is_empty() && !n.name.is_empty() { e.label = n.name.clone() }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(kind: &str, label: &str, x: i32, y: i32, w: i32, h: i32) -> Element { Element { id: 1, kind: kind.into(), label: label.into(), at: Rect { x, y, w, h }, sure: 1.0, changed: false } }
    fn node(role: u32, name: &str, x: i32, y: i32, w: i32, h: i32) -> Node { Node { role, name: name.into(), at: Rect { x, y, w, h }, checked: role == 44, enabled: true } }

    #[test]
    fn a_tree_is_used_only_where_it_fits_the_picture() {
        let seen = || vec![el("text", "File", 4, 2, 32, 24), el("text", "Edit", 47, 2, 34, 24), el("text", "View", 100, 2, 42, 24), el("icon", "", 10, 40, 24, 24), el("checkbox", "off", 10, 80, 16, 16), el("btn", "Undo", 60, 40, 50, 24), el("checkbox", "on", 200, 44, 16, 16)];
        let tree = |dx: i32, dy: i32| vec![node(33, "File", dx, dy, 42, 27), node(33, "Edit", 42 + dx, dy, 43, 27), node(33, "View", 95 + dx, dy, 50, 27), node(43, "Refresh", 5 + dx, 35 + dy, 34, 34), node(43, "Save", 192 + dx, 35 + dy, 70, 34), Node { enabled: false, ..node(43, "Undo", 55 + dx, 35 + dy, 60, 34) }, node(44, "Ask for password", 8 + dx, 78 + dy, 150, 20)];
        let mut els = seen();
        assert!(enrich(&mut els, &tree(0, 0)));
        assert_eq!((els[3].label.as_str(), els[4].label.as_str()), ("Refresh", "on"));
        assert_eq!((els[5].kind.as_str(), els[5].label.as_str()), ("greyed", "Undo"));
        assert_eq!((els[6].kind.as_str(), els[6].label.as_str()), ("icon", "Save"), "a button is no tick box");
        let mut els = seen();
        assert!(!enrich(&mut els, &tree(-20, -14)), "a tree that is off is left out");
        assert_eq!(els, seen());
    }
}
