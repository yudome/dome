use dome_remote::net::{self, Inbox, Reach, put};
use serde_json::json;
use std::time::{Duration, Instant};
use tokio::time::sleep;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arg = |n| std::env::args().nth(n);
    let link = arg(1).expect("a link");
    let hold: f32 = arg(2).expect("seconds hidden").parse()?;
    let how = arg(3).expect("show, hang, drop or wait");
    let (pc, code) = net::read_link(&link).expect("a dome link");
    let end = net::bind(iroh::SecretKey::generate(), &Reach::Free).await?;
    end.online().await;
    sleep(Duration::from_secs(2)).await;
    let line = end.connect(pc.clone(), net::ALPN).await?;
    let (mut w, r) = line.open_bi().await?;
    let mut inbox = Inbox::new(r, 16 << 20);
    put(&mut w, &json!({"v": net::VERSION, "pair": {"code": code, "name": "hide test"}})).await?;
    println!("paired {}", inbox.next().await?.unwrap_or_default()["hello"]["id"].as_str().unwrap_or("?"));
    loop { if inbox.next().await?.expect("open")["rights"]["preset"] == "full" { break } }
    let start = Instant::now();
    println!("full rights");
    let said = tokio::spawn(async move {
        while let Ok(Some(v)) = inbox.next().await { if v.get("answer").is_some() || v.get("hidden").is_some() || v.get("error").is_some() { println!("{:.1} {}", start.elapsed().as_secs_f32(), v.to_string().chars().take(200).collect::<String>()) } }
        println!("{:.1} line ended", start.elapsed().as_secs_f32());
    });
    put(&mut w, &json!({"call": {"n": 1, "name": "hide", "args": {"on": true, "width": 1280, "height": 720}}})).await?;
    while start.elapsed().as_secs_f32() < hold && !said.is_finished() {
        if put(&mut w, &json!({"ping": true})).await.is_err() { break }
        sleep(Duration::from_millis(500)).await;
    }
    println!("{:.1} now {how}", start.elapsed().as_secs_f32());
    match how.as_str() {
        "show" => { put(&mut w, &json!({"call": {"n": 2, "name": "hide", "args": {"on": false}}})).await?; sleep(Duration::from_secs(4)).await }
        "hang" => sleep(Duration::from_secs(8)).await,
        _ => {}
    }
    line.close(0u32.into(), b"");
    if how == "wait" {
        let again = end.connect(pc, net::ALPN).await?;
        let (mut w, r) = again.open_bi().await?;
        put(&mut w, &json!({"v": net::VERSION})).await?;
        println!("back: {:?}", Inbox::new(r, 16 << 20).next().await.map(|v| v.map(|v| v.to_string().chars().take(200).collect::<String>())));
    }
    end.close().await;
    Ok(())
}
