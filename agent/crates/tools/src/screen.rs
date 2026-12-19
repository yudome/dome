use dome_core::{Ctx, Element, Out, Result, Tool, register};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{collections::HashMap, sync::Mutex};

type Seen = (String, HashMap<String, Vec<Element>>);
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

#[derive(Deserialize, JsonSchema)]
pub struct Screen { window: Option<String> }

impl Tool for Screen {
    const NAME: &'static str = "screen";
    const DESC: &'static str = "Look at a window (default focused): marked screenshot plus numbered elements.";
    fn say(&self) -> String { "look".into() }
    async fn run(self, cx: Ctx) -> Result<Out> {
        let (img, els, w) = cx.screen()?.look(self.window.as_deref()).await?;
        let mut g = SEEN.lock().unwrap();
        let (cur, map) = g.get_or_insert_with(Default::default);
        *cur = w.id.clone();
        let old = map.insert(w.id.clone(), els.clone());
        let head = format!("win {} {} \"{}\"", w.id, w.class, w.title);
        Ok(match old {
            Some(o) if o == els => Out::from(format!("{head}\nno change")),
            Some(o) => Out { text: format!("{head}\n{}", diff(&o, &els)), image: Some(img), target: None },
            None => Out { text: format!("{head}\n{}", list(&els)), image: Some(img), target: None },
        })
    }
}
register!(Screen);

pub fn list(els: &[Element]) -> String {
    els.iter().map(|e| format!("{} {} {}", e.id, e.kind, e.label)).collect::<Vec<_>>().join("\n")
}

pub fn diff(old: &[Element], new: &[Element]) -> String {
    let key = |e: &Element| (e.kind.clone(), e.label.clone());
    let added: Vec<_> = new.iter().filter(|e| !old.iter().any(|o| key(o) == key(e))).collect();
    let gone = old.iter().filter(|o| !new.iter().any(|e| key(o) == key(e))).count();
    let mut s = format!("+{} new, {gone} gone", added.len());
    for e in added { s += &format!("\n{} {} {}", e.id, e.kind, e.label) }
    s
}

pub fn window(w: Option<String>) -> Result<String> {
    w.or_else(|| SEEN.lock().unwrap().as_ref().map(|s| s.0.clone())).ok_or_else(|| anyhow::anyhow!("look at a window first"))
}

pub fn element(win: &str, id: u32) -> Result<Element> {
    SEEN.lock().unwrap().as_ref().and_then(|s| s.1.get(win)).and_then(|v| v.iter().find(|e| e.id == id).cloned())
        .ok_or_else(|| anyhow::anyhow!("no element {id}; look again"))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testing::*;
    use dome_core::*;
    use futures::future::BoxFuture;
    use std::sync::Arc;

    pub struct Fake { pub els: Mutex<Vec<Element>>, pub acts: Mutex<Vec<(String, Act)>> }
    impl dome_core::Screen for Fake {
        fn windows(&self) -> BoxFuture<'_, Result<Vec<Window>>> { Box::pin(async { Ok(vec![]) }) }
        fn look<'a>(&'a self, _: Option<&'a str>) -> BoxFuture<'a, Result<(Img, Vec<Element>, Window)>> {
            Box::pin(async { Ok((Img { mime: "image/png".into(), b64: "x".into() }, self.els.lock().unwrap().clone(),
                Window { id: "0x1".into(), class: "thunar".into(), title: "Home".into(), at: Rect::default(), focused: true })) })
        }
    }
    impl Input for Fake {
        fn act<'a>(&'a self, w: &'a str, a: Act) -> BoxFuture<'a, Result<()>> {
            self.acts.lock().unwrap().push((w.into(), a)); Box::pin(async { Ok(()) })
        }
    }
    pub fn el(id: u32, label: &str) -> Element { Element { id, kind: "btn".into(), label: label.into(), at: Rect { x: 10 * id as i32, y: 0, w: 10, h: 10 } } }

    pub fn with_fake(name: &str) -> (Ctx, Arc<Fake>) {
        let c = cx(name);
        let f = Arc::new(Fake { els: Mutex::new(vec![el(1, "Save"), el(2, "Cancel")]), acts: Mutex::new(vec![]) });
        let mut s = Arc::try_unwrap(c.s).ok().unwrap();
        s.screen = Some(f.clone()); s.input = Some(f.clone());
        (Ctx { s: Arc::new(s), cwd: c.cwd, from: c.from }, f)
    }

    #[tokio::test]
    async fn look_diff_click_type() {
        let (cx, f) = with_fake("screen");
        let (_, o) = run(&cx, "screen", serde_json::json!({})).await.unwrap();
        assert_eq!(o.text, "win 0x1 thunar \"Home\"\n1 btn Save\n2 btn Cancel");
        assert!(o.image.is_some());
        let (_, o) = run(&cx, "screen", serde_json::json!({})).await.unwrap();
        assert_eq!((o.text.as_str(), o.image.is_none()), ("win 0x1 thunar \"Home\"\nno change", true), "no new tokens when nothing changed");
        f.els.lock().unwrap().push(el(3, "Delete"));
        f.els.lock().unwrap().remove(1);
        let (_, o) = run(&cx, "screen", serde_json::json!({})).await.unwrap();
        assert!(o.text.ends_with("+1 new, 1 gone\n3 btn Delete"), "{}", o.text);
        let (_, o) = run(&cx, "click", serde_json::json!({"id":3})).await.unwrap();
        assert_eq!(o.target, Some(el(3, "").at), "reply bubbles go next to the clicked thing");
        run(&cx, "type", serde_json::json!({"text":"hi","enter":true})).await.unwrap();
        run(&cx, "key", serde_json::json!({"combo":"ctrl+s"})).await.unwrap();
        run(&cx, "scroll", serde_json::json!({"dy":-3})).await.unwrap();
        let acts: Vec<_> = f.acts.lock().unwrap().iter().map(|a| a.1.clone()).collect();
        assert_eq!(acts, [Act::Click { x: 35, y: 5, button: 0 }, Act::Type { text: "hi".into() }, Act::Key { combo: "Return".into() },
            Act::Key { combo: "ctrl+s".into() }, Act::Scroll { x: 0, y: 0, dy: -3 }]);
        assert!(run(&cx, "click", serde_json::json!({"id":99})).await.is_err());
    }
}
