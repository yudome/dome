use dome_core::{serde_json::{self, Value, json}, *};
use dome_llm::{Calls, Config, Llm, Models, Provider, server::{self, Local}, typed};
use std::{collections::BTreeMap, sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};

#[derive(Clone)]
enum Say { Sse(Vec<Value>), Broken(Vec<Value>), Http(u16, &'static str), No(u16, &'static str), Hang }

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
            let sse = |v: &[Value]| v.iter().map(|c| format!("data: {c}\n\n")).collect::<String>();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n";
            let out = match &s {
                Say::Sse(v) => { let b = sse(v) + "data: [DONE]\n\n"; format!("{head}content-length: {}\r\n\r\n{b}", b.len()) }
                Say::Broken(v) => format!("{head}content-length: 99999\r\n\r\n{}", sse(v)),
                Say::Http(code, extra) => format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\n{extra}connection: close\r\ncontent-length: 2\r\n\r\n{{}}"),
                Say::No(code, b) => format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{b}", b.len()),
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
    assert!(t.calls[1].args.get(agent::BROKEN).is_some());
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
    assert!(strict.local() && strict.choose("default").is_err() && strict.list().1 == ["home"]);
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
    let c = Config { provider: Some(Provider::OpenAI), name: "m".into(), key: Some("lupa-test-none".into()), key_env: Some("LUPA_TEST_NONE".into()), ..Default::default() };
    assert_eq!(kind(go(c).await).kind, Kind::Key);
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
import sys, http.server
port = int(sys.argv[sys.argv.index("--port") + 1])
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def out(self, kind, b):
        self.send_response(200); self.send_header("content-type", kind); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self): self.out("application/json", b"{}")
    def do_POST(self):
        self.rfile.read(int(self.headers["content-length"]))
        self.out("text/event-stream", b'data: {"choices":[{"index":0,"delta":{"content":"from here"}}]}\n\ndata: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')
http.server.HTTPServer(("127.0.0.1", port), H).serve_forever()
"#).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let t = go(c(Local { server: Some(fake), ..l })).await.unwrap();
    assert_eq!((t.text.as_str(), t.by.as_str()), ("from here", "llama/m"));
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
    m.turn("s", &hist(), &[spec("open"), spec(agent::SAY)], &|_| {}).await.unwrap();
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
async fn thinking_can_be_off_and_tools_still_forced() {
    let (url, seen) = mock(vec![said("a")]).await;
    let say = Spec { name: agent::SAY.into(), desc: String::new(), schema: json!({"type":"object","properties":{}}) };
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
