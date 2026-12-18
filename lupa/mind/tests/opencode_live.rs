use std::env;
use std::fs;
use std::time::{Duration, Instant};

use lupa_mind::{
    Action, Backend, Client, ElementMark, Error, Image, OpencodeBackend, Scene, SessionSpec, Token,
    Usage, build_request,
};
use serde_json::Value;

fn model() -> String {
    env::var("LUPA_OPENCODE_MODEL").unwrap_or_else(|_| "opencode/mimo-v2.6-flash-free".to_owned())
}

fn client() -> Option<Client> {
    Client::discover(Duration::from_secs(10)).ok()
}

#[test]
#[ignore]
fn live_free_model_streams_and_parses_action() {
    let Some(client) = client() else {
        eprintln!("skip: no opencode server discovered");
        return;
    };
    let backend = OpencodeBackend::from_client(client, model())
        .unwrap()
        .with_timeout(Duration::from_secs(60));
    let scene = Scene {
        screen_text: "A dialog with one button labeled Save.".to_owned(),
        elements: vec![ElementMark { id: 1, text: "Save".to_owned() }],
    };
    let req = build_request(&scene, "Click the Save button.");
    let mut out = String::new();
    let mut chunks = Vec::new();
    let usage = backend
        .complete(&req, &mut |Token(text)| {
            chunks.push(text.clone());
            out.push_str(&text);
        })
        .unwrap();
    println!("tokens={chunks:?}");
    println!("output={out:?}");
    println!("usage={usage:?}");
    let action = Action::parse(out.trim()).unwrap();
    println!("action={action:?}");
    assert!(!out.trim().is_empty());
    assert!(usage.output_tokens > 0);
    assert!(!chunks.is_empty());
}

fn live_turn(
    client: &Client,
    session: &str,
    text: &str,
    image: &Image,
) -> Result<(String, Usage), Error> {
    let mut events = client.events(session)?;
    client.prompt_with_image(session, text, Some(image))?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut out = String::new();
    let mut usage = Usage::default();
    let mut saw_token = false;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Timeout);
        }
        let Some(event) = events.next_event(remaining, None)? else {
            return Err(Error::Timeout);
        };
        let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
        let data = event.get("data").cloned().unwrap_or(Value::Null);
        if let Some(session_id) = data.get("sessionID").and_then(Value::as_str)
            && session_id != session
        {
            continue;
        }
        match event_type {
            "session.text.delta" => {
                if let Some(delta) = data.get("delta").and_then(Value::as_str) {
                    out.push_str(delta);
                    saw_token = true;
                }
            }
            "session.text.ended" => {
                if !saw_token
                    && let Some(text) = data.get("text").and_then(Value::as_str)
                {
                    out.push_str(text);
                    saw_token = true;
                }
            }
            "session.step.ended" => {
                if let Some(tokens) = data.get("tokens") {
                    println!("step_tokens_raw={tokens}");
                    usage.input_tokens += number(tokens.get("input"));
                    usage.output_tokens +=
                        number(tokens.get("output")) + number(tokens.get("reasoning"));
                    usage.cached_tokens += number(tokens.pointer("/cache/read"));
                }
            }
            "session.execution.succeeded" => return Ok((out, usage)),
            "session.execution.failed" => {
                let message = data
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("session execution failed");
                return Err(Error::Backend(message.to_owned()));
            }
            "session.execution.interrupted" => return Err(Error::Cancelled),
            _ => {}
        }
    }
}

fn number(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as u64
}

#[test]
#[ignore]
fn live_vision_prompt_and_cached_tokens() {
    let Some(client) = client() else {
        eprintln!("skip: no opencode server discovered");
        return;
    };
    let model = env::var("LUPA_OPENCODE_MODEL")
        .unwrap_or_else(|_| "opencode/nemotron-3.5-super-vl-free".to_owned());
    let path = env::var("LUPA_OPENCODE_IMAGE").expect("LUPA_OPENCODE_IMAGE png path");
    let image = Image::png(fs::read(&path).expect("read image"));
    if model.ends_with("-free") {
        match Client::discover(Duration::from_secs(10))
            .and_then(|probe| OpencodeBackend::from_client(probe, model.clone()))
        {
            Ok(backend) => println!(
                "opencode_backend model={} accepts_images={}",
                backend.model(),
                backend.accepts_images()
            ),
            Err(error) => println!("opencode_backend error={error}"),
        }
    }
    let spec = SessionSpec::new(model.clone())
        .title("lupa-live-image-check")
        .permissions(vec![
            serde_json::json!({"action": "*", "resource": "*", "effect": "deny"}),
            serde_json::json!({"action": "question", "resource": "*", "effect": "allow"}),
        ]);
    let session = client
        .create_session(&spec)
        .unwrap_or_else(|error| panic!("create session for {model}: {error}"));
    println!("session={session} model={model} image={path}");
    let question = "What number is shown in the image? Reply with only the number.";
    let first = live_turn(&client, &session, question, &image);
    match &first {
        Ok((reply, usage)) => println!("turn1_reply={reply:?} turn1_usage={usage:?}"),
        Err(error) => println!("turn1_error={error}"),
    }
    let second = if first.is_ok() {
        live_turn(&client, &session, question, &image)
    } else {
        Err(Error::Backend("turn1 failed".to_owned()))
    };
    match &second {
        Ok((reply, usage)) => println!("turn2_reply={reply:?} turn2_usage={usage:?}"),
        Err(error) => println!("turn2_error={error}"),
    }
    println!("delete_result={:?}", client.delete_session(&session));
    match (first, second) {
        (Ok((first_reply, first_usage)), Ok((second_reply, second_usage))) => {
            assert!(first_reply.contains("42"), "reply {first_reply:?}");
            assert!(second_reply.contains("42"), "reply {second_reply:?}");
            println!("usage1={first_usage:?} usage2={second_usage:?}");
        }
        (first, second) => panic!("live vision check failed for {model}: {first:?} {second:?}"),
    }
}

#[test]
#[ignore]
fn live_free_model_cancels_mid_stream() {
    let Some(client) = client() else {
        eprintln!("skip: no opencode server discovered");
        return;
    };
    let backend = OpencodeBackend::from_client(client, model())
        .unwrap()
        .with_timeout(Duration::from_secs(60));
    let mut req = lupa_mind::Request::default();
    req.messages.push(lupa_mind::Message::user(
        "Count from 1 to 100, separated by single spaces. Output only the numbers.",
    ));
    let cancel = req.cancel.clone();
    let mut got_first = false;
    let result = backend.complete(&req, &mut |_| {
        if !got_first {
            got_first = true;
            cancel.cancel();
        }
    });
    println!("first_token={got_first} result={result:?}");
    assert_eq!(result, Err(Error::Cancelled));
}
