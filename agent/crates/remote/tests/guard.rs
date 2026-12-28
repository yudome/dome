use dome_remote::net::{self, Inbox, Reach, put};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{io::AsyncWrite, time::{sleep, timeout}};

async fn press(w: &mut (impl AsyncWrite + Unpin), v: Value) {
    put(w, &json!({"input": v})).await.unwrap();
    sleep(Duration::from_millis(60)).await;
}

/// With DOME_KEYS (evdev codes of the password) it locks, types them and leaves. Without, it waits to be disconnected.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs DOME_LINK, a link of a test computer, and full rights given to it there"]
async fn a_real_computer_is_guarded() {
    let (pc, code) = net::read_link(&std::env::var("DOME_LINK").unwrap()).unwrap();
    let keys: Vec<u16> = std::env::var("DOME_KEYS").unwrap_or_default().split(',').filter_map(|k| k.parse().ok()).collect();
    let end = net::bind(iroh::SecretKey::generate(), &Reach::Free).await.unwrap();
    end.online().await;
    sleep(Duration::from_secs(2)).await;
    let line = end.connect(pc.clone(), net::ALPN).await.unwrap();
    let (mut w, r) = line.open_bi().await.unwrap();
    let mut inbox = Inbox::new(r, 16 << 20);
    put(&mut w, &json!({"v": net::VERSION, "pair": {"code": code, "name": "laptop"}})).await.unwrap();
    println!("paired {}", inbox.next().await.unwrap().unwrap()["hello"]["id"].as_str().unwrap());
    while inbox.next().await.unwrap().unwrap()["rights"]["preset"] != "full" {}
    press(&mut w, json!({"take": ""})).await;
    if !keys.is_empty() {
        put(&mut w, &json!({"call": {"n": 1, "name": "power", "args": {"do": "lock"}}})).await.unwrap();
        println!("locked");
        sleep(Duration::from_secs(12)).await;
        for code in keys { for down in [true, false] { press(&mut w, json!({"key": [code, down]})).await } }
        println!("typed");
        sleep(Duration::from_secs(12)).await;
        println!("leaving");
        line.close(0u32.into(), b"");
        return end.close().await;
    }
    println!("waiting");
    let why = timeout(Duration::from_secs(80), async {
        loop { match inbox.next().await { Ok(Some(v)) if v.get("error").is_some() => return v["error"].to_string(), Ok(Some(_)) => {} _ => return "cut".into() } }
    }).await.expect("a disconnect");
    println!("ended: {why}");
    let back = async || {
        let line = end.connect(pc.clone(), net::ALPN).await.unwrap();
        let (mut w, r) = line.open_bi().await.unwrap();
        put(&mut w, &json!({"v": net::VERSION})).await.unwrap();
        Inbox::new(r, 16 << 20).next().await.unwrap().unwrap()
    };
    let first = back().await;
    println!("at once: {first}");
    assert!(first["error"].as_str().unwrap().contains("unlock"));
    sleep(Duration::from_secs(25)).await;
    println!("later: {}", back().await);
}
