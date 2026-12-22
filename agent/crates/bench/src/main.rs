use dome_core::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::Write, time::{Duration, Instant}};

#[derive(Deserialize)]
struct Tasks { task: Vec<Task> }

#[derive(Deserialize, Clone)]
struct Task { say: String, tool: String, #[serde(default)] args: Value }

fn check(t: &Task, turn: &Turn) -> bool {
    let Some(c) = turn.calls.first() else { return false };
    t.tool.split('|').any(|n| n == c.name) && t.args.as_object().is_none_or(|m| m.iter().all(|(k, v)| matches(v, &c.args[k])))
}

fn matches(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::String(w), Value::String(g)) => g.to_lowercase().contains(&w.to_lowercase()),
        (Value::String(w), Value::Array(a)) => a.iter().any(|g| matches(&Value::String(w.clone()), g)),
        _ => want == got,
    }
}

fn log(kind: &str, v: &Value) -> anyhow::Result<()> {
    let d = state_dir().join("bench");
    std::fs::create_dir_all(&d)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(d.join(format!("{kind}.jsonl")))?;
    writeln!(f, "{v}")?;
    Ok(())
}

async fn tasks(model: &dyn Model, file: &str) -> anyhow::Result<Value> {
    dome_tools::link();
    let specs: Vec<Spec> = registry().iter().chain(&dome_tools::daemon::all()).map(|t| t.spec()).collect();
    let ts: Tasks = toml::from_str(&std::fs::read_to_string(file)?)?;
    let (mut pass, mut ms, mut tin, mut tout, mut fails) = (0, 0u128, 0u32, 0u32, vec![]);
    for t in &ts.task {
        let start = Instant::now();
        let turn = model.turn(agentd::SYS, &[Msg::User(t.say.clone())], &specs, &|_| {}).await?;
        ms += start.elapsed().as_millis();
        (tin, tout) = (tin + turn.usage.input as u32, tout + turn.usage.output as u32);
        if check(t, &turn) { pass += 1 } else { fails.push(json!({"say": t.say, "got": turn.calls.first().map(|c| json!({"tool": c.name, "args": c.args}))})) }
    }
    let n = ts.task.len().max(1);
    Ok(json!({"at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs(), "tasks": ts.task.len(), "pass": pass,
        "pass_rate": pass as f64 / n as f64, "avg_ms": ms / n as u128, "avg_tokens_in": tin / n as u32, "avg_tokens_out": tout / n as u32, "fails": fails}))
}

fn score(title: &str) -> Value {
    Value::Object(title.split_whitespace().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.into(), v.parse::<f64>().map(Value::from).unwrap_or(v.into()))).collect())
}

async fn game(name: &str) -> anyhow::Result<Value> {
    let page = std::env::current_dir()?.join("bench/games").join(format!("{name}.html"));
    anyhow::ensure!(page.exists(), "no {}", page.display());
    std::process::Command::new("xdg-open").arg(&page).spawn()?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let ask = match name {
        "2048" => "Play the 2048 game in the dome-bench window for one minute with the arrow keys. Aim for the highest tile.",
        "balloons" => "Pop as many balloons as you can in the dome-bench window for one minute by clicking them.",
        _ => "Type the words shown in the dome-bench typing test window for one minute, as fast and accurately as you can.",
    };
    let sock = dome_ask::socket();
    let (mut out, mut err, mut no) = (std::io::sink(), std::io::stderr(), |_: &str| false);
    let run = dome_ask::ask(&sock, ask, None, &mut out, &mut err, &mut no);
    let _ = tokio::time::timeout(Duration::from_secs(65), run).await;
    let _ = dome_ask::send(&sock, json!({"stop": true})).await;
    let out = tokio::process::Command::new("hyprctl").args(["clients", "-j"]).output().await?;
    let cs: Vec<Value> = serde_json::from_slice(&out.stdout)?;
    let title = cs.iter().filter_map(|c| c["title"].as_str()).find(|t| t.starts_with("dome-bench")).unwrap_or("").to_string();
    Ok(json!({"game": name, "score": score(&title)}))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.first().map(String::as_str) {
        Some("tasks") => {
            let cfg = agentd::config::Config::load()?;
            tasks(&dome_llm::Llm::new(cfg.model)?, a.get(1).map(String::as_str).unwrap_or("bench/tasks.toml")).await?
        }
        Some("game") => game(a.get(1).map(String::as_str).unwrap_or("2048")).await?,
        _ => anyhow::bail!("usage: dome-bench tasks [file] | game 2048|balloons|typing"),
    };
    log(a[0].as_str(), &r)?;
    println!("{}", serde_json::to_string_pretty(&r)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_core::agent::Scripted;
    use std::sync::Mutex;

    fn turn(name: &str, args: Value) -> Turn { Turn { calls: vec![Call { id: "1".into(), name: name.into(), args }], usage: Usage { input: 100, output: 10, ..Default::default() }, ..Default::default() } }

    #[tokio::test]
    async fn scores_task_set() {
        let ts: Tasks = toml::from_str(&std::fs::read_to_string("../../bench/tasks.toml").unwrap()).unwrap();
        assert!(ts.task.len() >= 30, "30 to 50 commands");
        let mut turns: Vec<Turn> = ts.task.iter().map(|t| turn(t.tool.split('|').next().unwrap(), t.args.clone())).collect();
        turns[0] = turn("bash", json!({"cmd":"ls"}));
        let r = tasks(&Scripted(Mutex::new(turns)), "../../bench/tasks.toml").await.unwrap();
        assert_eq!(r["pass"], ts.task.len() - 1);
        assert_eq!(r["fails"][0]["got"]["tool"], "bash");
        assert_eq!(r["avg_tokens_in"], 100);
    }

    #[test]
    fn checks_and_scores() {
        let t = Task { say: "x".into(), tool: "move".into(), args: json!({"from": "pdf", "to": "documents"}) };
        assert!(check(&t, &turn("move", json!({"from": ["$DOWNLOAD/*.PDF"], "to": "$DOCUMENTS/PDFs"}))));
        assert!(!check(&t, &turn("move", json!({"from": ["a.png"], "to": "$DOCUMENTS"}))));
        assert_eq!(score("dome-bench 2048 score=1234 tile=128"), json!({"score": 1234.0, "tile": 128.0}));
    }
}
