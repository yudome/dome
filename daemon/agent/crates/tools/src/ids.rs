use dome_core::{Ctx, Result};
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

pub async fn front(cx: &Ctx, name: &str) -> Result<String> {
    match find(cx, name).await {
        Err(e) if e.to_string().starts_with(SEVERAL) => {
            let has = |s: &str| s.to_lowercase().contains(&name.to_lowercase());
            cx.screen()?.windows().await?.into_iter().find(|w| w.focused && (has(&w.class) || has(&w.title))).map(|w| w.id).ok_or(e)
        }
        found => found,
    }
}

pub const SEVERAL: &str = "several windows have that name, use an id";

pub async fn find(cx: &Ctx, name: &str) -> Result<String> {
    let id = long(name)?;
    if id.starts_with("0x") { return Ok(id) }
    let Ok(screen) = cx.screen() else { return Ok(id) };
    match screen.find(&id).await {
        Ok(w) => Ok(w.id),
        Err(e) => {
            let open = screen.windows().await?.iter().map(|w| format!("{} {:?} {}", short(&w.id), w.title, w.class)).collect::<Vec<_>>().join(", ");
            anyhow::bail!("{}: {name:?}. Open: {open}", if e.to_string().contains("SeveralWindows") { SEVERAL } else { "no such window" })
        }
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
