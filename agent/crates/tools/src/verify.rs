use crate::{daemon::{Done, perform}, files::full, observe};
use dome_core::{Ctx, DynTool, Result, Run, Spec, Tier};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use yudae_client::{Client, Reply};

#[derive(Clone, Deserialize)]
struct Args { path: Option<String>, text: Option<String>, window: Option<String>, #[serde(default)] gone: bool }

pub struct Verify(Arc<Client>);

impl Verify { pub fn new(sock: PathBuf) -> Self { Verify(Arc::new(Client::new(sock))) } }

impl DynTool for Verify {
    fn spec(&self) -> Spec {
        Spec {
            name: "verify".into(),
            desc: "Check that something is true now, before saying it is done: a path exists or has a text, a text is on a window, or a window is open. gone=true checks the opposite.".into(),
            schema: json!({"type":"object","properties":{"path":{"type":"string"},"text":{"type":"string"},"window":{"type":"string","description":"Window id, or part of its app or title"},"gone":{"type":"boolean"}}}),
        }
    }
    fn reads(&self, _: &Value) -> bool { true }
    fn prepare(&self, args: Value, cx: &Ctx) -> Result<(Tier, String, Run)> {
        let a: Args = serde_json::from_value(args).map_err(|e| anyhow::anyhow!("bad args: {e}"))?;
        anyhow::ensure!(a.path.is_some() || a.text.is_some() || a.window.is_some(), "give a path, a text or a window");
        let (client, cx) = (self.0.clone(), cx.clone());
        Ok((Tier::Auto, "checking".into(), Box::pin(async move {
            let there = if let Some(p) = &a.path {
                let p = full(&cx, p);
                let ask = match &a.text { Some(t) => perform(&client, &cx, "files.contains", json!({"path": p, "text": t}), None).await, None => perform(&client, &cx, "files.info", json!({"path": p}), None).await };
                match ask {
                    Ok(Done::Reply(Reply::Value(v))) => a.text.is_none() || v["found"] == true,
                    Err(e) if e.to_string().contains("NotText") => anyhow::bail!("{p} is not a plain text file; check the text on its window"),
                    Err(e) if ["FileNotFound", "NotFound"].iter().any(|w| e.to_string().contains(w)) => false,
                    Err(e) => return Err(e),
                    _ => anyhow::bail!("files.info gave no result"),
                }
            } else if let Some(t) = &a.text {
                observe::take(&cx, match &a.window { Some(w) => Some(crate::ids::find(&cx, w).await?), None => None }.as_deref()).await?.els.iter().any(|e| observe::has(&e.label, t))
            } else {
                let w = crate::ids::long(a.window.as_deref().unwrap_or_default())?;
                cx.screen()?.windows().await?.iter().any(|x| x.id == w || observe::has(&x.class, &w) || observe::has(&x.title, &w))
            };
            Ok(if there != a.gone { dome_core::Out::sure("yes, verified") } else { "no, it is not so".into() })
        })))
    }
}
