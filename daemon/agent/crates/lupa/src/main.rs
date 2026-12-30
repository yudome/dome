use std::io::{BufRead, IsTerminal, Read};

fn yes(q: &str) -> bool {
    eprint!("{q} [y/N] ");
    let mut s = String::new();
    let tty = std::fs::File::open("/dev/tty").map(std::io::BufReader::new);
    if let Ok(mut t) = tty { let _ = t.read_line(&mut s); } else { let _ = std::io::stdin().read_line(&mut s); }
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--version") {
        println!("lupa {}", option_env!("DOME_VERSION").unwrap_or("dev"));
        return Ok(());
    }
    let sock = lupa::socket();
    if lupa::pairing(&args) { println!("{}", lupa::pair(&args[1..])); return Ok(()) }
    if args == ["app"] || args.len() == 2 && args[0] == "app" && args[1].starts_with("dome://") { return Err(lupa::app(args.get(1)).into()) }
    match args.first().map(String::as_str) {
        Some("--stop") => return lupa::send(&sock, serde_json::json!({"stop": true})).await,
        Some("--model") => return lupa::send(&sock, serde_json::json!({"model": args.get(1)})).await,
        Some("--sub") => {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
            let mut s = lupa::connect(&sock).await?;
            s.write_all(b"{\"sub\":true}\n").await?;
            let mut l = tokio::io::BufReader::new(s).lines();
            while let Some(x) = l.next_line().await? { println!("{x}") }
            return Ok(());
        }
        _ => {}
    }
    let local = args.first().is_some_and(|a| a == "--private");
    if local { args.remove(0); }
    let cwd = std::env::current_dir().ok();
    let one = |t: String| { let (sock, cwd) = (sock.clone(), cwd.clone());
        async move { lupa::turn(&sock, dome_core::Ask { text: t, from: dome_core::Front::Cli, cwd, local, answers: true }, &mut std::io::stdout(), &mut std::io::stderr(), &mut yes).await } };
    if !args.is_empty() { one(args.join(" ")).await?; return Ok(()) }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        let mut t = String::new();
        std::io::stdin().read_to_string(&mut t)?;
        if !t.trim().is_empty() { one(t).await?; }
        return Ok(());
    }
    lupa::tui::run(&sock, local).await
}
