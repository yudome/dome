use std::fmt;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Safety {
    Safe,
    Confirm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    String,
    Integer,
    Number,
    Boolean,
    Object,
    Array,
    Any,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    pub name: String,
    pub schema: String,
    pub kind: ArgKind,
    pub optional: bool,
    pub values: Vec<String>,
    pub safe_values: Vec<String>,
    pub confirm_values: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub summary: String,
    pub args: Vec<Arg>,
    pub safety: Safety,
}

impl Command {
    pub fn effective_safety(&self, args: &Value) -> Safety {
        let Some(object) = args.as_object() else {
            return self.safety;
        };
        let mut override_safety = None;
        for arg in &self.args {
            let Some(text) = object.get(&arg.name).and_then(Value::as_str) else {
                continue;
            };
            if arg.confirm_values.iter().any(|value| value == text) {
                return Safety::Confirm;
            }
            if arg.safe_values.iter().any(|value| value == text) {
                override_safety = Some(Safety::Safe);
            }
        }
        override_safety.unwrap_or(self.safety)
    }

    pub fn describe(&self, args: &Value) -> String {
        let summary = self.summary.trim().trim_end_matches(['.', '?']);
        let base = if summary.is_empty() {
            self.name.as_str()
        } else {
            summary
        };
        let mut details = Vec::new();
        if let Some(object) = args.as_object() {
            for arg in &self.args {
                let Some(value) = object.get(&arg.name) else {
                    continue;
                };
                let text = match value {
                    Value::Null => continue,
                    Value::Bool(true) if arg.kind == ArgKind::Boolean => continue,
                    Value::Bool(false) if arg.kind == ArgKind::Boolean => {
                        format!("{} off", arg.name)
                    }
                    Value::String(text) => {
                        let text = text.trim();
                        if text.is_empty() {
                            continue;
                        }
                        text.to_owned()
                    }
                    other => other.to_string(),
                };
                details.push(text);
            }
        }
        if details.is_empty() {
            base.to_owned()
        } else {
            format!("{base}: {}", details.join(", "))
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogError(pub String);

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CatalogError {}

fn err(message: impl Into<String>) -> CatalogError {
    CatalogError(message.into())
}

fn parse_number(text: &str) -> Option<f64> {
    let value = text.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn parse_arg(name: &str, schema: &str) -> Result<Arg, CatalogError> {
    let (body, optional) = match schema.strip_suffix('?') {
        Some(body) => (body, true),
        None => (schema, false),
    };
    let mut parts = body.split(':');
    let kind = match parts.next().unwrap_or("") {
        "string" => ArgKind::String,
        "integer" => ArgKind::Integer,
        "number" => ArgKind::Number,
        "boolean" => ArgKind::Boolean,
        "object" => ArgKind::Object,
        "array" => ArgKind::Array,
        "any" => ArgKind::Any,
        other => return Err(err(format!("arg {name}: unknown kind {other:?}"))),
    };
    let mut arg = Arg {
        name: name.to_owned(),
        schema: schema.to_owned(),
        kind,
        optional,
        values: Vec::new(),
        safe_values: Vec::new(),
        confirm_values: Vec::new(),
        min: None,
        max: None,
    };
    for part in parts.filter(|part| !part.is_empty()) {
        if let Some(range) = part.strip_prefix(">=") {
            arg.min = Some(parse_number(range).ok_or_else(|| err(format!("arg {name}: bad range {part:?}")))?);
        } else if let Some(range) = part.strip_prefix("<=") {
            arg.max = Some(parse_number(range).ok_or_else(|| err(format!("arg {name}: bad range {part:?}")))?);
        } else if let Some((min, max)) = part.split_once("..") {
            arg.min = Some(parse_number(min).ok_or_else(|| err(format!("arg {name}: bad range {part:?}")))?);
            arg.max = Some(parse_number(max).ok_or_else(|| err(format!("arg {name}: bad range {part:?}")))?);
        } else if kind == ArgKind::String {
            for item in part.split('|') {
                let (value, marked) = match item.rsplit_once('=') {
                    Some((value, "confirm")) => (value, Some(Safety::Confirm)),
                    Some((value, "safe")) => (value, Some(Safety::Safe)),
                    _ => (item, None),
                };
                if value.is_empty() {
                    return Err(err(format!("arg {name}: empty enum value")));
                }
                arg.values.push(value.to_owned());
                if marked == Some(Safety::Confirm) {
                    arg.confirm_values.push(value.to_owned());
                } else if marked == Some(Safety::Safe) {
                    arg.safe_values.push(value.to_owned());
                }
            }
        } else {
            return Err(err(format!("arg {name}: unknown schema part {part:?}")));
        }
    }
    Ok(arg)
}

impl Catalog {
    pub fn from_json(value: &Value) -> Result<Self, CatalogError> {
        let list = value
            .get("catalog")
            .and_then(Value::as_array)
            .or_else(|| value.as_array())
            .ok_or_else(|| err("catalog must be an array"))?;
        let mut commands = Vec::with_capacity(list.len());
        for (index, item) in list.iter().enumerate() {
            let Some(object) = item.as_object() else {
                return Err(err(format!("catalog[{index}] is not an object")));
            };
            if object.get("hidden").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .ok_or_else(|| err(format!("catalog[{index}] missing name")))?;
            if !valid_name(name) {
                return Err(err(format!("catalog[{index}] invalid name {name:?}")));
            }
            let summary = object
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let safety = match object.get("safety").and_then(Value::as_str) {
                Some("safe") => Safety::Safe,
                Some("confirm") => Safety::Confirm,
                other => return Err(err(format!("{name}: invalid safety {other:?}"))),
            };
            let mut args = Vec::new();
            if let Some(specs) = object.get("args").and_then(Value::as_object) {
                for (arg_name, schema) in specs {
                    let schema = schema
                        .as_str()
                        .ok_or_else(|| err(format!("{name}.{arg_name}: schema must be a string")))?;
                    args.push(parse_arg(arg_name, schema)?);
                }
            }
            args.sort_by(|left, right| left.name.cmp(&right.name));
            commands.push(Command {
                name: name.to_owned(),
                summary: summary
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(120)
                    .collect(),
                args,
                safety,
            });
        }
        commands.sort_by(|left, right| left.name.cmp(&right.name));
        commands.dedup_by(|left, right| left.name == right.name);
        Ok(Self { commands })
    }

    pub fn parse_json(text: &str) -> Result<Self, CatalogError> {
        let value: Value = serde_json::from_str(text).map_err(|error| err(error.to_string()))?;
        Self::from_json(&value)
    }

    pub fn command(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|command| command.name == name)
    }

    pub fn safety(&self, name: &str) -> Option<Safety> {
        self.command(name).map(|command| command.safety)
    }

    pub fn effective_safety(&self, name: &str, args: &Value) -> Option<Safety> {
        self.command(name)
            .map(|command| command.effective_safety(args))
    }

    pub fn effective_safety_json(&self, name: &str, args_json: &str) -> Option<Safety> {
        let command = self.command(name)?;
        Some(
            serde_json::from_str::<Value>(args_json)
                .map(|value| command.effective_safety(&value))
                .unwrap_or(command.safety),
        )
    }

    pub fn describe(&self, name: &str, args_json: &str) -> Option<String> {
        let command = self.command(name)?;
        let args = serde_json::from_str::<Value>(args_json).ok()?;
        Some(command.describe(&args))
    }

    pub fn validate(&self, name: &str, args_json: &str) -> Result<Value, String> {
        let command = self
            .command(name)
            .ok_or_else(|| format!("unknown daemon command: {name}"))?;
        let value: Value = serde_json::from_str(args_json)
            .map_err(|error| format!("invalid daemon args: {error}"))?;
        validate_command(command, &value)?;
        Ok(value)
    }

    pub fn validate_value(&self, name: &str, value: &Value) -> Result<(), String> {
        let command = self
            .command(name)
            .ok_or_else(|| format!("unknown daemon command: {name}"))?;
        validate_command(command, value)
    }

    pub fn prompt_section(&self) -> String {
        if self.commands.is_empty() {
            return String::new();
        }
        let mut out = String::from("DAEMON COMMANDS (action: daemon NAME {json-args}; include every required arg; ? means optional):\n");
        let mut provider = "";
        for command in &self.commands {
            let (group, _) = command.name.split_once('.').unwrap_or(("", &command.name));
            if group != provider {
                provider = group;
                out.push_str(group);
                out.push_str(":\n");
            }
            out.push_str("  ");
            out.push_str(&command.name);
            if !command.args.is_empty() {
                out.push_str(" {");
                for (index, arg) in command.args.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&arg.name);
                    out.push(':');
                    out.push_str(&arg.schema);
                }
                out.push('}');
            }
            if !command.summary.is_empty() {
                out.push(' ');
                out.push_str(&command.summary);
            }
            if command.safety == Safety::Confirm {
                out.push_str(" [confirm]");
            }
            out.push('\n');
        }
        out
    }

    pub fn grammar_names(&self) -> Option<String> {
        if self.commands.is_empty() {
            return None;
        }
        let names = self
            .commands
            .iter()
            .map(|command| format!("\"{}\"", command.name.replace('\\', "\\\\").replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(" | ");
        Some(names)
    }
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let valid_char = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.');
    valid_char(first) && chars.all(valid_char) && name.contains('.') && !name.starts_with('.') && !name.ends_with('.')
}

fn validate_command(command: &Command, value: &Value) -> Result<(), String> {
    let Some(object) = value.as_object() else {
        return Err("daemon args must be a JSON object".to_owned());
    };
    for key in object.keys() {
        if !command.args.iter().any(|arg| arg.name == *key) {
            return Err(format!("{}: unknown arg {key}", command.name));
        }
    }
    for arg in &command.args {
        let Some(value) = object.get(&arg.name) else {
            if arg.optional {
                continue;
            }
            return Err(format!("{}: missing arg {}", command.name, arg.name));
        };
        let kind_ok = match arg.kind {
            ArgKind::String => value.is_string(),
            ArgKind::Integer => value.as_i64().is_some() || value.as_u64().is_some(),
            ArgKind::Number => value.as_f64().is_some_and(f64::is_finite),
            ArgKind::Boolean => value.is_boolean(),
            ArgKind::Object => value.is_object(),
            ArgKind::Array => value.is_array(),
            ArgKind::Any => true,
        };
        if !kind_ok {
            return Err(format!("{}: arg {} expects {:?}", command.name, arg.name, arg.kind));
        }
        if !arg.values.is_empty() {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: arg {} expects a string enum", command.name, arg.name))?;
            if !arg.values.iter().any(|allowed| allowed == text) {
                return Err(format!("{}: arg {} not in enum", command.name, arg.name));
            }
        }
        if arg.min.is_some() || arg.max.is_some() {
            let number = value
                .as_f64()
                .ok_or_else(|| format!("{}: arg {} expects a number", command.name, arg.name))?;
            if let Some(min) = arg.min
                && number < min
            {
                return Err(format!("{}: arg {} below {min}", command.name, arg.name));
            }
            if let Some(max) = arg.max
                && number > max
            {
                return Err(format!("{}: arg {} above {max}", command.name, arg.name));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_enum_confirm_values_and_ranges() {
        let catalog = Catalog::from_json(&json!({
            "catalog": [
                {"name": "network.dns", "summary": "DNS", "args": {"action": "string:show|set=confirm|reset=confirm", "server": "string"}, "safety": "confirm"},
                {"name": "vms.config", "summary": "VM config", "args": {"cores": "integer:1..32", "mem": "integer:>=512"}, "safety": "confirm"}
            ]
        }))
        .unwrap();
        let dns = catalog.command("network.dns").unwrap();
        let action = dns.args.iter().find(|arg| arg.name == "action").unwrap();
        assert_eq!(action.values, vec!["show", "set", "reset"]);
        assert_eq!(action.confirm_values, vec!["set", "reset"]);
        assert!(catalog.validate("vms.config", r#"{"cores":4,"mem":2048}"#).is_ok());
        assert!(catalog.validate("vms.config", r#"{"cores":0,"mem":2048}"#).is_err());
        assert!(catalog.validate("vms.config", r#"{"cores":4,"mem":100}"#).is_err());
    }

    #[test]
    fn enum_values_override_command_safety() {
        let catalog = Catalog::from_json(&json!({
            "catalog": [
                {"name": "network.dns", "summary": "DNS", "args": {"action": "string:show=safe|set=confirm|reset=confirm", "server": "string"}, "safety": "safe"},
                {"name": "disk.purge", "summary": "Purge", "args": {"mode": "string:dry=safe|live=confirm"}, "safety": "confirm"}
            ]
        }))
        .unwrap();
        let dns = catalog.command("network.dns").unwrap();
        let action = dns.args.iter().find(|arg| arg.name == "action").unwrap();
        assert_eq!(action.safe_values, vec!["show"]);
        assert_eq!(action.confirm_values, vec!["set", "reset"]);
        assert_eq!(
            catalog.effective_safety_json("network.dns", r#"{"action":"show","server":"x"}"#),
            Some(Safety::Safe)
        );
        assert_eq!(
            catalog.effective_safety_json("network.dns", r#"{"action":"set","server":"x"}"#),
            Some(Safety::Confirm)
        );
        assert_eq!(
            catalog.effective_safety_json("network.dns", r#"{"action":"reset","server":"x"}"#),
            Some(Safety::Confirm)
        );
        assert_eq!(
            catalog.effective_safety_json("disk.purge", r#"{"mode":"dry"}"#),
            Some(Safety::Safe)
        );
        assert_eq!(
            catalog.effective_safety_json("disk.purge", r#"{"mode":"live"}"#),
            Some(Safety::Confirm)
        );
    }

    #[test]
    fn optional_args_may_be_omitted_and_describe_is_readable() {
        let catalog = Catalog::from_json(&json!({
            "catalog": [
                {
                    "name": "audio.volume",
                    "summary": "Set the volume of the default output or a node",
                    "args": {"id": "integer?", "level": "number:0..1"},
                    "safety": "safe"
                },
                {
                    "name": "notifications.dismissAll",
                    "summary": "Dismiss every notification",
                    "args": {"dismissAll": "boolean"},
                    "safety": "confirm"
                },
                {
                    "name": "disk.delete",
                    "summary": "Delete a path permanently",
                    "args": {"path": "string"},
                    "safety": "confirm"
                }
            ]
        }))
        .unwrap();
        assert!(catalog.validate("audio.volume", r#"{"level":0.3}"#).is_ok());
        assert!(catalog.validate("audio.volume", r#"{"id":8,"level":0.3}"#).is_ok());
        assert!(catalog.validate("audio.volume", r#"{"id":"8","level":0.3}"#).is_err());
        assert!(catalog.validate("audio.volume", r#"{"id":8}"#).is_err());
        assert!(
            catalog
                .prompt_section()
                .contains("audio.volume {id:integer?,level:number:0..1}")
        );
        assert_eq!(
            catalog
                .describe("notifications.dismissAll", r#"{"dismissAll":true}"#)
                .as_deref(),
            Some("Dismiss every notification")
        );
        assert_eq!(
            catalog
                .describe("disk.delete", r#"{"path":"/tmp/x"}"#)
                .as_deref(),
            Some("Delete a path permanently: /tmp/x")
        );
        assert_eq!(
            catalog
                .describe("audio.volume", r#"{"level":0.3}"#)
                .as_deref(),
            Some("Set the volume of the default output or a node: 0.3")
        );
    }

    #[test]
    fn parses_catalog_and_validates_args() {
        let catalog = Catalog::from_json(&json!({
            "catalog": [
                {
                    "name": "audio.volume",
                    "summary": "Set a node volume",
                    "args": {"id": "integer", "level": "number:0..1"},
                    "safety": "safe"
                },
                {
                    "name": "disk.move",
                    "summary": "Move a file or folder",
                    "args": {"from": "string", "to": "string"},
                    "safety": "confirm"
                },
                {
                    "name": "system.keepAwake",
                    "summary": "Set the awake mode",
                    "args": {"keepAwake": "string:off|auto|on"},
                    "safety": "safe"
                },
                {
                    "name": "network.inject",
                    "summary": "Hidden test only",
                    "args": {},
                    "safety": "safe",
                    "hidden": true
                }
            ]
        }))
        .unwrap();
        assert!(catalog.command("network.inject").is_none());
        assert_eq!(catalog.safety("disk.move"), Some(Safety::Confirm));
        assert!(catalog.validate("audio.volume", r#"{"id":1,"level":0.3}"#).is_ok());
        assert!(catalog.validate("audio.volume", r#"{"id":"1","level":0.3}"#).is_err());
        assert!(catalog.validate("audio.volume", r#"{"id":1,"level":1.3}"#).is_err());
        assert!(catalog.validate("audio.volume", r#"{"id":1}"#).is_err());
        assert!(catalog.validate("audio.volume", r#"{"id":1,"level":0.3,"x":2}"#).is_err());
        assert!(catalog.validate("system.keepAwake", r#"{"keepAwake":"auto"}"#).is_ok());
        assert!(catalog.validate("system.keepAwake", r#"{"keepAwake":"maybe"}"#).is_err());
        assert!(catalog.validate("missing.command", r#"{}"#).is_err());
    }

    #[test]
    fn prompt_is_grouped_sorted_and_marks_confirm() {
        let catalog = Catalog::from_json(&json!([
            {"name": "workspaces.focus", "summary": "Focus a workspace slot", "args": {"focus": "integer"}, "safety": "safe"},
            {"name": "apps.open", "summary": "Launch an app", "args": {"open": "string"}, "safety": "safe"},
            {"name": "disk.trash", "summary": "Move to trash", "args": {"path": "string"}, "safety": "confirm"}
        ]))
        .unwrap();
        let section = catalog.prompt_section();
        let apps = section.find("apps:").unwrap();
        let disk = section.find("disk:").unwrap();
        let workspaces = section.find("workspaces:").unwrap();
        assert!(apps < disk && disk < workspaces);
        assert!(section.contains("  disk.trash {path:string} Move to trash [confirm]"));
        assert!(!section.contains("  audio.volume"));
    }
}
