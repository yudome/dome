use dome_core::{Ctx, DynTool, Run, Spec, Tier, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, net::UnixStream};

pub fn socket() -> PathBuf { dome_core::runtime_dir().parent().unwrap().join("yudaemond.sock") }

#[derive(Clone, Debug, Deserialize)]
pub struct Action { pub area: String, pub name: String, pub desc: String, #[serde(default)] pub args: Vec<String>, pub tier: Tier }

pub async fn request(sock: &PathBuf, msg: Value) -> Result<String> {
    let mut s = UnixStream::connect(sock).await?;
    s.write_all(format!("{msg}\n").as_bytes()).await?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).await?;
    Ok(line.trim().to_string())
}

pub async fn load(sock: PathBuf) -> Vec<Arc<dyn DynTool>> {
    let Ok(r) = request(&sock, json!({"describe": true})).await else { return vec![] };
    let acts: Vec<Action> = serde_json::from_str(&r).unwrap_or_default();
    let mut areas: Vec<String> = acts.iter().map(|a| a.area.clone()).collect();
    areas.sort(); areas.dedup();
    areas.into_iter().map(|area| Arc::new(DaemonTool {
        actions: acts.iter().filter(|a| a.area == area).cloned().collect(), area, sock: sock.clone() }) as Arc<dyn DynTool>).collect()
}

pub struct DaemonTool { area: String, sock: PathBuf, actions: Vec<Action> }

impl DynTool for DaemonTool {
    fn spec(&self) -> Spec {
        let names: Vec<&str> = self.actions.iter().map(|a| a.name.as_str()).collect();
        let mut props = serde_json::Map::new();
        props.insert("action".into(), json!({"enum": names}));
        for a in self.actions.iter().flat_map(|a| &a.args) { props.insert(a.clone(), json!({"type":"string"})); }
        let desc = self.actions.iter().map(|a| format!("{}: {}", a.name, a.desc)).collect::<Vec<_>>().join("; ");
        Spec { name: self.area.clone(), desc, schema: json!({"type":"object","properties":props,"required":["action"]}) }
    }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        let name = args["action"].as_str().unwrap_or_default().to_string();
        let a = self.actions.iter().find(|a| a.name == name).ok_or_else(|| anyhow::anyhow!("no action {name}"))?;
        let mut rest = args.clone();
        rest.as_object_mut().map(|m| m.remove("action"));
        let say = format!("{} {name} {}", self.area, rest.as_object().map(|m| m.values().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default());
        let (sock, msg) = (self.sock.clone(), json!({"call": {"area": self.area, "action": name, "args": rest}}));
        Ok((a.tier, say.trim().into(), Box::pin(async move { Ok(request(&sock, msg).await?.into()) })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn wraps_daemon_actions_as_area_tools() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("yd.sock");
        let l = UnixListener::bind(&sock).unwrap();
        tokio::spawn(async move { loop {
            let (s, _) = l.accept().await.unwrap();
            let (r, mut w) = s.into_split();
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await.unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            let out = if v["describe"] == true { json!([
                {"area":"vm","name":"open","desc":"start or show a VM","args":["name"],"tier":"auto"},
                {"area":"vm","name":"destroy","desc":"delete a VM","args":["name"],"tier":"confirm"},
                {"area":"win","name":"switch","desc":"focus a window","args":["target"],"tier":"auto"}]).to_string()
            } else { format!("ok {}", v["call"]["action"].as_str().unwrap()) };
            w.write_all(format!("{out}\n").as_bytes()).await.unwrap();
        }});
        let tools = load(sock).await;
        let specs: Vec<Spec> = tools.iter().map(|t| t.spec()).collect();
        assert_eq!(specs[0].name, "vm");
        assert_eq!(specs[0].schema["properties"]["action"]["enum"], json!(["open", "destroy"]));
        assert_eq!(specs[1].name, "win");
        let cx = crate::testing::cx("daemon");
        let (tier, say, run) = tools[0].prepare(json!({"action":"destroy","name":"playground"}), &cx).unwrap();
        assert_eq!((tier, say.as_str()), (Tier::Confirm, "vm destroy playground"));
        assert_eq!(run.await.unwrap().text, "ok destroy");
        assert!(load(d.path().join("missing.sock")).await.is_empty());
    }
}
