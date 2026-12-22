use dome_core::{Ctx, Element, Event, Out, Rect, Result, State, Tool, View, register};
use crate::ids::{find, short};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{collections::HashMap, sync::Mutex, time::Duration};

type Seen = (String, HashMap<String, (String, View)>);
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

#[derive(Deserialize, JsonSchema)]
pub struct Observe { window: Option<String> }

impl Tool for Observe {
    const NAME: &'static str = "observe";
    const DESC: &'static str = "Look at a window by name or id (default focused): elements with id, kind, label, middle x,y and size wxh inside the window. Ids stay with their element. A * marks what changed since the last look, a ? an unsure reading. A field is an empty wide control, most often for text; an area is a panel, scroll it by its id. No label otherwise means unreadable: say so.";
    fn say(&self) -> String { "look".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let win = match self.window.as_ref().filter(|w| !w.is_empty()) { Some(w) => Some(find(&cx, w).await?), None => None };
        let old = seen(win.as_deref()).filter(|(task, _)| *task == cx.task).map(|o| o.1);
        let v = take(&cx, win.as_deref()).await?;
        let head = format!("win {} {} {:?} {}x{} frame {}", short(&v.win.id), v.win.class, v.win.title, v.win.at.w, v.win.at.h, v.frame);
        let same = old.is_some_and(|o| o.win.id == v.win.id && plain(&o.els) == plain(&v.els)) && !v.els.iter().any(|e| e.changed);
        let others = others(&cx, &v.win.id).await;
        Ok(format!("{head}{}{others}\n{}", if same { ", no change" } else { "" }, list(&v)).into())
    }
}
register!(Observe);

async fn others(cx: &Ctx, shown: &str) -> String {
    let all = match cx.screen() { Ok(s) => s.windows().await.unwrap_or_default(), Err(_) => vec![] };
    all.iter().filter(|w| w.id != shown).take(12).map(|w| format!("\nother window {} {} {:?}", short(&w.id), w.class, w.title.chars().take(80).collect::<String>())).collect()
}

pub fn known(win: &str) -> Option<View> { seen(Some(win)).map(|(_, v)| v) }

fn plain(els: &[Element]) -> Vec<(u32, &str, Rect)> { els.iter().map(|e| (e.id, e.label.as_str(), e.at)).collect() }

fn seen(win: Option<&str>) -> Option<(String, View)> {
    let g = SEEN.lock().unwrap();
    let (cur, map) = g.as_ref()?;
    map.get(win.unwrap_or(cur)).cloned()
}

pub fn row(e: &Element) -> String {
    format!("{}{} {} {:?}{} {},{} {}x{}", e.id, if e.changed { "*" } else { "" }, e.kind, e.label, if e.sure < 0.5 && !e.label.is_empty() { "?" } else { "" }, e.at.center().0, e.at.center().1, e.at.w, e.at.h)
}

pub fn list(v: &View) -> String { v.els.iter().map(row).collect::<Vec<_>>().join("\n") }

pub fn has(label: &str, text: &str) -> bool { label.to_lowercase().contains(&text.to_lowercase()) }

pub async fn take(cx: &Ctx, win: Option<&str>) -> Result<View> {
    cx.emit(Event::State { s: State::Looking });
    let v = cx.screen()?.look(win).await?;
    let mut g = SEEN.lock().unwrap();
    let (cur, map) = g.get_or_insert_with(Default::default);
    *cur = v.win.id.clone();
    map.insert(v.win.id.clone(), (cx.task.clone(), v.clone()));
    Ok(v)
}

fn idle(cx: &Ctx) -> bool {
    let log = cx.log.lock().unwrap();
    let last: Vec<_> = log.acts.iter().rev().filter(|a| !a.reads).take(3).collect();
    last.len() == 3 && last.iter().all(|a| a.out.ends_with(SAME))
}

pub async fn window(cx: &Ctx, w: Option<String>) -> Result<String> {
    if idle(cx) { anyhow::bail!("nothing was done: the last 3 actions changed nothing, so this may be the wrong window or the wrong way. Open:{}", others(cx, "").await) }
    if let Some(w) = w.filter(|w| !w.is_empty()) {
        let id = find(cx, &w).await?;
        if seen(Some(&id)).is_none_or(|(task, _)| task != cx.task) { let _ = take(cx, Some(&id)).await; }
        return Ok(id)
    }
    if let Some(id) = SEEN.lock().unwrap().as_ref().and_then(|(cur, map)| map.get(cur).filter(|(task, _)| *task == cx.task).map(|_| cur.clone())) { return Ok(id) }
    anyhow::bail!("nothing was done: give window, one of these.{}", others(cx, "").await)
}

pub async fn bounds(cx: &Ctx, win: &str) -> Result<Rect> {
    match seen(Some(win)) { Some((_, v)) => Ok(v.win.at), None => Ok(take(cx, Some(win)).await?.win.at) }
}

pub async fn fresh(cx: &Ctx, win: &str, id: u32) -> Result<Rect> {
    let known = seen(Some(win)).and_then(|(_, v)| v.els.into_iter().find(|e| e.id == id)).ok_or_else(|| anyhow::anyhow!("no element {id}; look again"))?;
    let v = take(cx, Some(win)).await?;
    match v.els.iter().find(|e| e.id == id) {
        Some(e) => Ok(e.at),
        None => anyhow::bail!("{id} {:?} is not there any more, nothing was done. Now:\n{}", known.label, list(&v)),
    }
}

pub const SAME: &str = "Nothing changed in the window";

pub async fn after(cx: &Ctx, win: &str) -> (String, Option<Rect>) {
    let Some((_, old)) = seen(Some(win)) else { return ("sent. Look to see the result".into(), None) };
    for wait in [120, 250, 500] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let Ok(v) = take(cx, Some(win)).await else { return ("sent. The window is gone or cannot be seen now".into(), Some(old.win.at)) };
        if !v.changed && v.win.title == old.win.title { continue }
        let now: Vec<String> = v.els.iter().filter(|e| e.changed || !old.els.iter().any(|o| o.id == e.id)).map(row).collect();
        let gone: Vec<String> = old.els.iter().filter(|o| !v.els.iter().any(|e| e.id == o.id)).map(|o| format!("{} {:?}", o.id, o.label)).collect();
        let title = if v.win.title == old.win.title { String::new() } else { format!(" Title {:?}.", v.win.title) };
        let part = |name: &str, v: &[String], sep: &str| if v.is_empty() { String::new() } else { format!("\n{name}{}", v.join(sep)) };
        return (format!("sent. The window changed.{title}{}{}", part("", &now, "\n"), part("gone: ", &gone, ", ")), Some(v.win.at));
    }
    (format!("sent. {SAME}"), Some(old.win.at))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testing::*;
    use dome_core::*;
    use futures::future::BoxFuture;
    use serde_json::{Value, json};
    use std::sync::Arc;

    pub struct Fake { win: String, frame: Mutex<u64>, looks: Mutex<Vec<Vec<Element>>>, last: Mutex<Option<Vec<Element>>>, acts: Mutex<Vec<Value>>, deaf: std::sync::atomic::AtomicBool }
    impl dome_core::Screen for Fake {
        fn find<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Window>> { Box::pin(async move { anyhow::ensure!(name == "thunar", "TargetGone"); Ok(Window { id: self.win.clone(), ..Default::default() }) }) }
        fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>> { Box::pin(async { Ok(vec![Window { id: self.win.clone(), ..Default::default() }, Window { id: "0x9".into(), class: "foot".into(), title: "Shell".into(), ..Default::default() }]) }) }
        fn look<'a>(&'a self, _: Option<&'a str>) -> BoxFuture<'a, Result<View>> {
            let mut l = self.looks.lock().unwrap();
            let els = if l.len() > 1 { l.remove(0) } else { l[0].clone() };
            let changed = self.last.lock().unwrap().replace(els.clone()).is_some_and(|o| o != els) || !self.deaf.load(std::sync::atomic::Ordering::Relaxed) && self.acts.lock().unwrap().last().is_some_and(|a| a["do"] == "text" || a["paste"].is_string());
            let mut n = self.frame.lock().unwrap(); *n += 1;
            let v = View { frame: *n, els, changed, win: Window { id: self.win.clone(), class: "thunar".into(), title: "Home".into(), at: Rect { x: 500, y: 0, w: 90, h: 60 }, focused: true } };
            Box::pin(async { Ok(v) })
        }
    }
    impl Input for Fake {
        fn send<'a>(&'a self, _: &'a Ctx, _: &'a str, s: Value) -> BoxFuture<'a, Result<()>> { self.acts.lock().unwrap().push(s[0].clone()); Box::pin(async { Ok(()) }) }
        fn paste<'a>(&'a self, _: &'a Ctx, _: &'a str, t: &'a str) -> BoxFuture<'a, Result<()>> { self.acts.lock().unwrap().push(json!({"paste": t})); Box::pin(async { Ok(()) }) }
    }
    fn el(id: u32, label: &str, x: i32) -> Element { Element { id, kind: "btn".into(), label: label.into(), at: Rect { x, y: 0, w: 10, h: 10 }, sure: 1.0, changed: false } }

    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn fake(name: &str, looks: Vec<Vec<Element>>) -> (Ctx, Arc<Fake>) {
        let c = cx(name);
        let f = Arc::new(Fake { win: format!("0x{name}"), frame: Mutex::new(0), looks: Mutex::new(looks), last: Mutex::new(None), acts: Mutex::new(vec![]), deaf: Default::default() });
        let mut s = Arc::try_unwrap(c.s).ok().unwrap();
        s.screen = Some(f.clone()); s.input = Some(f.clone());
        (Ctx { s: Arc::new(s), cwd: c.cwd, from: c.from, since: c.since, task: c.task, private: false, log: Default::default() }, f)
    }
    async fn say(cx: &Ctx, tool: &str, args: Value) -> Result<Out> { run(cx, tool, args).await.map(|r| r.1) }

    #[tokio::test]
    async fn looking_again_says_nothing_changed_and_still_lists() {
        let _one = ONE.lock().await;
        let (cx, _) = fake("look", vec![vec![el(1, "Save", 0), Element { sure: 0.3, changed: true, ..el(2, "Cncel", 15) }], vec![el(1, "Save", 0)]]);
        let o = say(&cx, "observe", json!({})).await.unwrap().text;
        assert_eq!(o.replace(&format!("window {} ", short("0x9")), "window 0x9 "), "win 0xlook thunar \"Home\" 90x60 frame 1\nother window 0x9 foot \"Shell\"\n1 btn \"Save\" 5,5 10x10\n2* btn \"Cncel\"? 20,5 10x10");
        assert!(say(&cx, "observe", json!({})).await.unwrap().text.ends_with("Save\" 5,5 10x10"));
        let again = say(&cx, "observe", json!({})).await.unwrap().text;
        assert!(again.contains("no change") && again.ends_with("Save\" 5,5 10x10"), "{again}");
        assert!(say(&cx, "observe", json!({"window":"thunar"})).await.unwrap().text.contains("Save"), "a name works as well as an id");
        assert!(say(&cx, "observe", json!({"window":"gimp"})).await.unwrap_err().to_string().contains("foot"), "a wrong name lists what is open");
        let later = Ctx { task: "t/2".into(), ..cx.clone() };
        assert!(say(&later, "observe", json!({})).await.unwrap().text.contains("Save"), "a new turn sees the list again");
    }

    #[tokio::test]
    async fn acting_uses_the_place_now_and_refuses_what_is_gone() {
        let _one = ONE.lock().await;
        let (cx, f) = fake("act", vec![vec![el(1, "Save", 0), el(2, "Quit", 20)], vec![el(1, "Save", 40), el(2, "Quit", 20)], vec![el(1, "Save", 40), el(5, "Really?", 60)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        let o = say(&cx, "mouse", json!({"do":"click","id":1})).await.unwrap();
        assert_eq!(f.acts.lock().unwrap().remove(0), json!({"do":"click","x":45,"y":5,"count":1}), "it moved between the look and the click");
        assert_eq!(o.target, Some(Rect { x: 540, y: 0, w: 10, h: 10 }), "reply bubbles go next to it on the desktop");
        assert_eq!(o.text, "sent. The window changed.\n5 btn \"Really?\" 65,5 10x10\ngone: 2 \"Quit\"");
        assert!(say(&cx, "mouse", json!({"do":"click","id":2})).await.unwrap_err().to_string().contains("look again"));
        f.looks.lock().unwrap().push(vec![el(9, "Other", 0)]);
        f.looks.lock().unwrap().remove(0);
        assert!(say(&cx, "mouse", json!({"do":"click","id":1})).await.unwrap_err().to_string().contains("nothing was done"));
        assert!(f.acts.lock().unwrap().is_empty());
        assert!(say(&cx, "type", json!({"text":"hi\n"})).await.unwrap().text.contains("Nothing changed"));
        say(&cx, "type", json!({"text":"a\nb"})).await.unwrap();
        say(&cx, "keyboard", json!({"keys":["ctrl+s"]})).await.unwrap();
        say(&cx, "mouse", json!({"do":"scroll","dy":3})).await.unwrap();
        say(&cx, "mouse", json!({"do":"drag","x":1,"y":2,"to_x":3,"to_y":4})).await.unwrap();
        assert_eq!(*f.acts.lock().unwrap(), [json!({"do":"text","text":"hi"}), json!({"do":"key","keys":"Return"}), json!({"paste":"a\nb"}), json!({"do":"key","keys":"ctrl+s","hold":0}),
            json!({"do":"scroll","x":45,"y":30,"dx":0,"dy":3}), json!({"do":"drag","x":1,"y":2,"toX":3,"toY":4})]);
    }

    #[tokio::test]
    async fn risky_presses_ask_first_even_by_keyboard() {
        let _one = ONE.lock().await;
        let (yes, f) = fake("risk", vec![vec![el(1, "Delete", 0), el(2, "Open", 20)]]);
        let mut s = Shared { mem: yes.s.mem.clone(), events: yes.s.events.clone(), confirm: Arc::new(Yes(false, Mutex::new(vec![]))), screen: yes.s.screen.clone(), input: yes.s.input.clone(), state_dir: yes.s.state_dir.clone(), stop: Default::default() };
        let asked = Arc::new(Yes(false, Mutex::new(vec![])));
        s.confirm = asked.clone();
        let no = Ctx { s: Arc::new(s), ..yes.clone() };
        for (tool, args) in [("mouse", json!({"do":"click","id":1})), ("mouse", json!({"do":"click","x":4,"y":4})), ("mouse", json!({"do":"drag","id":2,"to_id":1})), ("keyboard", json!({"keys":["shift+Delete"]})), ("keyboard", json!({"keys":["Return"]})), ("type", json!({"text":"x","enter":true}))] {
            say(&no, "observe", json!({})).await.unwrap();
            assert_eq!(say(&no, tool, args.clone()).await.unwrap_err().to_string(), dome_core::agent::DENIED, "{tool} {args}");
        }
        assert!(f.acts.lock().unwrap().is_empty());
        assert_eq!(asked.1.lock().unwrap()[0], "Press \"Delete\" in Home?");
        say(&no, "mouse", json!({"do":"click","id":2})).await.unwrap();
        say(&no, "keyboard", json!({"keys":["ctrl+s"]})).await.unwrap();
        say(&yes, "mouse", json!({"do":"click","id":1})).await.unwrap();
        assert_eq!(f.acts.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn following_and_waiting_run_without_the_model() {
        let _one = ONE.lock().await;
        let ball = |x| el(1, "Ball", x);
        let (cx, f) = fake("follow", vec![vec![ball(0)], vec![ball(10)], vec![ball(20)], vec![ball(20)], vec![ball(30), el(2, "Game over", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        assert_eq!(say(&cx, "mouse", json!({"do":"follow","id":1,"until":"game OVER"})).await.unwrap().text, "saw \"game OVER\" after 2 moves");
        assert_eq!(*f.acts.lock().unwrap(), [json!({"do":"move","x":15,"y":5}), json!({"do":"move","x":25,"y":5})]);
        assert!(say(&cx, "wait", json!({"text":"over"})).await.unwrap().text.starts_with("yes"));
        assert!(say(&cx, "wait", json!({"text":"over","gone":true,"seconds":1})).await.unwrap().text.starts_with("no"));
        cx.s.stop.all();
        assert!(say(&cx, "mouse", json!({"do":"follow","id":1})).await.is_err());
    }

    #[tokio::test]
    async fn each_clicks_what_looks_alike_once_until_the_text_appears() {
        let _one = ONE.lock().await;
        let ball = |id, x| Element { label: "".into(), ..el(id, "", x) };
        let big = |x| Element { at: Rect { x, y: 0, w: 40, h: 40 }, ..el(9, "", 0) };
        let (cx, f) = fake("each", vec![vec![ball(1, 0), big(50)], vec![ball(1, 0), ball(2, 20), big(50)], vec![ball(1, 0), ball(2, 20)], vec![ball(2, 20), ball(3, 30)], vec![ball(3, 30)], vec![el(4, "Game over", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        assert_eq!(say(&cx, "mouse", json!({"do":"each","id":1,"until":"over"})).await.unwrap().text, "saw \"over\" after 3 clicks");
        assert_eq!(f.acts.lock().unwrap().iter().map(|a| a["x"].as_i64().unwrap()).collect::<Vec<_>>(), [5, 25, 35]);
    }

    #[tokio::test]
    async fn a_change_from_before_the_task_is_not_hers() {
        let _one = ONE.lock().await;
        let (cx, _) = fake("stale", vec![vec![el(1, "Old", 0)], vec![el(2, "New", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        let later = Ctx { task: "t/2".into(), ..cx.clone() };
        assert!(say(&later, "mouse", json!({"do":"scroll","dy":3,"window":"thunar"})).await.unwrap().text.contains("Nothing changed"));
    }

    #[tokio::test]
    async fn a_click_on_an_empty_spot_says_so() {
        let _one = ONE.lock().await;
        let (cx, _) = fake("empty", vec![vec![el(1, "Open", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        assert!(say(&cx, "mouse", json!({"do":"click","x":50,"y":50})).await.unwrap().text.contains("empty spot"));
        assert!(!say(&cx, "mouse", json!({"do":"click","x":5,"y":5})).await.unwrap().text.contains("empty spot"));
    }

    #[tokio::test]
    async fn text_does_not_run_into_the_word_before_it() {
        let _one = ONE.lock().await;
        let (cx, f) = fake("join", vec![vec![el(1, "Open", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        let go = async |t: &str| say(&cx, "type", json!({"text": t})).await.map_err(|e| e.to_string());
        go("call up at").await.unwrap();
        assert!(go("is this").await.unwrap_err().contains("atis"));
        go(" is this").await.unwrap();
        assert!(go("ness").await.is_err());
        go("ness").await.unwrap();
        go(", then").await.unwrap();
        go(" he about these").await.unwrap();
        assert!(go(" he about these so about").await.unwrap_err().contains("only what comes after"));
        go(" so about").await.unwrap();
        say(&cx, "mouse", json!({"do":"click","id":1})).await.unwrap();
        go("other").await.unwrap();
        assert_eq!(f.acts.lock().unwrap().len(), 8);
    }

    #[tokio::test]
    async fn typing_clicks_its_field_and_text_that_never_shows_is_a_failure() {
        let _one = ONE.lock().await;
        let (cx, f) = fake("field", vec![vec![el(1, "To", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        say(&cx, "type", json!({"text":"ana","id":1})).await.unwrap();
        assert_eq!(*f.acts.lock().unwrap(), [json!({"do":"click","x":5,"y":5}), json!({"do":"text","text":"ana"})]);
        say(&cx, "type", json!({"text":"Lunch","id":1})).await.expect("another click, not the same word");
        f.deaf.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(say(&cx, "type", json!({"text":" lost"})).await.unwrap_err().to_string().contains("did not show up"));
    }

    #[tokio::test]
    async fn three_actions_without_effect_stop_the_fourth_once() {
        let _one = ONE.lock().await;
        let (cx, f) = fake("idle", vec![vec![el(1, "Open", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        let act = |out: &str| dome_core::Act { tool: "keyboard".into(), args: json!({}), out: out.into(), ok: true, verified: false, denied: false, reads: false, at: 0, ms: 0 };
        for _ in 0..3 { let out = say(&cx, "keyboard", json!({"keys":["Up"]})).await.unwrap().text; cx.log.lock().unwrap().acts.push(act(&out)); }
        let e = say(&cx, "keyboard", json!({"keys":["Up"]})).await.unwrap_err().to_string();
        assert!(e.contains("wrong window") && e.contains("foot"), "{e}");
        cx.log.lock().unwrap().acts.push(act(&e));
        say(&cx, "keyboard", json!({"keys":["Up"]})).await.unwrap();
        assert_eq!(f.acts.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn keys_go_together_and_a_new_task_names_its_window() {
        let _one = ONE.lock().await;
        let (cx, f) = fake("keys", vec![vec![el(1, "Open", 0)]]);
        say(&cx, "observe", json!({})).await.unwrap();
        say(&cx, "keyboard", json!({"keys":["Up","Left"]})).await.unwrap();
        assert_eq!(f.acts.lock().unwrap().len(), 1, "one send for both");
        let later = Ctx { task: "t/2".into(), ..cx.clone() };
        let e = say(&later, "keyboard", json!({"keys":["Up"]})).await.unwrap_err().to_string();
        assert!(e.contains("give window") && e.contains("foot"), "{e}");
        assert_eq!(f.acts.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_risky_key_in_a_row_is_judged_by_what_is_shown_then() {
        let _one = ONE.lock().await;
        let (yes, f) = fake("row", vec![vec![el(1, "Open", 0)], vec![el(1, "Open", 0), el(2, "Delete", 20)]]);
        let mut s = Arc::try_unwrap(yes.s).ok().unwrap();
        s.confirm = Arc::new(Yes(false, Mutex::new(vec![])));
        let no = Ctx { s: Arc::new(s), cwd: yes.cwd, from: yes.from, since: yes.since, task: yes.task, private: false, log: Default::default() };
        say(&no, "observe", json!({})).await.unwrap();
        assert_eq!(say(&no, "keyboard", json!({"keys":["Down","Return"]})).await.unwrap_err().to_string(), dome_core::agent::DENIED);
        assert_eq!(*f.acts.lock().unwrap(), [json!({"do":"key","keys":"Down","hold":0})]);
    }
}
