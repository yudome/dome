use crate::{Error, Result};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { String, Integer, Number, Boolean, Object, Array, Any }

#[derive(Clone, Debug, PartialEq)]
pub struct Arg { pub kind: Kind, pub optional: bool, pub values: Vec<(String, Option<bool>)>, pub min: Option<f64>, pub max: Option<f64> }

#[derive(Clone, Debug, PartialEq)]
pub struct Command { pub target: String, pub method: String, pub summary: String, pub args: BTreeMap<String, Arg>, pub confirm: bool, pub reads: bool }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog { pub commands: BTreeMap<String, Command>, pub rejected: BTreeMap<String, String> }

impl Arg {
    fn parse(text: &str) -> std::result::Result<Arg, String> {
        let (text, optional) = text.strip_suffix('?').map_or((text, false), |t| (t, true));
        let (kind, rule) = text.split_once(':').map_or((text, None), |(k, r)| (k, Some(r)));
        let kind = match kind {
            "string" => Kind::String, "integer" => Kind::Integer, "number" => Kind::Number, "boolean" => Kind::Boolean,
            "object" => Kind::Object, "array" => Kind::Array, "any" => Kind::Any, k => return Err(format!("unknown kind {k:?}")),
        };
        let mut a = Arg { kind, optional, values: vec![], min: None, max: None };
        let Some(rule) = rule else { return Ok(a) };
        let num = |t: &str| t.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("bad bound {t:?}"));
        match kind {
            Kind::String => for v in rule.split('|') {
                let (v, mark) = match v.split_once('=') {
                    None => (v, None), Some((v, "confirm")) => (v, Some(true)), Some((v, "safe")) => (v, Some(false)),
                    Some((_, m)) => return Err(format!("unknown rule {m:?}")),
                };
                if v.is_empty() || a.values.iter().any(|(x, _)| x == v) { return Err(format!("bad value in {rule:?}")) }
                a.values.push((v.into(), mark));
            },
            Kind::Integer | Kind::Number => {
                if let Some(n) = rule.strip_prefix(">=") { a.min = Some(num(n)?) }
                else if let Some(n) = rule.strip_prefix("<=") { a.max = Some(num(n)?) }
                else if let Some((l, h)) = rule.split_once("..") { (a.min, a.max) = (Some(num(l)?), Some(num(h)?)) }
                else { return Err(format!("unknown range {rule:?}")) }
            }
            _ => return Err(format!("unexpected rule {rule:?}")),
        }
        Ok(a)
    }

    fn check(&self, v: &Value) -> std::result::Result<(), String> {
        let fits = match self.kind {
            Kind::String => v.is_string(), Kind::Integer => v.is_i64() || v.is_u64(), Kind::Number => v.is_number(), Kind::Boolean => v.is_boolean(),
            Kind::Object => v.is_object(), Kind::Array => v.is_array(), Kind::Any => !v.is_null(),
        };
        if !fits { return Err(format!("needs {}", self.describe())) }
        let listed = self.values.is_empty() || v.as_str().is_some_and(|s| self.values.iter().any(|(x, _)| x == s));
        let ranged = v.as_f64().is_none_or(|n| self.min.is_none_or(|m| n >= m) && self.max.is_none_or(|m| n <= m));
        if listed && ranged { Ok(()) } else { Err(format!("needs {}", self.describe())) }
    }

    fn describe(&self) -> String {
        let mut s = format!("{:?}", self.kind).to_lowercase();
        if !self.values.is_empty() { s += &format!(" {}", self.values.iter().map(|v| v.0.as_str()).collect::<Vec<_>>().join("|")) }
        if let Some(m) = self.min { s += &format!(" >={m}") }
        if let Some(m) = self.max { s += &format!(" <={m}") }
        s
    }
}

impl Command {
    fn parse(v: &Value) -> std::result::Result<Option<Command>, String> {
        let hidden = v["hidden"].as_bool().ok_or("no hidden flag")?;
        if hidden { return Ok(None) }
        let (target, method) = v["name"].as_str().and_then(|n| n.split_once('.')).filter(|(t, m)| !t.is_empty() && !m.is_empty()).ok_or("name is not target.method")?;
        let confirm = match v["safety"].as_str() { Some("safe") => false, Some("confirm") => true, s => return Err(format!("unknown safety {s:?}")) };
        let mut args = BTreeMap::new();
        for (k, a) in v["args"].as_object().ok_or("args is not an object")? {
            args.insert(k.clone(), Arg::parse(a.as_str().ok_or("arg is not text")?).map_err(|e| format!("{k}: {e}"))?);
        }
        Ok(Some(Command { target: target.into(), method: method.into(), summary: v["summary"].as_str().unwrap_or("").into(), args, confirm, reads: v["reads"] == true }))
    }

    pub fn name(&self) -> String { format!("{}.{}", self.target, self.method) }

    pub fn wants_flag(&self) -> bool { self.confirm && self.args.get("confirm").is_some_and(|a| a.kind == Kind::Boolean) }

    pub fn check(&self, args: &Value) -> Result<()> {
        let bad = |e: String| Error::Invalid(format!("{}: {e}", self.name()));
        let m = args.as_object().ok_or_else(|| bad("arguments must be an object".into()))?;
        if let Some(k) = m.keys().find(|k| !self.args.contains_key(*k)) { return Err(bad(format!("unknown argument {k}, it takes {}", self.args.keys().cloned().collect::<Vec<_>>().join(", ")))) }
        for (k, a) in &self.args {
            match m.get(k) {
                Some(v) => a.check(v).map_err(|e| bad(format!("{k} {e}")))?,
                None if a.optional => {}
                None => return Err(bad(format!("missing {k}: {}", a.describe()))),
            }
        }
        Ok(())
    }

    pub fn needs_confirm(&self, args: &Value) -> bool {
        let marks: Vec<bool> = self.args.iter().filter_map(|(k, a)| {
            let v = args.get(k)?.as_str()?;
            a.values.iter().find(|(x, _)| x == v)?.1
        }).collect();
        if marks.is_empty() { self.confirm } else { marks.contains(&true) }
    }

    pub fn help(&self) -> Value {
        let args: Map<String, Value> = self.args.iter().filter(|(k, _)| !(self.wants_flag() && *k == "confirm"))
            .map(|(k, a)| (k.clone(), json!(format!("{}{}", a.describe(), if a.optional { ", optional" } else { "" })))).collect();
        json!({"name": self.name(), "does": self.summary, "args": args})
    }
}

impl Catalog {
    pub fn parse(v: &Value) -> Result<Catalog> {
        let mut c = Catalog::default();
        for e in v.as_array().ok_or_else(|| Error::Protocol("catalogue is not a list".into()))? {
            match Command::parse(e) {
                Ok(Some(cmd)) => { c.commands.insert(cmd.name(), cmd); }
                Ok(None) => {}
                Err(why) => { c.rejected.insert(e["name"].as_str().unwrap_or("?").into(), why); }
            }
        }
        Ok(c)
    }
}
