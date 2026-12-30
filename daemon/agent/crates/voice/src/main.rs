use dome_voice::{ears::Ears, work::{Input, mic, run}};
use std::{io::{BufRead, Write}, sync::mpsc::channel};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let say = |v: serde_json::Value| { let mut o = std::io::stdout().lock(); if writeln!(o, "{v}").and_then(|_| o.flush()).is_err() { std::process::exit(0) } };
    let [model] = &a[..] else { eprintln!("usage: dome-speech <faster-whisper model>"); std::process::exit(2) };
    let (tx, rx) = channel();
    let orders = tx.clone();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break };
            match serde_json::from_str(&l) { Ok(o) => if orders.send(Input::Order(o)).is_err() { return }, Err(e) => eprintln!("speech: {e}") }
        }
        let _ = orders.send(Input::Closed);
    });
    let model = model.clone();
    say(serde_json::json!({"ev":"ready"}));
    run(Box::new(move || Ok(Box::new(Ears::load(&model)?))), mic(), tx, rx, say);
}
