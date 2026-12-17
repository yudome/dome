use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use lupa_mind::{
    Action, Backend, ElementMark, LlamaServerBackend, LocalServer, LocalServerOptions, Scene,
    Token, build_request, default_llama_server_binary,
};

fn smallest_model() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let root = home.join(".local/share/lupa/models/llm");
    let mut models = Vec::new();
    for dir in fs::read_dir(root).ok()? {
        let dir = dir.ok()?.path();
        if !dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name.ends_with(".gguf") && !name.starts_with("mmproj") {
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX);
                models.push((size, path));
            }
        }
    }
    models.sort();
    models.into_iter().next().map(|(_, path)| path)
}

#[test]
#[ignore]
fn live_local_llama_returns_valid_action_for_three_marks() {
    let Some(model) = smallest_model() else {
        eprintln!("skip: no local gguf found");
        return;
    };
    let binary = default_llama_server_binary();
    assert!(binary.exists(), "missing llama-server binary: {}", binary.display());
    let options = LocalServerOptions::new(&model)
        .gpu_layers(0)
        .ctx_size(1024)
        .ready_timeout(Duration::from_secs(120));
    let server = LocalServer::start(&options).unwrap();
    println!("server url={} port={} model={}", server.url(), server.port(), model.display());
    let backend = LlamaServerBackend::new(server.url())
        .unwrap()
        .with_timeout(Duration::from_secs(120));
    let scene = Scene {
        screen_text: "A dialog with Save, Cancel and Quit buttons.".to_owned(),
        elements: vec![
            ElementMark { id: 1, text: "Save".to_owned() },
            ElementMark { id: 2, text: "Cancel".to_owned() },
            ElementMark { id: 3, text: "Quit".to_owned() },
        ],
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
    assert!(usage.input_tokens > 0);
    assert!(usage.output_tokens > 0);
    if let Action::Click { element } = action {
        assert!((1..=3).contains(&element));
    }
}
