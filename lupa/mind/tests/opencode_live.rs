use std::env;
use std::time::Duration;

use lupa_mind::{
    Action, Backend, Client, ElementMark, Error, OpencodeBackend, Scene, Token, build_request,
};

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
