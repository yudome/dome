use dome_core::{serde_json::{self, Value, json}, *};
use dome_llm::{Calls, Config, Llm, Models, Provider, server::{self, Local}, typed};
use std::{collections::BTreeMap, sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

#[derive(Clone)]
enum Say { Sse(Vec<Value>), Broken(Vec<Value>), Http(u16, &'static str), No(u16, &'static str), Closed(Vec<Value>), Hold(Vec<Value>), Hang }

fn text(t: &str) -> Value { json!({"choices":[{"index":0,"delta":{"content":t}}]}) }
fn end(why: &str) -> Value { json!({"choices":[{"index":0,"delta":{},"finish_reason":why}],"usage":{"prompt_tokens":100,"completion_tokens":7,"total_tokens":107,"prompt_tokens_details":{"cached_tokens":40}}}) }
fn call(i: u32, id: &str, name: &str, args: &str) -> Value { json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":i,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]}) }
fn said(t: &str) -> Say { Say::Sse(vec![text(t), end("stop")]) }

async fn mock(script: Vec<Say>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, seen) = (format!("http://{}/v1/", l.local_addr().unwrap()), Arc::new(Mutex::new(vec![])));
    let log = seen.clone();
    tokio::spawn(async move {
        for s in script {
            let (mut c, _) = l.accept().await.unwrap();
            let (mut buf, mut part) = (Vec::new(), [0u8; 65536]);
            let body = loop {
                let n = c.read(&mut part).await.unwrap();
                buf.extend_from_slice(&part[..n]);
                let s = String::from_utf8_lossy(&buf).to_string();
                if let Some((h, b)) = s.split_once("\r\n\r\n") {
                    let len: usize = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                    if b.len() >= len { break b.to_string() }
                }
            };
            let mut body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            if let Some(b) = body.as_object_mut() { b.insert("head".into(), String::from_utf8_lossy(&buf).split("\r\n\r\n").next().unwrap_or("").to_lowercase().into()); }
            log.lock().unwrap().push(body);
            let sse = |v: &[Value]| v.iter().map(|c| match (c, c["type"].as_str()) {
                (Value::String(raw), _) => format!("{raw}\n\n"),
                (_, Some(name)) => format!("event: {name}\ndata: {c}\n\n"),
                _ => format!("data: {c}\n\n"),
            }).collect::<String>();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n";
            let out = match &s {
                Say::Sse(v) => { let b = sse(v) + "data: [DONE]\n\n"; format!("{head}content-length: {}\r\n\r\n{b}", b.len()) }
                Say::Broken(v) => format!("{head}content-length: 99999\r\n\r\n{}", sse(v)),
                Say::Http(code, extra) => format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\n{extra}connection: close\r\ncontent-length: 2\r\n\r\n{{}}"),
                Say::No(code, b) => format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{b}", b.len()),
                Say::Closed(v) => { let b = sse(v); format!("{head}content-length: {}\r\n\r\n{b}", b.len()) }
                Say::Hold(v) => {
                    c.write_all(format!("{head}\r\n{}", sse(v)).as_bytes()).await.unwrap();
                    let log = log.clone();
                    tokio::spawn(async move { while c.read(&mut part).await.is_ok_and(|n| n > 0) {} log.lock().unwrap().push(json!("hung up")) });
                    continue
                }
                Say::Hang => { tokio::spawn(async move { tokio::time::sleep(Duration::from_secs(30)).await; drop(c) }); continue }
            };
            c.write_all(out.as_bytes()).await.unwrap();
        }
    });
    (url, seen)
}

fn cfg(url: &str) -> Config { Config { name: "m".into(), endpoint: Some(url.into()), key: Some("lupa-test-none".into()), ..Default::default() } }
fn tool() -> Vec<Spec> { vec![Spec { name: "open".into(), desc: "open".into(), schema: json!({"type":"object","required":["target"],"properties":{"target":{"type":"string"},"how":{"enum":["a","b"]}}}) }] }
fn hist() -> Vec<Msg> { vec![Msg::User("go".into())] }
async fn go(c: Config) -> Result<Turn> { Llm::new(c).unwrap().turn("sys", &hist(), &tool(), &|_| {}).await }
fn kind(r: Result<Turn>) -> Fault { Fault::of(&r.unwrap_err()).unwrap().clone() }

#[tokio::test]
async fn an_outage_is_tried_again_and_every_try_is_counted() {
    let (url, seen) = mock(vec![Say::Http(503, ""), Say::Http(429, "retry-after: 0\r\n"), said("hi")]).await;
    let t = go(cfg(&url)).await.unwrap();
    assert_eq!((t.text.as_str(), t.usage, t.by.as_str()), ("hi", Usage { calls: 3, retries: 2, input: 100, cached: 40, output: 7 }, "compatible/m"));
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn errors_that_cannot_pass_are_not_tried_again() {
    for (code, extra, want) in [(401, "", Kind::Key), (400, "", Kind::Rejected), (413, "", Kind::TooLong), (429, "retry-after: 900\r\n", Kind::Limit)] {
        let (url, seen) = mock(vec![Say::Http(code, extra), said("no")]).await;
        let f = kind(go(cfg(&url)).await);
        assert_eq!((f.kind, f.usage.calls, seen.lock().unwrap().len()), (want, 1, 1), "{code}");
    }
    let (url, _) = mock(vec![]).await;
    drop(url);
    let f = kind(go(Config { retries: Some(0), ..cfg("http://127.0.0.1:9/v1/") }).await);
    assert_eq!(f.kind, Kind::Offline);
}

#[tokio::test]
async fn a_refusal_says_what_the_provider_said() {
    for (code, body, want) in [
        (401, r#"{"error":{"type":"authentication_error","message":"Invalid\n credential"}}"#, "The model provider did not accept the key: Invalid credential (HTTP 401)"),
        (400, r#"{"message":"unknown model"}"#, "The model provider rejected the request: unknown model (HTTP 400)"),
        (400, r#"{"error":"bad field"}"#, "The model provider rejected the request: bad field (HTTP 400)"),
        (400, "<html>no</html>", "The model provider rejected the request: HTTP 400"),
    ] {
        let (url, _) = mock(vec![Say::No(code, body)]).await;
        assert_eq!(kind(go(cfg(&url)).await).to_string(), want);
    }
}

#[tokio::test]
async fn text_already_shown_is_never_sent_twice() {
    let (url, seen) = mock(vec![Say::Broken(vec![text("half")]), said("whole")]).await;
    let shown = Mutex::new(String::new());
    let r = Llm::new(cfg(&url)).unwrap().turn("s", &hist(), &[], &|t| shown.lock().unwrap().push_str(t)).await;
    assert!(r.is_err());
    assert_eq!((shown.into_inner().unwrap().as_str(), seen.lock().unwrap().len()), ("half", 1));
}

#[tokio::test]
async fn a_silent_provider_times_out() {
    let (url, _) = mock(vec![Say::Hang]).await;
    assert_eq!(kind(go(Config { stall_secs: Some(1), retries: Some(0), ..cfg(&url) }).await).kind, Kind::TimedOut);
    let (url, seen) = mock(vec![Say::Hang, said("back")]).await;
    let t = go(Config { stall_secs: Some(1), ..cfg(&url) }).await.unwrap();
    assert_eq!((t.text.as_str(), t.usage.retries, seen.lock().unwrap().len()), ("back", 1, 2), "asked again");
}

#[tokio::test]
async fn repeated_and_broken_calls_do_not_reach_a_tool() {
    let (url, _) = mock(vec![Say::Sse(vec![call(0, "c1", "open", r#"{"target":"a"}"#), call(1, "c1", "open", r#"{"target":"a"}"#), call(2, "c2", "open", r#"{"target":"#), end("tool_calls")])]).await;
    let t = go(cfg(&url)).await.unwrap();
    assert_eq!(t.calls.len(), 2, "{:?}", t.calls);
    assert_eq!(t.calls[0].args, json!({"target":"a"}));
    assert!(t.calls[1].args.get(dome_agent::BROKEN).is_some());
}

#[tokio::test]
async fn a_cut_or_filtered_answer_says_so() {
    let (url, _) = mock(vec![Say::Sse(vec![text("a"), end("length")]), Say::Sse(vec![end("content_filter")])]).await;
    assert_eq!(go(cfg(&url)).await.unwrap().stop, Halt::Cut);
    assert_eq!(go(cfg(&url)).await.unwrap().stop, Halt::Refused);
}

#[tokio::test]
async fn a_model_without_tool_calls_answers_in_checked_json() {
    let (url, seen) = mock(vec![said("sure!"), said(r#"{"tool":"open","args":{"target":7}}"#), said("```json\n{\"tool\":\"open\",\"args\":{\"target\":\"a\"}}\n```"), said(r#"{"say":"Done."}"#)]).await;
    let c = Config { calls: Some(Calls::Json), ..cfg(&url) };
    let t = go(c.clone()).await.unwrap();
    assert_eq!((t.calls[0].name.as_str(), &t.calls[0].args, t.usage.calls), ("open", &json!({"target":"a"}), 3));
    {
        let seen = seen.lock().unwrap();
        assert!(seen[0].get("tools").is_none() && seen[0].to_string().contains("Tools:"));
        assert!(seen[2].to_string().contains("args.target must be string"));
    }
    let shown = Mutex::new(String::new());
    let mut h = hist();
    h.extend([Msg::Assistant(t.clone()), Msg::Tool { id: t.calls[0].id.clone(), name: "open".into(), out: "ok".into() }]);
    let t = Llm::new(c).unwrap().turn("s", &h, &tool(), &|t| shown.lock().unwrap().push_str(t)).await.unwrap();
    assert_eq!((t.text.as_str(), shown.into_inner().unwrap().as_str()), ("Done.", "Done."));
    let (url, _) = mock(vec![said("a"), said("b"), said("c")]).await;
    let f = kind(go(Config { calls: Some(Calls::Json), ..cfg(&url) }).await);
    assert_eq!((f.kind, f.usage.calls), (Kind::BadReply, 3));
}

#[test]
fn schemas_are_checked() {
    let s = &tool()[0].schema;
    assert!(typed::check(s, &json!({"target":"a","how":"b","extra":1}), "args").is_ok());
    for bad in [json!({}), json!([]), json!({"target":1}), json!({"target":"a","how":"c"})] { assert!(typed::check(s, &bad, "args").is_err(), "{bad}") }
}

#[tokio::test]
async fn a_private_request_never_reaches_a_remote_model() {
    let (url, seen) = mock(vec![said("local")]).await;
    let far = Config { name: "far".into(), endpoint: Some("https://models.example/v1/".into()), ..Default::default() };
    assert!(!far.is_local() && !Config { endpoint: Some("http://127.0.0.1.example/v1/".into()), ..far.clone() }.is_local());
    assert!(Config { endpoint: Some("http://[::1]:1/v1/".into()), ..far.clone() }.is_local());
    let only = Models::new(far.clone(), BTreeMap::new(), false).unwrap();
    assert_eq!(Fault::of(&only.pick(true).err().unwrap()).unwrap().kind, Kind::LocalOnly);
    assert!(Models::new(far.clone(), BTreeMap::new(), true).is_err());
    let both = Models::new(far.clone(), BTreeMap::from([("home".into(), cfg(&url))]), false).unwrap();
    assert_eq!((both.pick(false).unwrap().id().as_str(), both.pick(true).unwrap().id().as_str()), ("compatible/far", "compatible/m"));
    assert_eq!(both.pick(true).unwrap().turn("s", &hist(), &[], &|_| {}).await.unwrap().text, "local");
    both.choose("home").unwrap();
    assert!(both.local() && both.choose("nope").is_err());
    let strict = Models::new(far, BTreeMap::from([("home".into(), cfg(&url))]), true).unwrap();
    assert!(strict.local() && strict.choose("default").is_err() && strict.offers().len() == 1 && strict.now().local);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn hidden_reasoning_stays_with_the_model_that_made_it() {
    let (url, seen) = mock(vec![said("a"), said("b")]).await;
    for by in ["other/x", "compatible/m"] {
        let h = [Msg::User("1".into()), Msg::Assistant(Turn { text: "x".into(), reasoning: Some("private-thought".into()), by: by.into(), ..Default::default() }), Msg::User("2".into())];
        Llm::new(cfg(&url)).unwrap().turn("s", &h, &[], &|_| {}).await.unwrap();
    }
    assert!(!seen.lock().unwrap()[0].to_string().contains("private-thought"));
}

#[tokio::test]
async fn a_missing_key_is_said_before_anything_is_sent() {
    for p in ALL {
        let (url, seen) = mock(vec![whole(p, words(p, &["hi"]), false)]).await;
        let r = go(Config { key_env: Some("LUPA_TEST_NONE".into()), ..with_key(p, &url) }).await;
        if p.profile().needs_key {
            let f = kind(r);
            assert_eq!((f.kind, seen.lock().unwrap().len()), (Kind::Key, 0));
            assert!(f.detail.contains("no key called lupa-test-none") && f.detail.contains("$LUPA_TEST_NONE"), "{}", f.detail);
        } else { assert_eq!(r.unwrap().text, "hi") }
    }
}

#[tokio::test]
async fn a_local_model_is_started_and_its_settings_are_passed() {
    let d = tempfile::tempdir().unwrap();
    let gguf = d.path().join("m.gguf");
    let l = Local { gguf: gguf.clone(), gpu_layers: Some(20), template: Some("chatml".into()), start_secs: Some(10), ..Default::default() };
    let a = server::command(&l, 5, Some(4096)).join(" ");
    assert!(a.contains("--host 127.0.0.1 --port 5 --jinja -np 2 -kvu -c 4096 -ngl 20 --chat-template chatml"), "{a}");
    let c = |l: Local| Config { local: Some(l), name: "m".into(), ..Default::default() };
    assert_eq!(kind(go(c(l.clone())).await).kind, Kind::Unready, "no file");
    std::fs::write(&gguf, "GGUF qwen35.nextn_predict_layers").unwrap();
    assert!(server::command(&l, 5, None).join(" ").contains("--spec-type draft-mtp"), "prediction heads are used when the file has them");
    std::fs::write(&gguf, "x").unwrap();
    assert!(!server::command(&l, 5, None).join(" ").contains("--spec-type"));
    assert_eq!(kind(go(c(Local { server: Some("/nonexistent/llama-server".into()), ..l.clone() })).await).kind, Kind::Unready, "no program");
    let fake = d.path().join("fake-server");
    std::fs::write(&fake, r#"#!/usr/bin/env python3
import sys, json, http.server
open(sys.argv[0] + ".args", "w").write(" ".join(sys.argv[1:]))
port = int(sys.argv[sys.argv.index("--port") + 1])
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def out(self, kind, b):
        self.send_response(200); self.send_header("content-type", kind); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self): self.out("application/json", b"{}")
    def do_POST(self):
        self.rfile.read(int(self.headers["content-length"]))
        if self.path == "/apply-template": return self.out("application/json", json.dumps({"prompt": "<user>hi<think>\n"}).encode())
        if self.path == "/completion": return self.out("application/json", json.dumps({"content": "open", "stop_type": "word", "completion_probabilities": [{"logprob": 0.0}]}).encode())
        self.out("text/event-stream", b'data: {"choices":[{"index":0,"delta":{"content":"from here"}}]}\n\ndata: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')
http.server.HTTPServer(("127.0.0.1", port), H).serve_forever()
"#).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let m = Llm::new(Config { context: Some(4096), ..c(Local { server: Some(fake.clone()), ..l.clone() }) }).unwrap();
    assert!(!m.loaded() && m.context() == 4096);
    m.load().await.unwrap();
    assert!(m.loaded());
    let given = std::fs::read_to_string(d.path().join("fake-server.args")).unwrap();
    assert!(given.contains(&format!("-m {} ", gguf.display())) && given.contains("-c 4096 -ngl 20 --chat-template chatml"), "{given}");
    let t = m.turn("sys", &hist(), &tool(), &|_| {}).await.unwrap();
    assert_eq!((t.text.as_str(), t.by.as_str()), ("from here", "llama/m"));
    assert_eq!(m.guess("s", "hi", "{").await.unwrap(), Some(("open".into(), 1.0)), "the model's own template is used");
    m.unload().await;
    assert!(!m.loaded());
    assert_eq!(m.turn("sys", &hist(), &tool(), &|_| {}).await.unwrap().text, "from here", "started again when needed");
    std::fs::write(&fake, "#!/bin/sh\nexit 3\n").unwrap();
    let f = kind(go(c(Local { server: Some(fake), ..l })).await);
    assert!(f.kind == Kind::Unready && f.detail.contains("ended with"), "{f}");
}

#[test]
fn a_local_model_gets_its_gpu_layers_template_and_context() {
    let of = |l: Local, context| server::command(&l, 5, context).join(" ");
    for (l, context, want) in [
        (Local::default(), None, "-kvu -ngl 99"),
        (Local { gpu_layers: Some(0), ..Default::default() }, Some(2048), "-c 2048 -ngl 0"),
        (Local { template: Some("/x/t.jinja".into()), ..Default::default() }, None, "-ngl 99 --chat-template-file /x/t.jinja"),
        (Local { args: vec!["--spec-type".into(), "none".into()], ..Default::default() }, None, "-ngl 99 --spec-type none"),
    ] { assert!(of(l, context).ends_with(want), "{want}") }
    assert_eq!(Llm::new(Config { local: Some(Local::default()), name: "m".into(), ..Default::default() }).unwrap().context(), 8192);
}

#[tokio::test]
async fn only_one_local_model_is_loaded_at_a_time() {
    struct Slot(std::sync::atomic::AtomicBool);
    impl Model for Slot {
        fn local(&self) -> bool { true }
        fn loaded(&self) -> bool { self.0.load(std::sync::atomic::Ordering::SeqCst) }
        fn load(&self) -> futures::future::BoxFuture<'_, dome_core::Result<()>> { Box::pin(async { self.0.store(true, std::sync::atomic::Ordering::SeqCst); Ok(()) }) }
        fn unload(&self) -> futures::future::BoxFuture<'_, ()> { Box::pin(async { self.0.store(false, std::sync::atomic::Ordering::SeqCst) }) }
        fn turn<'a>(&'a self, _: &'a str, _: &'a [Msg], _: &'a [Spec], _: &'a (dyn Fn(&str) + Sync)) -> futures::future::BoxFuture<'a, dome_core::Result<dome_core::Turn>> { Box::pin(async { Ok(Default::default()) }) }
    }
    let (a, b) = (std::sync::Arc::new(Slot(Default::default())), std::sync::Arc::new(Slot(Default::default())));
    let all = Models::of(BTreeMap::from([("a".into(), a.clone() as std::sync::Arc<dyn Model>), ("b".into(), b.clone() as _)]), false).unwrap();
    all.load().await.unwrap();
    all.choose("b").unwrap();
    all.load().await.unwrap();
    assert_eq!((a.loaded(), b.loaded(), all.loaded()), (false, true, true));
    all.unload().await;
    assert!(!b.loaded());
}

#[tokio::test]
async fn with_say_every_answer_is_a_tool_call() {
    let (url, seen) = mock(vec![said("a"), said("b")]).await;
    let spec = |name: &str| Spec { name: name.into(), desc: String::new(), schema: json!({"type":"object","properties":{}}) };
    let m = Llm::new(cfg(&url)).unwrap();
    m.turn("s", &hist(), &[spec("open"), spec(dome_agent::SAY)], &|_| {}).await.unwrap();
    m.turn("s", &hist(), &[spec("open")], &|_| {}).await.unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!((&seen[0]["tool_choice"], seen[1].get("tool_choice")), (&json!("required"), None));
}

#[tokio::test]
async fn a_success_report_is_not_waited_for_unless_something_else_was_called() {
    let more = |args: &str| json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":args}}]}}]});
    let (url, _) = mock(vec![
        Say::Broken(vec![call(0, "r", "say", "{\"about\": \"done"), more("_report\", \"te")]),
        Say::Sse(vec![call(0, "o", "open", "{\"target\":\"x\"}"), call(1, "r", "say", "{\"about\":\"done_report\",\"text\":\"Ok\"}"), end("tool_calls")]),
        Say::Sse(vec![call(0, "r", "say", "{\"about\":\"asked_for\",\"text\":\"done_report\"}"), end("tool_calls")]),
    ]).await;
    let one = go(cfg(&url)).await.unwrap();
    assert_eq!((one.calls.len(), &one.calls[0].args["about"]), (1, &json!("done_report")));
    let two = go(cfg(&url)).await.unwrap();
    assert_eq!(two.calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["open", "say"]);
    assert_eq!(go(cfg(&url)).await.unwrap().calls[0].args["text"], "done_report");
}

#[tokio::test]
async fn a_provider_that_refuses_a_forced_call_is_asked_without_it_from_then_on() {
    let (url, seen) = mock(vec![Say::Http(400, ""), said("a"), said("b")]).await;
    let say = [Spec { name: dome_agent::SAY.into(), desc: String::new(), schema: json!({"type":"object","properties":{}}) }];
    let m = Llm::new(Config { reasoning: Some("low".into()), ..cfg(&url) }).unwrap();
    for _ in 0..2 { m.turn("s", &hist(), &say, &|_| {}).await.unwrap(); }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.iter().map(|s| s["tool_choice"].clone()).collect::<Vec<_>>(), [json!("required"), Value::Null, Value::Null]);
}

#[tokio::test]
async fn thinking_can_be_off_and_tools_still_forced() {
    let (url, seen) = mock(vec![said("a")]).await;
    let say = Spec { name: dome_agent::SAY.into(), desc: String::new(), schema: json!({"type":"object","properties":{}}) };
    Llm::new(Config { reasoning: Some("none".into()), ..cfg(&url) }).unwrap().turn("s", &hist(), &[say], &|_| {}).await.unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!((&seen[0]["tool_choice"], &seen[0]["reasoning_effort"]), (&json!("required"), &json!("none")));
}

#[tokio::test]
async fn a_provider_gets_its_own_headers_and_one_session() {
    let (url, seen) = mock(vec![said("a"), said("b")]).await;
    let headers = [("user-agent", "desktop-agent/1.0"), ("x-session", "{session}")].map(|(k, v)| (k.to_string(), v.to_string())).into();
    let m = Llm::new(Config { headers, ..cfg(&url) }).unwrap();
    for _ in 0..2 { m.turn("s", &hist(), &[], &|_| {}).await.unwrap(); }
    let seen = seen.lock().unwrap();
    let line = |i: usize, k: &str| seen[i]["head"].as_str().unwrap().lines().filter(|l| l.starts_with(k)).map(String::from).collect::<Vec<_>>();
    assert_eq!(line(0, "user-agent:"), ["user-agent: desktop-agent/1.0"]);
    assert!(line(0, "x-session:")[0].len() > 15 && line(0, "x-session:") == line(1, "x-session:") && !line(0, "x-session:")[0].contains("{"));
}

const ALL: [Provider; 6] = [Provider::OpenAI, Provider::Anthropic, Provider::Gemini, Provider::OpenRouter, Provider::Compatible, Provider::Llama];

fn with_key(p: Provider, url: &str) -> Config {
    static KEY: std::sync::Once = std::sync::Once::new();
    KEY.call_once(|| unsafe { std::env::set_var("LUPA_TEST_KEY", "test-key") });
    Config { provider: Some(p), key_env: Some("LUPA_TEST_KEY".into()), ..cfg(url) }
}

fn block(i: u32, start: Value, deltas: &[Value]) -> Vec<Value> {
    let mut v = vec![json!({"type":"content_block_start","index":i,"content_block":start})];
    v.extend(deltas.iter().map(|d| json!({"type":"content_block_delta","index":i,"delta":d})));
    v.push(json!({"type":"content_block_stop","index":i}));
    v
}

fn opening(p: Provider) -> Vec<Value> {
    match p {
        Provider::Anthropic => vec![json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"m","stop_reason":null,"usage":{"input_tokens":50,"cache_creation_input_tokens":10,"cache_read_input_tokens":40,"output_tokens":1}}}), json!({"type":"ping"})],
        Provider::Gemini => vec![],
        Provider::OpenRouter => vec![json!(": OPENROUTER PROCESSING")],
        _ => vec![json!({"id":"c","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}],"usage":null})],
    }
}

fn words(p: Provider, parts: &[&str]) -> Vec<Value> {
    match p {
        Provider::Anthropic => block(0, json!({"type":"text","text":""}), &parts.iter().map(|t| json!({"type":"text_delta","text":t})).collect::<Vec<_>>()),
        Provider::Gemini => parts.iter().map(|t| json!({"candidates":[{"content":{"role":"model","parts":[{"text":t}]},"index":0}]})).collect(),
        _ => parts.iter().map(|t| text(t)).collect(),
    }
}

fn two_calls(p: Provider) -> Vec<Value> {
    let bits = |s: [&str; 3]| s.map(|b| json!({"type":"input_json_delta","partial_json":b}));
    let (a, b) = (["", "{\"target\":", " \"a b\"}"], ["", "{\"tar", "get\": \"c\"}"]);
    match p {
        Provider::Anthropic => [
            block(0, json!({"type":"thinking","thinking":"","signature":""}), &[json!({"type":"thinking_delta","thinking":"mull one"}), json!({"type":"signature_delta","signature":"sig-1"})]),
            block(1, json!({"type":"redacted_thinking","data":"sig-2"}), &[]),
            block(2, json!({"type":"thinking","thinking":"","signature":""}), &[json!({"type":"thinking_delta","thinking":""}), json!({"type":"signature_delta","signature":"sig-3"})]),
            block(3, json!({"type":"tool_use","id":"toolu_1","name":"open","input":{}}), &bits(a)),
            block(4, json!({"type":"tool_use","id":"toolu_2","name":"open","input":{}}), &bits(b)),
        ].concat(),
        Provider::Gemini => vec![
            json!({"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"open","args":{"target":"a b"}},"thoughtSignature":"sig-1"}]},"index":0}]}),
            json!({"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"open","args":{"target":"c"}}}]},"index":0}]}),
        ],
        _ => {
            let more = |i: u32, args: &str| json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":i,"function":{"arguments":args}}]}}]});
            let mut v = if p == Provider::OpenRouter { vec![json!({"choices":[{"index":0,"delta":{"reasoning_details":[{"type":"reasoning.encrypted","data":"sig-1","index":0}]}}]})] } else { vec![] };
            v.extend([call(0, "call_1", "open", a[0]), more(0, a[1]), more(0, a[2]), call(1, "call_2", "open", b[0]), more(1, b[1]), more(1, b[2])]);
            v
        }
    }
}

fn closing(p: Provider, calls: bool) -> Vec<Value> {
    let why = if calls { "tool_calls" } else { "stop" };
    match p {
        Provider::Anthropic => vec![json!({"type":"message_delta","delta":{"stop_reason":if calls { "tool_use" } else { "end_turn" },"stop_sequence":null},"usage":{"output_tokens":7}}), json!({"type":"message_stop"})],
        Provider::Gemini => vec![json!({"candidates":[{"content":{"role":"model","parts":[{"text":""}]},"finishReason":"STOP","index":0}],"usageMetadata":{"promptTokenCount":100,"cachedContentTokenCount":40,"candidatesTokenCount":5,"thoughtsTokenCount":2,"totalTokenCount":107}})],
        Provider::Compatible => vec![end(why)],
        _ => { let mut e = end(why); let usage = e["usage"].take(); vec![e, json!({"choices":[],"usage":usage})] }
    }
}

fn whole(p: Provider, middle: Vec<Value>, calls: bool) -> Say {
    let v = [opening(p), middle, closing(p, calls)].concat();
    if matches!(p, Provider::Anthropic | Provider::Gemini) { Say::Closed(v) } else { Say::Sse(v) }
}

fn answered(mut h: Vec<Msg>, t: &Turn) -> Vec<Msg> {
    h.push(Msg::Assistant(t.clone()));
    h.extend(t.calls.iter().map(|c| Msg::Tool { id: c.id.clone(), name: c.name.clone(), out: "ok".into() }));
    h
}

#[tokio::test]
async fn every_provider_streams_text_and_split_calls_and_counts_tokens() {
    for p in ALL {
        let (url, seen) = mock(vec![whole(p, two_calls(p), true), whole(p, words(p, &["Hel", "lo"]), false)]).await;
        let (m, bits) = (Llm::new(with_key(p, &url)).unwrap(), Mutex::new(vec![]));
        let first = m.turn("sys", &hist(), &tool(), &|_| {}).await.unwrap();
        assert_eq!(first.calls.iter().map(|c| (c.name.as_str(), c.args.clone())).collect::<Vec<_>>(), [("open", json!({"target":"a b"})), ("open", json!({"target":"c"}))], "{p:?}");
        assert_ne!(first.calls[0].id, first.calls[1].id, "{p:?}");
        let t = m.turn("sys", &answered(hist(), &first), &tool(), &|t| bits.lock().unwrap().push(t.to_string())).await.unwrap();
        assert_eq!((t.text.as_str(), bits.into_inner().unwrap()), ("Hello", vec!["Hel".to_string(), "lo".into()]), "{p:?}");
        for t in [&first, &t] { assert_eq!(t.usage, Usage { calls: 1, retries: 0, input: 100, cached: 40, output: 7 }, "{p:?}") }

        let seen = seen.lock().unwrap();
        let (path, auth, schema) = match p {
            Provider::Anthropic => ("/v1/messages", "x-api-key: test-key", "/tools/0/input_schema"),
            Provider::Gemini => ("/v1/models/m:streamgeneratecontent?alt=sse", "x-goog-api-key: test-key", "/tools/0/functionDeclarations/0/parametersJsonSchema"),
            _ => ("/v1/chat/completions", "authorization: bearer test-key", "/tools/0/function/parameters"),
        };
        for r in seen.iter() {
            let head = r["head"].as_str().unwrap();
            assert_eq!(head.lines().next(), Some(format!("post {path} http/1.1").as_str()), "{p:?}");
            assert!(head.lines().any(|l| l == auth), "{p:?} {head}");
            assert_eq!(r.to_string().matches("test-key").count(), 1, "{p:?}: the key is in one header and nowhere else");
            assert_eq!(r.pointer(schema).unwrap()["required"], json!(["target"]), "{p:?}");
            assert_eq!(r.pointer("/system/0/cache_control/type") == Some(&json!("ephemeral")), p == Provider::Anthropic, "{p:?}: tools and rules are cached");
            match p {
                Provider::Anthropic => assert!(head.contains("anthropic-version: ") && r["stream"] == true && r["max_tokens"].is_u64()),
                Provider::Gemini => {}
                _ => assert_eq!((&r["stream"], &r["stream_options"]["include_usage"]), (&json!(true), &json!(true)), "{p:?}"),
            }
        }
        let back = &seen[1];
        match p {
            Provider::Anthropic => {
                assert_eq!(back["messages"][1]["content"], json!([
                    {"type":"thinking","thinking":"mull one","signature":"sig-1"}, {"type":"redacted_thinking","data":"sig-2"}, {"type":"thinking","thinking":"","signature":"sig-3"},
                    {"type":"tool_use","id":"toolu_1","name":"open","input":{"target":"a b"}}, {"type":"tool_use","id":"toolu_2","name":"open","input":{"target":"c"}},
                ]));
                let ids: Vec<_> = back["messages"].as_array().unwrap()[2..].iter().flat_map(|m| m["content"].as_array().unwrap()).map(|c| c["tool_use_id"].clone()).collect();
                assert_eq!(ids, ["toolu_1", "toolu_2"]);
            }
            Provider::Gemini => {
                assert_eq!(back["contents"][1]["parts"], json!([{"functionCall":{"name":"open","args":{"target":"a b"}},"thoughtSignature":"sig-1"}, {"functionCall":{"name":"open","args":{"target":"c"}}}]));
                assert_eq!(back["contents"][2]["parts"].as_array().unwrap().iter().map(|p| &p["functionResponse"]["name"]).collect::<Vec<_>>(), ["open", "open"]);
            }
            _ => {
                assert_eq!([3, 4].map(|i| back["messages"][i]["tool_call_id"].clone()), ["call_1", "call_2"], "{p:?}");
                assert_eq!(back["messages"][2]["reasoning_details"][0]["data"], if p == Provider::OpenRouter { json!("sig-1") } else { Value::Null });
            }
        }
    }
}

#[tokio::test]
async fn a_model_change_keeps_the_conversation_and_leaves_hidden_thoughts_behind() {
    for (a, b) in ALL.into_iter().flat_map(|a| ALL.map(|b| (a, b))).filter(|(a, b)| a != b) {
        let (one, _) = mock(vec![whole(a, two_calls(a), true)]).await;
        let (two, seen) = mock(vec![whole(b, words(b, &["ok"]), false)]).await;
        let all = Models::new(with_key(a, &one), BTreeMap::from([("next".into(), with_key(b, &two))]), false).unwrap();
        let t = all.turn("sys", &hist(), &tool(), &|_| {}).await.unwrap();
        all.choose("next").unwrap();
        assert_eq!(all.turn("sys", &answered(hist(), &t), &tool(), &|_| {}).await.unwrap().text, "ok", "{a:?} {b:?}");
        let sent = seen.lock().unwrap()[0].to_string();
        let ids: Vec<&str> = sent.split('"').filter(|s| s.starts_with("call") && !s.starts_with("call_id")).collect();
        assert!(ids.iter().all(|i| b == Provider::Gemini || !i.contains('#')), "{a:?} {b:?} {ids:?}");
        assert!(sent.contains("a b") && !sent.contains("sig-") && !sent.contains("mull"), "{a:?} {b:?} {sent}");
    }
}

#[tokio::test]
async fn every_provider_can_be_interrupted_and_a_cut_stream_is_an_error() {
    for p in ALL {
        let mut part = [opening(p), words(p, &["half", "x"])].concat();
        part.truncate(part.len() - if p == Provider::Anthropic { 2 } else { 1 });
        let (url, seen) = mock(vec![Say::Hold(part.clone()), Say::Broken(part.clone()), Say::Closed(part), whole(p, words(p, &["back"]), false)]).await;
        let (m, heard) = (Llm::new(with_key(p, &url)).unwrap(), tokio::sync::Notify::new());
        let h = hist();
        let hear = |t: &str| if t == "half" { heard.notify_one() };
        tokio::select! {
            r = m.turn("s", &h, &[], &hear) => panic!("{p:?} {r:?}"),
            _ = heard.notified() => {}
        }
        tokio::time::timeout(Duration::from_secs(5), async { while !seen.lock().unwrap().contains(&json!("hung up")) { tokio::time::sleep(Duration::from_millis(5)).await } }).await.expect("the request is dropped");
        for how in ["broken", "closed"] {
            let r = m.turn("s", &h, &[], &|_| {}).await;
            assert!(r.is_err(), "{p:?} {how} {r:?}");
        }
        assert_eq!(m.turn("s", &h, &[], &|_| {}).await.unwrap().text, "back", "{p:?}");
    }
}

#[tokio::test]
async fn every_provider_error_has_its_kind() {
    let open = |code, body, want| (vec![Provider::OpenAI, Provider::OpenRouter, Provider::Compatible, Provider::Llama], Say::No(code, body), want);
    let claude = |code, body, want| (vec![Provider::Anthropic], Say::No(code, body), want);
    let google = |code, body, want| (vec![Provider::Gemini], Say::No(code, body), want);
    for (who, say, want) in [
        open(401, r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error","code":"invalid_api_key"}}"#, Kind::Key),
        open(429, r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error","code":"slow_down"}}"#, Kind::Limit),
        open(400, r#"{"error":{"code":400,"message":"the request exceeds the available context size","type":"exceed_context_size_error","n_prompt_tokens":9000,"n_ctx":4096}}"#, Kind::TooLong),
        open(500, r#"{"error":{"message":"The server had an error"}}"#, Kind::Outage),
        open(503, r#"{"error":{"code":503,"message":"Loading model","type":"unavailable_error"}}"#, Kind::Outage),
        claude(401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#, Kind::Key),
        claude(429, r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow"}}"#, Kind::Limit),
        claude(500, r#"{"type":"error","error":{"type":"api_error","message":"internal"}}"#, Kind::Outage),
        claude(529, r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#, Kind::Outage),
        google(400, r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"API_KEY_INVALID","domain":"googleapis.com"}]}}"#, Kind::Key),
        google(400, r#"{"error":{"code":400,"message":"Invalid value","status":"INVALID_ARGUMENT"}}"#, Kind::Rejected),
        google(403, r#"{"error":{"code":403,"message":"denied","status":"PERMISSION_DENIED"}}"#, Kind::Key),
        google(429, r#"{"error":{"code":429,"message":"quota","status":"RESOURCE_EXHAUSTED"}}"#, Kind::Limit),
        google(503, r#"{"error":{"code":503,"message":"overloaded","status":"UNAVAILABLE"}}"#, Kind::Outage),
        (vec![Provider::OpenRouter], Say::Sse(vec![json!({"object":"chat.completion.chunk","error":{"code":429,"message":"Rate limit exceeded"},"choices":[{"index":0,"delta":{"content":""},"finish_reason":"error"}]})]), Kind::Limit),
        (vec![Provider::Anthropic], Say::Closed(vec![json!({"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}})]), Kind::Outage),
    ] {
        for p in who {
            let (url, _) = mock(vec![say.clone()]).await;
            let f = kind(go(Config { retries: Some(0), ..with_key(p, &url) }).await);
            assert_eq!(f.kind, want, "{p:?} {f}");
            assert!(!f.to_string().contains("test-key"));
        }
    }
}

#[tokio::test]
async fn every_provider_can_answer_in_checked_json() {
    for p in ALL {
        let say = |parts: &[&str]| whole(p, words(p, parts), false);
        let (url, seen) = mock(vec![say(&["sure!"]), say(&["{\"tool\":\"open\",", "\"args\":{}}"]), say(&["{\"tool\":\"open\",\"args\":", "{\"target\":\"a\"}}"])]).await;
        let t = go(Config { calls: Some(Calls::Json), ..with_key(p, &url) }).await.unwrap();
        assert_eq!((t.calls.len(), &t.calls[0].args), (1, &json!({"target":"a"})), "{p:?}");
        assert_eq!(t.usage, Usage { calls: 3, retries: 0, input: 300, cached: 120, output: 21 }, "{p:?}");
        let seen = seen.lock().unwrap();
        assert!(seen.iter().all(|r| r.get("tools").is_none() && r.to_string().contains("Tools:")), "{p:?}");
        assert!(seen[2].to_string().contains("args.target is missing"), "{p:?}");
    }
}

#[tokio::test]
async fn a_chatgpt_plan_gets_grouped_tools_and_none_of_the_fields_it_refuses() {
    let item = json!({"type": "function_call", "id": "f", "call_id": "c1", "namespace": "desktop", "name": "open", "arguments": ""});
    let mut full = item.clone();
    full["arguments"] = json!("{\"target\":\"a\"}");
    let (url, seen) = mock(vec![Say::Closed(vec![
        json!({"type": "response.output_item.added", "output_index": 0, "item": item}),
        json!({"type": "response.function_call_arguments.delta", "output_index": 0, "delta": "{\"target\":\"a\"}"}),
        json!({"type": "response.output_item.done", "output_index": 0, "item": full}),
        json!({"type": "response.completed", "response": {"id": "r", "status": "completed", "model": "m", "output": [full], "usage": {"input_tokens": 100, "output_tokens": 7, "total_tokens": 107}}}),
    ])]).await;
    let m = Llm::new(Config { provider: Some(Provider::ChatGpt), max_tokens: Some(99), reasoning: Some("none".into()), ..cfg(&url) }).unwrap();
    let spec = Spec { name: "open".into(), desc: "open".into(), schema: json!({"type": "object", "properties": {"target": {"type": "string"}}}) };
    let t = m.turn("sys", &[Msg::User("open a".into())], &[spec], &|_| {}).await.unwrap();
    assert_eq!((t.calls[0].name.as_str(), &t.calls[0].args, t.usage.input), ("open", &json!({"target": "a"}), 100));
    let b = seen.lock().unwrap()[0].clone();
    assert_eq!((&b["store"], &b["stream"], &b["instructions"], &b["reasoning"]), (&json!(false), &json!(true), &json!("sys"), &json!({"effort": "none"})));
    assert_eq!((&b["tools"][0]["type"], &b["tools"][0]["tools"][0]["name"]), (&json!("namespace"), &json!("open")));
    for k in ["max_output_tokens", "temperature", "top_p", "user", "metadata", "truncation", "previous_response_id", "prompt_cache_options"] { assert!(b.get(k).is_none(), "{k}") }
}

#[tokio::test]
async fn a_refused_request_says_why() {
    let no = || Say::No(400, r#"{"error": {"message": "That option is not supported.", "type": "invalid_request_error"}}"#);
    let (url, _) = mock(vec![no(), no()]).await;
    let e = Llm::new(cfg(&url)).unwrap().turn("sys", &[Msg::User("a".into())], &[], &|_| {}).await.unwrap_err();
    assert!(e.to_string().contains("That option is not supported. (HTTP 400)"), "{e}");
}
