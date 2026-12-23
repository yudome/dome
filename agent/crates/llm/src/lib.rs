pub mod models;
use dome_core::{Msg, Result, Spec, Turn, Call, Model};
use futures::{StreamExt, future::BoxFuture};
use genai::{Client, ModelIden, ServiceTarget, adapter::AdapterKind,
    chat::{ChatMessage, ChatOptions, ChatRequest, ChatStreamEvent, ContentPart, MessageContent, ReasoningEffort, Tool, ToolCall, ToolChoice, ToolResponse},
    resolver::{AuthData, Endpoint, ServiceTargetResolver}};
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Config {
    pub name: String,
    pub reasoning: Option<String>,
    pub endpoint: Option<String>,
    pub key_env: Option<String>,
    pub max_tokens: Option<u32>,
}

pub struct Llm { client: Client, cfg: Config, opts: ChatOptions, fast: bool }

impl Llm {
    pub fn new(cfg: Config) -> Result<Self> {
        let mut b = Client::builder();
        if let Some(ep) = cfg.endpoint.clone() {
            let key = cfg.key_env.clone();
            b = b.with_service_target_resolver(ServiceTargetResolver::from_resolver_fn(move |t: ServiceTarget| {
                Ok(ServiceTarget {
                    endpoint: Endpoint::from_owned(ep.clone()),
                    auth: key.clone().map(AuthData::from_env).unwrap_or_else(|| AuthData::from_single("none")),
                    model: ModelIden::new(AdapterKind::OpenAI, t.model.model_name),
                })
            }));
        }
        let mut opts = ChatOptions::default().with_capture_tool_calls(true).with_capture_content(true)
            .with_capture_reasoning_content(true).with_capture_usage(true).with_normalize_reasoning_content(true);
        if let Some(r) = cfg.reasoning.as_deref() {
            opts = opts.with_reasoning_effort(ReasoningEffort::from_keyword(r).ok_or_else(|| anyhow::anyhow!("unknown reasoning level {r}"))?);
        }
        if let Some(m) = cfg.max_tokens { opts = opts.with_max_tokens(m) }
        if go(cfg.endpoint.as_deref()) {
            opts = opts.with_extra_headers([("x-opencode-session".to_string(), format!("dome-{}", std::process::id()))]);
        }
        Ok(Llm { client: b.build()?, cfg, opts, fast: false })
    }

    pub fn deciding(mut self, on: bool) -> Self {
        if on {
            self.opts = self.opts.with_reasoning_effort(ReasoningEffort::Zero).with_tool_choice(ToolChoice::Required);
            if go(self.cfg.endpoint.as_deref()) {
                self.opts = self.opts.with_extra_body(serde_json::json!({"thinking": {"type": "disabled"}}));
            }
            self.fast = true;
        }
        self
    }

    async fn stream(&self, req: ChatRequest, on_text: &(dyn Fn(&str) + Sync)) -> Result<Turn> {
        let mut s = self.client.exec_chat_stream(&self.cfg.name, req, Some(&self.opts)).await?.stream;
        let mut t = Turn::default();
        while let Some(ev) = s.next().await {
            match ev? {
                ChatStreamEvent::Chunk(c) => { on_text(&c.content); t.text.push_str(&c.content) }
                ChatStreamEvent::End(end) => {
                    t.reasoning = end.captured_reasoning_content;
                    if let Some(u) = &end.captured_usage {
                        t.tokens = (u.prompt_tokens.unwrap_or(0) as u32, u.completion_tokens.unwrap_or(0) as u32);
                    }
                    for p in end.captured_content.map(|c| c.into_parts()).unwrap_or_default() {
                        match p {
                            ContentPart::ToolCall(c) => t.calls.push(Call { id: c.call_id, name: c.fn_name, args: c.fn_arguments }),
                            ContentPart::ThoughtSignature(x) => t.thoughts.push(x),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(t)
    }
}

pub fn to_genai(sys: &str, hist: &[Msg], tools: &[Spec]) -> ChatRequest {
    let mut msgs = vec![];
    for m in hist {
        msgs.push(match m {
            Msg::User(t) => ChatMessage::user(t.as_str()),
            Msg::Shot(i) => ChatMessage::user(MessageContent::from_parts(vec![
                ContentPart::from_text("screenshot:"),
                ContentPart::from_binary_base64(i.mime.clone(), i.b64.as_str(), None)])),
            Msg::Tool { id, name, out } => ChatMessage::from(ToolResponse::new(id.clone(), out.clone()).with_fn_name(name.clone())),
            Msg::Assistant(t) => {
                let calls: Vec<ToolCall> = t.calls.iter().map(|c| ToolCall {
                    call_id: c.id.clone(), fn_name: c.name.clone(), fn_arguments: c.args.clone(), thought_signatures: None,
                }).collect();
                let mut parts = vec![];
                if !t.text.is_empty() { parts.push(ContentPart::from_text(t.text.clone())) }
                parts.extend(t.thoughts.iter().cloned().map(ContentPart::ThoughtSignature));
                parts.extend(calls.into_iter().map(ContentPart::ToolCall));
                ChatMessage::assistant(MessageContent::from_parts(parts)).with_reasoning_content(t.reasoning.clone())
            }
        });
    }
    ChatRequest::new(msgs).with_system(sys).with_tools(tools.iter().map(|s|
        Tool::new(s.name.clone()).with_description(s.desc.clone()).with_schema(s.schema.clone())))
}

impl Model for Llm {
    fn decides(&self) -> bool { self.fast }

    fn turn<'a>(&'a self, sys: &'a str, hist: &'a [Msg], tools: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync))
        -> BoxFuture<'a, Result<Turn>> {
        Box::pin(async move { self.stream(to_genai(sys, hist, tools), on_text).await })
    }
}

fn go(endpoint: Option<&str>) -> bool { endpoint.is_some_and(|e| e.contains("opencode.ai/")) }

#[cfg(test)]
mod tests {
    use super::*;
    use dome_core::Img;
    use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

    async fn mock() -> (String, tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/", l.local_addr().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut n = 0;
            loop {
                let (mut c, _) = l.accept().await.unwrap();
                let mut buf = vec![0u8; 1 << 20];
                let mut len = 0;
                let body = loop {
                    len += c.read(&mut buf[len..]).await.unwrap();
                    let s = String::from_utf8_lossy(&buf[..len]).to_string();
                    if let Some((h, b)) = s.split_once("\r\n\r\n") {
                        let cl: usize = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap();
                        if b.len() >= cl { break b.to_string() }
                    }
                };
                tx.send(serde_json::from_str(&body).unwrap()).unwrap();
                let chunks: Vec<String> = if n == 0 { vec![
                    r#"{"choices":[{"index":0,"delta":{"reasoning_content":"think"}}]}"#.into(),
                    r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"open","arguments":"{\"target\":"}}]}}]}"#.into(),
                    r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.png\"}"}}]}}]}"#.into(),
                    r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#.into(),
                ] } else { vec![
                    r#"{"choices":[{"index":0,"delta":{"content":"Opened "}}]}"#.into(),
                    r#"{"choices":[{"index":0,"delta":{"content":"it."}}]}"#.into(),
                    r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#.into(),
                ] };
                n += 1;
                let sse: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect::<String>() + "data: [DONE]\n\n";
                let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}", sse.len());
                c.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        (url, rx)
    }

    #[tokio::test]
    async fn decide_mode_forces_a_tool_call_without_thinking() {
        let (url, mut rx) = mock().await;
        let m = Llm::new(Config { name: "deepseek-v4.1-flash".into(), endpoint: Some(url), reasoning: Some("high".into()), ..Default::default() }).unwrap().deciding(true);
        m.turn("sys", &[Msg::User("hi".into())], &[], &|_| {}).await.unwrap();
        let req = rx.recv().await.unwrap();
        println!("sent: tool_choice={} reasoning_effort={} thinking={}", req["tool_choice"], req["reasoning_effort"], req["thinking"]);
        assert_eq!((&req["tool_choice"], &req["reasoning_effort"]), (&"required".into(), &"none".into()));
    }

    #[tokio::test]
    async fn streams_tool_calls_and_text_from_openai_compatible_endpoint() {
        let (url, mut rx) = mock().await;
        let m = Llm::new(Config { name: "test-model".into(), endpoint: Some(url), reasoning: Some("medium".into()), ..Default::default() }).unwrap();
        let spec = Spec { name: "open".into(), desc: "open a path".into(), schema: serde_json::json!({"type":"object","properties":{"target":{"type":"string"}}}) };
        let mut hist = vec![Msg::User("open a.png".into())];
        let t = m.turn("sys", &hist, std::slice::from_ref(&spec), &|_| {}).await.unwrap();
        assert_eq!(t.calls, vec![Call { id: "c1".into(), name: "open".into(), args: serde_json::json!({"target":"a.png"}) }]);
        let req = rx.recv().await.unwrap();
        assert_eq!(req["model"], "test-model");
        assert_eq!(req["tools"][0]["function"]["name"], "open");
        assert_eq!(req["messages"][0]["role"], "system");

        hist.push(Msg::Assistant(t.clone()));
        hist.push(Msg::Tool { id: "c1".into(), name: "open".into(), out: "ok".into() });
        hist.push(Msg::Shot(Img { mime: "image/png".into(), b64: "iVBORw0KGgo=".into() }));
        let seen = std::sync::Mutex::new(String::new());
        let t2 = m.turn("sys", &hist, &[spec], &|s| seen.lock().unwrap().push_str(s)).await.unwrap();
        assert_eq!((t2.text.as_str(), seen.lock().unwrap().as_str()), ("Opened it.", "Opened it."));
        let req = rx.recv().await.unwrap().to_string();
        assert!(req.contains(r#""tool_call_id":"c1""#), "tool result sent back: {req}");
        assert!(req.contains("data:image/png;base64,iVBORw0KGgo="), "screenshot sent as image part");
    }
}
