use lupa_delegate::{
    Event, Harness, OpencodeConfig, OpencodeHarness, Task,
};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lupa-delegate-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
#[ignore = "runs real opencode with a free model"]
fn opencode_free_model_trivial_task() {
    let dir = temp_dir();
    let task = Task::new(
        "Reply with exactly the word pong. Do not use tools.",
        &dir,
    );
    let mut harness =
        OpencodeHarness::new(OpencodeConfig::default()).expect("allowlisted free model");
    harness.start(&task).expect("opencode starts");
    let mut text = String::new();
    let mut done = false;
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        match harness.next_event(Duration::from_millis(200)) {
            Ok(Some(Event::Text(delta))) => text.push_str(&delta),
            Ok(Some(Event::Done)) => {
                done = true;
                break;
            }
            Ok(Some(Event::Error(message))) => panic!("harness error event: {message}"),
            Ok(Some(_)) | Ok(None) => {}
            Err(error) => panic!("next_event failed: {error}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(done, "turn finished before deadline");
    assert!(
        text.to_ascii_lowercase().contains("pong"),
        "unexpected answer: {text}"
    );
    assert!(harness.usage().turns > 0);
    harness.cancel().expect("cancel works");
}
