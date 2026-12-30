use dome_remote::net::{self, Inbox, Reach, put};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::{Duration, Instant}};
use tokio::time::{sleep, timeout};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let link = std::env::args().nth(1).expect("a link");
    let (pc, code) = net::read_link(&link).expect("a dome link");
    let end = net::bind(iroh::SecretKey::generate(), &Reach::Free).await?;
    end.online().await;
    sleep(Duration::from_secs(2)).await;
    for round in 0..2 {
        let line = end.connect(pc, net::ALPN).await?;
        let (mut w, r) = line.open_bi().await?;
        let mut inbox = Inbox::new(r, 16 << 20);
        put(&mut w, &if round == 0 { json!({"v": net::VERSION, "pair": {"code": code, "name": "shell test"}}) } else { json!({"v": net::VERSION}) }).await?;
        let hello = inbox.next().await?.unwrap_or_default();
        println!("paired {}", hello["hello"]["id"].as_str().unwrap_or("?"));
        if round == 0 { loop { let v = inbox.next().await?.expect("open"); if v["rights"]["preset"] == "full" { break } } }
        put(&mut w, &if round == 0 { json!({"term": {"new": [90, 24]}}) } else { json!({"term": {"open": 1, "size": [70, 20]}}) }).await?;
        let mut rows = BTreeMap::new();
        let mut times = vec![];
        let keys = "echo kept$((6*7))";
        let mut sent = keys.chars();
        let (mut asked, mut begun, mut cursor) = (Instant::now(), false, Value::Null);
        while let Ok(Ok(Some(v))) = timeout(Duration::from_secs(2), inbox.next()).await {
            let t = &v["term"];
            if t.is_null() { continue }
            if t["frame"].is_null() { println!("said {t}"); continue }
            let f = &t["frame"];
            if f["all"] == true { rows.clear() }
            for l in f["lines"].as_array().into_iter().flatten() { rows.insert(l[0].as_u64(), l[1].as_array().into_iter().flatten().map(|r| r[2].as_str().unwrap_or("")).collect::<String>()); }
            put(&mut w, &json!({"term": {"do": {"done": f["n"]}}})).await?;
            if round == 1 || f["cursor"] == cursor { continue }
            cursor = f["cursor"].clone();
            if begun { times.push(asked.elapsed()) }
            if !rows.values().any(|r| r.contains('$')) { continue }
            begun = true;
            sleep(Duration::from_millis(60)).await;
            match sent.next() { Some(c) => { asked = Instant::now(); put(&mut w, &json!({"term": {"do": {"text": c.to_string()}}})).await? } None => { begun = false; put(&mut w, &json!({"term": {"do": {"press": "Enter"}}})).await? } }
        }
        for r in rows.values().filter(|r| !r.trim().is_empty()) { println!("  {r}") }
        times.sort();
        if let Some(t) = times.get(times.len() / 2) { println!("{} letters, half of them back within {t:?}, the slowest {:?}, direct {}", times.len(), times[times.len() - 1], net::direct(&line)) }
        line.close(0u32.into(), b"");
        sleep(Duration::from_secs(2)).await;
    }
    end.close().await;
    Ok(())
}
