use dome_core::{agent::SAY, Call, Msg, Spec, Turn, serde_json::{self, Value, json}};

fn speaks(tools: &[Spec]) -> bool { tools.iter().any(|t| t.name == SAY) }

pub fn sys(sys: &str, tools: &[Spec]) -> String {
    let list: Vec<String> = tools.iter().map(|t| json!({"tool": t.name, "about": t.desc, "args": t.schema}).to_string()).collect();
    let talk = if speaks(tools) { "To talk to the user, use the tool say." } else { r#"To talk to the user, which ends your turn: {"say":"text"}"# };
    format!("{sys}\n\nAnswer with one JSON object and nothing else.\nTo use a tool: {{\"tool\":\"name\",\"args\":{{}}}}\n{talk}\nTools:\n{}", list.join("\n"))
}

pub fn history(hist: &[Msg]) -> Vec<Msg> {
    hist.iter().map(|m| match m {
        Msg::User(t) => Msg::User(t.clone()),
        Msg::Tool { name, out, .. } => Msg::User(json!({"result_of": name, "out": out}).to_string()),
        Msg::Assistant(t) => Msg::Assistant(Turn { text: match t.calls.first() {
            Some(_) => t.calls.iter().map(|c| json!({"tool": c.name, "args": c.args}).to_string()).collect::<Vec<_>>().join("\n"),
            None => json!({"say": t.text}).to_string(),
        }, ..Default::default() }),
    }).collect()
}

pub fn read(text: &str, tools: &[Spec], id: usize) -> Result<Turn, String> {
    let at = text.find('{').ok_or("there was no JSON object")?;
    let v: Value = serde_json::Deserializer::from_str(&text[at..]).into_iter().next().ok_or("there was no JSON object")?.map_err(|e| format!("the JSON does not parse: {e}"))?;
    if let Some(say) = v["say"].as_str().filter(|_| speaks(tools)) { return Ok(Turn { calls: vec![Call { id: format!("j{id}"), name: SAY.into(), args: json!({"text": say, "about": "asked_for"}) }], ..Default::default() }) }
    if let Some(say) = v["say"].as_str() { return Ok(Turn { text: say.into(), ..Default::default() }) }
    let name = v["tool"].as_str().ok_or("give either tool or say")?;
    let spec = tools.iter().find(|t| t.name == name).ok_or_else(|| format!("there is no tool {name}"))?;
    let args = match &v["args"] { Value::Null => json!({}), a => a.clone() };
    check(&spec.schema, &args, "args")?;
    Ok(Turn { calls: vec![Call { id: format!("j{id}"), name: name.into(), args }], ..Default::default() })
}

pub fn check(schema: &Value, v: &Value, at: &str) -> Result<(), String> {
    if let Some(all) = schema["enum"].as_array() && !all.contains(v) { return Err(format!("{at} must be one of {}", Value::from(all.clone()))) }
    let fits = |t: &str| match t { "object" => v.is_object(), "array" => v.is_array(), "string" => v.is_string(), "boolean" => v.is_boolean(), "integer" => v.as_i64().is_some() || v.as_u64().is_some(), "number" => v.is_number(), "null" => v.is_null(), _ => true };
    match &schema["type"] {
        Value::String(t) if !fits(t) => return Err(format!("{at} must be {t}")),
        Value::Array(ts) if !ts.iter().filter_map(Value::as_str).any(fits) => return Err(format!("{at} has the wrong type")),
        _ => {}
    }
    if let Some(m) = v.as_object() {
        for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) { if !m.contains_key(r) { return Err(format!("{at}.{r} is missing")) } }
        for (k, x) in m { if let Some(s) = schema["properties"].get(k) { check(s, x, &format!("{at}.{k}"))? } }
    }
    for (i, x) in v.as_array().into_iter().flatten().enumerate() { if schema["items"].is_object() { check(&schema["items"], x, &format!("{at}[{i}]"))? } }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_a_say_tool_every_answer_goes_through_it() {
        let say = [Spec { name: SAY.into(), desc: String::new(), schema: json!({"type": "object"}) }];
        assert!(sys("", &say).contains("use the tool say") && sys("", &[]).contains(r#"{"say":"text"}"#));
        let t = read(r#"{"say":"hi"}"#, &say, 1).unwrap();
        assert_eq!((t.text.as_str(), t.calls[0].name.as_str(), &t.calls[0].args["text"]), ("", SAY, &json!("hi")));
        assert_eq!(read(r#"{"say":"hi"}"#, &[], 1).unwrap().text, "hi");
    }
}
