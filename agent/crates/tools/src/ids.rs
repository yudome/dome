use crate::observe::has;
use dome_core::{Ctx, Result, Window};
use serde_json::Value;
use std::sync::Mutex;

static IDS: Mutex<Vec<String>> = Mutex::new(vec![]);

fn address(s: &str) -> bool { s.strip_prefix("0x").is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit())) }

pub fn short(id: &str) -> String {
    if !address(id) { return id.into() }
    let mut ids = IDS.lock().unwrap();
    let n = ids.iter().position(|i| i == id).unwrap_or_else(|| { ids.push(id.into()); ids.len() - 1 });
    format!("w{}", n + 1)
}

pub fn long(id: &str) -> Result<String> {
    let Some(n) = id.strip_prefix('w').unwrap_or(id).parse::<usize>().ok() else { return Ok(id.into()) };
    IDS.lock().unwrap().get(n.wrapping_sub(1)).cloned().ok_or_else(|| anyhow::anyhow!("no window {id}; look again"))
}

pub async fn find(cx: &Ctx, name: &str) -> Result<String> {
    let id = long(name)?;
    if id.starts_with("0x") { return Ok(id) }
    let Ok(screen) = cx.screen() else { return Ok(id) };
    pick(&screen.windows().await?, &id)
}

fn pick(all: &[Window], name: &str) -> Result<String> {
    let rows = |w: &[&Window]| w.iter().map(|w| format!("{} {:?}", short(&w.id), w.title)).collect::<Vec<_>>().join(", ");
    let same = |w: &&Window| w.title.eq_ignore_ascii_case(name) || w.class.eq_ignore_ascii_case(name);
    let mut hits: Vec<&Window> = all.iter().filter(same).collect();
    if hits.is_empty() { hits = all.iter().filter(|w| !name.is_empty() && (has(&w.title, name) || has(&w.class, name))).collect() }
    match hits[..] {
        [one] => Ok(one.id.clone()),
        [] => anyhow::bail!("no window called {name:?}. Open: {}", rows(&all.iter().collect::<Vec<_>>())),
        _ => anyhow::bail!("several windows are called {name:?}: {}", rows(&hits)),
    }
}

pub fn each(v: &mut Value, f: &impl Fn(&str) -> Result<String>) -> Result<()> {
    match v {
        Value::String(s) => *s = f(s)?,
        Value::Array(a) => for v in a { each(v, f)? },
        Value::Object(m) => for v in m.values_mut() { each(v, f)? },
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn a_window_is_found_by_the_name_the_switcher_shows() {
        let win = |id: &str, class: &str, title: &str| Window { id: id.into(), class: class.into(), title: title.into(), ..Default::default() };
        let all = [win("0x1", "org.kde.dolphin", "Downloads — Dolphin"), win("0x2", "foot", "foot"), win("0x3", "foot", "notes on foot care")];
        assert_eq!(pick(&all, "downloads — dolphin").unwrap(), "0x1");
        assert_eq!(pick(&all, "Dolphin").unwrap(), "0x1");
        assert_eq!(pick(&all, "notes").unwrap(), "0x3");
        assert!(pick(&all, "foot").unwrap_err().to_string().starts_with("several"));
        assert!(pick(&all, "gimp").unwrap_err().to_string().contains("Downloads"));
        assert!(pick(&all, "").is_err());
    }

    #[test]
    fn a_window_keeps_one_short_id() {
        let a = short("0x55a95abe6670");
        assert!(a.len() < 6 && a == short("0x55a95abe6670") && a != short("0x55a95aba0820"));
        assert_eq!(long(&a).unwrap(), "0x55a95abe6670");
        assert_eq!(long(&a[1..]).unwrap(), "0x55a95abe6670");
        assert!(long("w99999").is_err() && long("w0").is_err());
        assert_eq!(long("firefox").unwrap(), "firefox");
        let mut v = json!([{"id":"0x55a95abe6670","title":"wide 0x1"}]);
        each(&mut v, &|s| Ok(short(s))).unwrap();
        assert_eq!(v, json!([{"id":a,"title":"wide 0x1"}]));
    }
}
