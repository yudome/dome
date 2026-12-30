use dome_remote::net::{self, Inbox, Reach, put};
use serde_json::json;
use std::time::Instant;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let link = std::env::args().nth(1).expect("a link");
    let wait: u64 = std::env::args().nth(2).map_or(2, |s| s.parse().unwrap());
    let (pc, code) = net::read_link(&link).expect("a dome link");
    let end = net::bind(iroh::SecretKey::generate(), &Reach::Free).await?;
    let t = Instant::now();
    end.online().await;
    println!("online after {:?}", t.elapsed());
    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    let t = Instant::now();
    let line = end.connect(pc, net::ALPN).await?;
    let (mut w, r) = line.open_bi().await?;
    let mut inbox = Inbox::new(r, 16 << 20);
    put(&mut w, &json!({"v": net::VERSION, "pair": {"code": code, "name": "reach test"}})).await?;
    println!("{} after {:?}", inbox.next().await?.unwrap_or_default(), t.elapsed());
    let mut times = vec![];
    for _ in 0..40 {
        let t = Instant::now();
        put(&mut w, &json!({"ping": true})).await?;
        inbox.next().await?;
        times.push(t.elapsed());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    times.sort();
    println!("ping median {:?} worst {:?} direct {}", times[20], times[39], net::direct(&line));
    for p in line.paths().iter() { println!("path selected={} {:?}", p.is_selected(), p.remote_addr()) }
    let stay: u64 = std::env::args().nth(3).map_or(0, |s| s.parse().unwrap());
    let (t, mut was) = (Instant::now(), None);
    while t.elapsed().as_secs() < stay {
        put(&mut w, &json!({"ping": true})).await?;
        inbox.next().await?;
        let now = net::direct(&line);
        if was.replace(now) != Some(now) { println!("{:.1} s: direct {now}", t.elapsed().as_secs_f32()) }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    line.close(0u32.into(), b"");
    end.close().await;
    Ok(())
}
