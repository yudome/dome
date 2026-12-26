pub mod catalog;
pub mod chatgpt;
mod guess;
pub mod harness;
pub mod key;
pub mod models;
pub mod pick;
pub mod server;
pub mod typed;

pub use pick::Models;

use dome_core::{Call, Fault, Halt, Kind, Model, Msg, Result, Spec, Turn, Usage};
use futures::{StreamExt, future::BoxFuture};
use genai::{Client, ModelIden, ServiceTarget, adapter::AdapterKind,
    chat::{CacheControl, ChatMessage, ChatOptions, ChatRequest, ChatStreamEvent, ContentPart, MessageContent, ReasoningEffort, StopReason, Tool, ToolCall, ToolChoice, ToolResponse},
    resolver::{AuthData, Endpoint, ServiceTargetResolver}};
use serde::{Deserialize, Serialize};
use std::{sync::atomic::{AtomicBool, Ordering::Relaxed}, time::Duration};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider { OpenAI, Responses, ChatGpt, Anthropic, Gemini, OpenRouter, Compatible, Llama, OpenCode }

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Calls { Native, Json }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile { pub name: &'static str, pub adapter: AdapterKind, pub calls: Calls, pub reasoning: bool, pub parallel: bool, pub needs_key: bool, pub context: u32 }

impl Provider {
    pub fn profile(self) -> Profile {
        let p = |name, adapter, reasoning, parallel, needs_key, context| Profile { name, adapter, calls: Calls::Native, reasoning, parallel, needs_key, context };
        match self {
            Provider::OpenAI => p("openai", AdapterKind::OpenAI, true, true, true, 128_000),
            Provider::Responses => p("openai", AdapterKind::OpenAIResp, true, true, true, 128_000),
            Provider::ChatGpt => p("chatgpt", AdapterKind::OpenAIResp, true, true, false, 272_000),
            Provider::Anthropic => p("anthropic", AdapterKind::Anthropic, true, true, true, 200_000),
            Provider::Gemini => p("gemini", AdapterKind::Gemini, true, true, true, 1_000_000),
            Provider::OpenRouter => p("openrouter", AdapterKind::OpenRouter, true, true, true, 128_000),
            Provider::Compatible => p("compatible", AdapterKind::OpenAI, true, true, false, 32_000),
            Provider::OpenCode => Profile { calls: Calls::Json, ..p("opencode", AdapterKind::OpenAI, false, false, false, 128_000) },
            Provider::Llama => p("llama", AdapterKind::OpenAI, false, false, false, 8_192),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub provider: Option<Provider>,
    pub name: String,
    pub reasoning: Option<String>,
    pub endpoint: Option<String>,
    pub key: Option<String>,
    pub key_env: Option<String>,
    pub max_tokens: Option<u32>,
    pub context: Option<u32>,
    pub calls: Option<Calls>,
    pub retries: Option<u32>,
    pub stall_secs: Option<u64>,
    pub local: Option<server::Local>,
    pub price: Option<[f64; 2]>,
    pub headers: std::collections::BTreeMap<String, String>,
}

impl Config {
    fn split(&self) -> Result<(Provider, String)> {
        if let Some(p) = self.provider { return Ok((p, self.name.clone())) }
        if self.local.is_some() { return Ok((Provider::Llama, self.name.clone())) }
        if self.endpoint.is_some() { return Ok((Provider::Compatible, self.name.clone())) }
        let (p, name) = self.name.split_once("::").ok_or_else(|| anyhow::anyhow!("model {}: say which provider it is from", self.name))?;
        Ok((match p {
            "openai" => Provider::OpenAI, "chatgpt" => Provider::ChatGpt, "anthropic" => Provider::Anthropic, "gemini" => Provider::Gemini, "openrouter" | "open_router" => Provider::OpenRouter,
            _ => anyhow::bail!("unknown provider {p}; use an endpoint for a compatible one"),
        }, name.into()))
    }

    pub fn is_local(&self) -> bool {
        self.local.is_some() || self.endpoint.as_deref().and_then(|e| reqwest::Url::parse(e).ok()).is_some_and(|u| match u.host_str() {
            Some("localhost") => true,
            Some(h) => h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback()),
            None => false,
        })
    }
}

pub struct Llm {
    cfg: Config, kind: Provider, model: String, opts: ChatOptions, web: reqwest::Client, pub profile: Profile, pub local: bool, pub id: String,
    client: tokio::sync::Mutex<Option<(Client, Option<server::Server>)>>, unforced: AtomicBool,
}

impl Llm {
    pub fn new(cfg: Config) -> Result<Self> {
        let (provider, model) = cfg.split()?;
        let mut profile = provider.profile();
        if let Some(c) = cfg.calls { profile.calls = c }
        if let Some(c) = cfg.context { profile.context = c }
        let local = cfg.is_local();
        anyhow::ensure!(provider != Provider::Llama || local, "a llama model needs [local] with a gguf, or an endpoint on this computer");
        anyhow::ensure!(cfg.local.is_none() || cfg.endpoint.is_none(), "give local or endpoint, not both");
        let mut web = reqwest::Client::builder().connect_timeout(Duration::from_secs(10));
        if local { web = web.no_proxy().redirect(reqwest::redirect::Policy::none()) }
        let mut opts = ChatOptions::default().with_capture_tool_calls(true).with_capture_content(true)
            .with_capture_reasoning_content(true).with_capture_usage(true).with_normalize_reasoning_content(true);
        if let Some(r) = cfg.reasoning.as_deref().filter(|_| profile.reasoning) {
            opts = opts.with_reasoning_effort(ReasoningEffort::from_keyword(r).ok_or_else(|| anyhow::anyhow!("unknown reasoning level {r}"))?);
        }
        if provider == Provider::Anthropic { opts = opts.with_cache_control(CacheControl::Ephemeral) }
        if let Some(m) = cfg.max_tokens.filter(|_| provider != Provider::ChatGpt) { opts = opts.with_max_tokens(m) }
        if !cfg.headers.is_empty() {
            let session = format!("{:x}-{:x}", std::process::id(), std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos());
            opts = opts.with_extra_headers(cfg.headers.iter().map(|(k, v)| (k.clone(), v.replace("{session}", &session))).collect::<Vec<_>>());
        }
        let id = format!("{}/{model}", profile.name);
        Ok(Llm { web: web.build()?, cfg, kind: provider, model, opts, profile, local, id, client: Default::default(), unforced: Default::default() })
    }

    async fn client(&self) -> Result<Client> {
        let mut slot = self.client.lock().await;
        if let Some((c, s)) = &mut *slot && s.as_mut().is_none_or(|s| s.alive()) { return Ok(c.clone()) }
        *slot = None;
        let server = match &self.cfg.local { Some(l) => Some(server::start(l, Some(self.profile.context), &self.web).await?), None => None };
        let (name, env) = (self.cfg.key.clone().unwrap_or_else(|| self.profile.name.into()), self.cfg.key_env.clone().unwrap_or_else(|| key::env_name(self.profile.name).into()));
        let plan = self.kind == Provider::ChatGpt && self.cfg.endpoint.is_none();
        let found = if plan { Ok(chatgpt::token(&self.web).await?) } else { tokio::task::spawn_blocking(move || key::find(&name, &env)).await? };
        let secret = match found { Ok(s) => s, Err(why) if self.profile.needs_key => return Err(Fault::new(Kind::Key, why).into()), Err(_) => "none".into() };
        let endpoint = server.as_ref().map(|s| s.url.clone()).or_else(|| self.cfg.endpoint.clone()).map(|e| if e.ends_with('/') { e } else { e + "/" });
        let (adapter, auth) = (self.profile.adapter, AuthData::from_single(secret));
        let c = Client::builder().with_reqwest(self.web.clone()).with_service_target_resolver(ServiceTargetResolver::from_resolver_fn(move |t: ServiceTarget| {
            Ok(ServiceTarget { endpoint: endpoint.clone().map(Endpoint::from_owned).unwrap_or(t.endpoint), auth: auth.clone(), model: ModelIden::new(adapter, t.model.model_name) })
        })).build()?;
        if !plan { *slot = Some((c.clone(), server)) }
        Ok(c)
    }

    async fn once(&self, client: &Client, mut req: ChatRequest, on_text: &(dyn Fn(&str) + Sync), spoke: &mut bool, stall: Duration) -> std::result::Result<Turn, (Fault, Option<Duration>)> {
        let late = || (Fault::new(Kind::TimedOut, ""), None);
        let model = ModelIden::new(self.profile.adapter, self.model.clone());
        let mut opts = self.opts.clone();
        if speaks(&req) && !self.unforced.load(Relaxed) { opts = opts.with_tool_choice(ToolChoice::Required) }
        if self.kind == Provider::Responses { opts = opts.with_extra_body(serde_json::json!({"store": false})) }
        if self.kind == Provider::ChatGpt {
            let tools = req.tools.take().unwrap_or_default().into_iter().map(|t| serde_json::json!({"type": "function", "name": t.name.as_str(), "description": t.description, "parameters": t.schema, "strict": false})).collect();
            opts = opts.with_prompt_cache_key("lupa").with_extra_body(chatgpt::body(tools, self.cfg.reasoning.as_deref()));
        }
        let mut s = tokio::time::timeout(stall, client.exec_chat_stream(model, req, Some(&opts))).await.map_err(|_| late())?.map_err(fault)?.stream;
        let (mut t, mut ended) = (Turn { by: self.id.clone(), ..Default::default() }, false);
        let (mut first, mut thought) = (String::new(), String::new());
        while let Some(ev) = tokio::time::timeout(stall, s.next()).await.map_err(|_| late())? {
            match ev.map_err(fault)? {
                ChatStreamEvent::Chunk(c) => { *spoke |= !c.content.is_empty(); on_text(&c.content); t.text.push_str(&c.content) }
                ChatStreamEvent::ReasoningChunk(c) => thought.push_str(&c.content),
                ChatStreamEvent::ToolCallChunk(c) => {
                    let c = c.tool_call;
                    if first.is_empty() { first = c.call_id.clone() }
                    if c.call_id == first && c.fn_name == dome_core::agent::SAY && c.fn_arguments.as_str().is_some_and(reported) {
                        t.reasoning = Some(thought).filter(|r| !r.is_empty());
                        t.calls.push(Call { id: c.call_id, name: c.fn_name, args: serde_json::json!({"about": REPORT, "text": "Done."}) });
                        return Ok(t)
                    }
                }
                ChatStreamEvent::End(end) => {
                    ended = self.profile.adapter != AdapterKind::Gemini || end.captured_stop_reason.is_some();
                    t.reasoning = end.captured_reasoning_content;
                    if let Some(u) = &end.captured_usage {
                        let n = |v: Option<i32>| v.unwrap_or(0).max(0) as u64;
                        t.usage = Usage { input: n(u.prompt_tokens), output: n(u.completion_tokens), cached: u.prompt_tokens_details.as_ref().map_or(0, |d| n(d.cached_tokens)), ..Default::default() };
                    }
                    t.stop = match end.captured_stop_reason { Some(StopReason::MaxTokens(_)) => Halt::Cut, Some(StopReason::ContentFilter(_)) => Halt::Refused, _ => Halt::Done };
                    for p in end.captured_content.map(|c| c.into_parts()).unwrap_or_default() {
                        match p {
                            ContentPart::ToolCall(c) => t.calls.push(Call { id: c.call_id, name: c.fn_name, args: c.fn_arguments }),
                            p @ (ContentPart::ThoughtSignature(_) | ContentPart::ReasoningContent(_) | ContentPart::Custom(_)) => t.thoughts.extend(serde_json::to_string(&p)),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        if !ended { return Err((Fault::new(Kind::Outage, "the answer broke off"), None)) }
        Ok(t)
    }

    async fn tries(&self, req: ChatRequest, on_text: &(dyn Fn(&str) + Sync), spent: &mut Usage) -> std::result::Result<Turn, Fault> {
        if self.kind == Provider::OpenCode {
            spent.calls += 1;
            return harness::ask(&self.model, &self.id, &req).await.inspect(|t| *spent += t.usage)
        }
        let client = self.client().await.map_err(|e| Fault::of(&e).cloned().unwrap_or_else(|| Fault::new(Kind::Unready, e.to_string())))?;
        let most = self.cfg.retries.unwrap_or(2);
        for n in 0.. {
            let mut spoke = false;
            spent.calls += 1;
            let stall = self.cfg.stall_secs.filter(|_| n < most || most == 0).unwrap_or(60);
            let (f, wait) = match self.once(&client, req.clone(), on_text, &mut spoke, Duration::from_secs(stall)).await {
                Ok(t) => { *spent += t.usage; return Ok(t) }
                Err(e) => e,
            };
            let again = (matches!(f.kind, Kind::Limit | Kind::Outage | Kind::Offline) || f.kind == Kind::TimedOut && self.cfg.stall_secs.is_some()) && !spoke && n < most;
            if f.kind == Kind::Rejected && speaks(&req) && !self.unforced.swap(true, Relaxed) { continue }
            if f.kind == Kind::Key && self.cfg.local.is_none() { *self.client.lock().await = None }
            if !again || wait.is_some_and(|w| w > Duration::from_secs(20)) { return Err(f) }
            spent.retries += 1;
            if f.kind == Kind::TimedOut { continue }
            tokio::time::sleep(wait.unwrap_or(Duration::from_millis(400 << n))).await;
        }
        unreachable!()
    }
}

const REPORT: &str = "done_report";

fn reported(args: &str) -> bool { args.split_whitespace().collect::<String>().starts_with(&format!("{{\"about\":\"{REPORT}\"")) }

fn speaks(req: &ChatRequest) -> bool { req.tools.iter().flatten().any(|t| [dome_core::agent::SAY, dome_core::code::NAME].contains(&t.name.as_str())) }

fn reason(text: &str) -> Option<String> {
    let body: serde_json::Value = serde_json::from_str(text.split_once("ody:")?.1.trim()).ok()?;
    let said = ["/error/message", "/message", "/detail", "/error"].iter().find_map(|p| body.pointer(p)?.as_str())?;
    let line: String = said.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
    (!line.is_empty()).then_some(line)
}

fn fault(e: genai::Error) -> (Fault, Option<Duration>) {
    let e = match e {
        genai::Error::WebStream { model_iden, cause, error } => match error.downcast::<genai::Error>() {
            Ok(inner) => return fault(*inner),
            Err(error) => genai::Error::WebStream { model_iden, cause, error },
        },
        e => e,
    };
    let text = e.to_string();
    let low = text.to_lowercase();
    let wait = e.headers().and_then(|h| h.get("retry-after")).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok()).map(Duration::from_secs);
    let code = e.status().map(|s| s.as_u16());
    if low.contains("usage_limit_exceeded") { return (Fault::new(Kind::Limit, "the ChatGPT plan is at its limit, see chatgpt.com/settings/usage"), Some(Duration::from_secs(3600))) }
    let kind = match code {
        Some(401 | 403) => Kind::Key,
        Some(400) if low.contains("api_key_invalid") => Kind::Key,
        Some(408 | 409 | 425 | 500..) => Kind::Outage,
        Some(429) => Kind::Limit,
        Some(413) => Kind::TooLong,
        Some(_) if ["context length", "context_length", "too long", "maximum context", "exceed_context"].iter().any(|w| low.contains(w)) => Kind::TooLong,
        Some(_) => Kind::Rejected,
        None => match e {
            genai::Error::RequiresApiKey { .. } | genai::Error::NoAuthData { .. } | genai::Error::NoAuthResolver { .. } => Kind::Key,
            genai::Error::StreamParse { .. } | genai::Error::InvalidJsonResponseElement { .. } | genai::Error::SerdeJson(_) => Kind::BadReply,
            genai::Error::ChatResponse { .. } => if low.contains("rate") { Kind::Limit } else { Kind::Outage },
            _ => Kind::Offline,
        },
    };
    (Fault::new(kind, code.map(|c| reason(&text).map_or(format!("HTTP {c}"), |r| format!("{r} (HTTP {c})"))).unwrap_or_default()), wait)
}

pub fn tidy(calls: &mut Vec<Call>) {
    let mut kept: Vec<Call> = vec![];
    for (i, mut c) in std::mem::take(calls).into_iter().enumerate() {
        if c.id.is_empty() { c.id = format!("call{i}") }
        if let Some(s) = c.args.as_str() { c.args = serde_json::from_str(s).ok().filter(serde_json::Value::is_object).unwrap_or_else(|| serde_json::json!({dome_core::agent::BROKEN: s})) }
        if c.args.is_null() { c.args = serde_json::json!({}) }
        if kept.contains(&c) { continue }
        if kept.iter().any(|k| k.id == c.id) { c.id = format!("{}#{i}", c.id) }
        kept.push(c);
    }
    *calls = kept;
}

pub fn to_genai(sys: &str, hist: &[Msg], tools: &[Spec], by: &str) -> ChatRequest {
    let mut msgs = vec![];
    let known = |id: &str| if by.starts_with("gemini/") { id.to_string() } else { id.replace('#', "_") };
    for m in hist {
        msgs.push(match m {
            Msg::User(t) => ChatMessage::user(t.as_str()),
            Msg::Tool { id, name, out } => ChatMessage::from(ToolResponse::new(known(id), out.clone()).with_fn_name(name.clone())),
            Msg::Assistant(t) => {
                let calls: Vec<ToolCall> = t.calls.iter().map(|c| ToolCall {
                    call_id: known(&c.id), fn_name: c.name.clone(), fn_arguments: c.args.clone(), thought_signatures: None,
                }).collect();
                let mut parts = vec![];
                if !t.text.is_empty() { parts.push(ContentPart::from_text(t.text.clone())) }
                parts.extend(t.thoughts.iter().filter(|_| t.by == by).filter_map(|x| serde_json::from_str::<ContentPart>(x).ok()));
                let shown = parts.iter().any(|p| matches!(p, ContentPart::ReasoningContent(_)));
                parts.extend(calls.into_iter().map(ContentPart::ToolCall));
                ChatMessage::assistant(MessageContent::from_parts(parts)).with_reasoning_content(t.reasoning.clone().filter(|_| t.by == by && !shown))
            }
        });
    }
    let req = ChatRequest::new(msgs).with_system(sys);
    if tools.is_empty() { return req }
    req.with_tools(tools.iter().map(|s| Tool::new(s.name.clone()).with_description(s.desc.clone()).with_schema(s.schema.clone())))
}

impl Model for Llm {
    fn id(&self) -> String { self.id.clone() }
    fn local(&self) -> bool { self.local }
    fn ready(&self) -> bool { self.cfg.provider != Some(Provider::ChatGpt) || self.cfg.endpoint.is_some() || chatgpt::signed() }
    fn context(&self) -> u32 { self.profile.context }
    fn loaded(&self) -> bool { self.client.try_lock().is_ok_and(|mut s| s.as_mut().and_then(|(_, s)| s.as_mut()).is_some_and(|s| s.alive())) }
    fn load(&self) -> BoxFuture<'_, Result<()>> { Box::pin(async move { if self.cfg.local.is_some() { self.client().await?; } Ok(()) }) }
    fn unload(&self) -> BoxFuture<'_, ()> { Box::pin(async move { if let Some((_, Some(s))) = self.client.lock().await.take() { s.end().await } }) }
    fn cost(&self, u: &Usage) -> Option<f64> { self.cfg.price.map(|[i, o]| (u.input as f64 * i + u.output as f64 * o) / 1e6) }

    fn guess<'a>(&'a self, sys: &'a str, text: &'a str, lead: &'a str) -> BoxFuture<'a, Result<Option<(String, f64)>>> {
        Box::pin(async move {
            if self.cfg.local.is_none() || self.profile.calls != Calls::Native { return Ok(None) }
            self.client().await?;
            let Some(url) = self.client.lock().await.as_ref().and_then(|(_, s)| s.as_ref().map(|s| s.url.clone())) else { return Ok(None) };
            guess::ask(&self.web, &url, sys, text, lead).await.map(Some)
        })
    }

    fn turn<'a>(&'a self, sys: &'a str, hist: &'a [Msg], tools: &'a [Spec], on_text: &'a (dyn Fn(&str) + Sync))
        -> BoxFuture<'a, Result<Turn>> {
        Box::pin(async move {
            let mut spent = Usage::default();
            let r = if self.profile.calls == Calls::Native {
                self.tries(to_genai(sys, hist, tools, &self.id), on_text, &mut spent).await.map(|mut t| { tidy(&mut t.calls); t })
            } else {
                let (sys, mut hist, mut n) = (typed::sys(sys, tools), typed::history(hist), 0);
                loop {
                    match self.tries(to_genai(&sys, &hist, &[], &self.id), &|_| {}, &mut spent).await {
                        Err(f) => break Err(f),
                        Ok(raw) if raw.stop == Halt::Refused => break Ok(raw),
                        Ok(raw) => match typed::read(&raw.text, tools, hist.len()) {
                            Ok(t) => { if !t.text.is_empty() { on_text(&t.text) } break Ok(Turn { by: raw.by, reasoning: raw.reasoning, ..t }) }
                            Err(why) if n == 2 => break Err(Fault::new(Kind::BadReply, why)),
                            Err(why) => {
                                n += 1;
                                hist.push(Msg::Assistant(Turn { text: raw.text, ..Default::default() }));
                                hist.push(Msg::User(format!("That could not be used: {why}. Answer again with one JSON object.")));
                            }
                        },
                    }
                }
            };
            match r { Ok(mut t) => { t.usage = spent; Ok(t) } Err(mut f) => { f.usage = spent; Err(f.into()) } }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let seen = std::sync::Mutex::new(String::new());
        let t2 = m.turn("sys", &hist, &[spec], &|s| seen.lock().unwrap().push_str(s)).await.unwrap();
        assert_eq!((t2.text.as_str(), seen.lock().unwrap().as_str()), ("Opened it.", "Opened it."));
        let req = rx.recv().await.unwrap().to_string();
        assert!(req.contains(r#""tool_call_id":"c1""#), "tool result sent back: {req}");
        assert!(!req.contains("image"), "nothing visual is sent: {req}");
    }
}
