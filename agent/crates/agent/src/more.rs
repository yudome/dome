use dome_core::{Call, Ctx, DynTool, Result, Run, Spec, Tier};
use serde_json::{Value, json};

pub const NAME: &str = "more";

pub struct More(Vec<Spec>, String);

impl More {
    pub fn split(specs: Vec<Spec>, rare: &[(&str, &str)]) -> (Vec<Spec>, Self) {
        let (hidden, mut shown): (Vec<Spec>, Vec<Spec>) = specs.into_iter().partition(|s| rare.iter().any(|r| r.0 == s.name));
        let hints: Vec<String> = rare.iter().filter(|r| hidden.iter().any(|s| s.name == r.0)).map(|r| format!("{}: {}", r.0, r.1)).collect();
        let more = More(hidden, hints.join("; "));
        if !more.0.is_empty() { shown.push(more.spec()) }
        (shown, more)
    }
}

pub fn real(c: &Call) -> Call {
    let Some(tool) = c.args["tool"].as_str().filter(|_| c.name == NAME) else { return c.clone() };
    let mut args = c.args.clone();
    while args["tool"] == tool {
        let Some(given) = args.as_object_mut() else { break };
        given.remove("tool");
        if given.len() == 1 && let Some(inner) = given.get("args").filter(|a| a.is_object()) { args = inner.clone() }
    }
    if args.as_object().is_none_or(|a| a.is_empty()) && c.args["args"].is_null() { return c.clone() }
    Call { id: c.id.clone(), name: tool.into(), args }
}

impl DynTool for More {
    fn spec(&self) -> Spec {
        Spec { name: NAME.into(), desc: format!("Use another tool. Without args it says what the tool takes. {}.", self.1),
            schema: json!({"type":"object","properties":{"tool":{"enum":self.0.iter().map(|s| &s.name).collect::<Vec<_>>()},"args":{"type":"object"}},"required":["tool"]}) }
    }
    fn reads(&self, _: &Value) -> bool { true }
    fn prepare(&self, args: Value, _: &Ctx) -> Result<(Tier, String, Run)> {
        let s = self.0.iter().find(|s| Some(s.name.as_str()) == args["tool"].as_str()).ok_or_else(|| anyhow::anyhow!("no such tool; there is {}", self.1))?;
        let text = format!("{}: {} args: {}", s.name, s.desc, s.schema);
        Ok((Tier::Auto, "looking for a way".into(), Box::pin(async move { Ok(text.into()) })))
    }
}
