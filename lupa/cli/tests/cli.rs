use std::path::PathBuf;

use lupa_cli::{Command, Parsed, parse_args, script_to_ops};
use serde_json::{Value, json};

fn parse(args: &[&str]) -> Parsed {
    parse_args(args.iter().map(|arg| (*arg).to_owned()).collect()).unwrap()
}

fn parse_err(args: &[&str]) -> String {
    parse_args(args.iter().map(|arg| (*arg).to_owned()).collect()).unwrap_err()
}

#[test]
fn parses_act_example() {
    let parsed = parse(&["act", "--window", "42", r#"click #12; type #4 "hi"; key ctrl+s"#]);
    assert_eq!(
        parsed,
        Parsed {
            command: Command::Act {
                window: 42,
                script: r#"click #12; type #4 "hi"; key ctrl+s"#.to_owned()
            },
            socket: None
        }
    );
    let parsed = parse(&["act", "key enter"]);
    assert_eq!(
        parsed.command,
        Command::Act { window: 0, script: "key enter".to_owned() }
    );
}

#[test]
fn parses_socket_override_anywhere() {
    let parsed = parse(&["--socket", "/tmp/x.sock", "windows"]);
    assert_eq!(parsed.socket, Some(PathBuf::from("/tmp/x.sock")));
    assert_eq!(parsed.command, Command::Windows);
    let parsed = parse(&["--socket=/tmp/y.sock", "elements", "--window=5", "--json"]);
    assert_eq!(parsed.socket, Some(PathBuf::from("/tmp/y.sock")));
    assert_eq!(
        parsed.command,
        Command::Elements { window: 5, json: true }
    );
    let parsed = parse(&["elements", "--socket=/tmp/z.sock", "--window", "6"]);
    assert_eq!(parsed.socket, Some(PathBuf::from("/tmp/z.sock")));
    assert_eq!(parsed.command, Command::Elements { window: 6, json: false });
}

#[test]
fn parses_elements_find_and_wait() {
    assert_eq!(parse(&["elements"]).command, Command::Elements { window: 0, json: false });
    assert_eq!(
        parse(&["find", "--window", "7", "Save", "As"]).command,
        Command::Find { window: 7, query: "Save As".to_owned() }
    );
    assert_eq!(
        parse(&["wait", "text", "Saved", "--timeout", "5s"]).command,
        Command::Wait {
            window: 0,
            condition: json!({ "kind": "text_appears", "text": "Saved" }),
            timeout_ms: 5_000
        }
    );
    assert_eq!(
        parse(&["wait", "--window", "9", "text-gone", "Saving", "--timeout=500ms"]).command,
        Command::Wait {
            window: 9,
            condition: json!({ "kind": "text_disappears", "text": "Saving" }),
            timeout_ms: 500
        }
    );
    assert_eq!(
        parse(&["wait", "region", "-1", "2", "30", "40", "--timeout", "10m"]).command,
        Command::Wait {
            window: 0,
            condition: json!({ "kind": "region_changes", "rect": { "x": -1, "y": 2, "w": 30, "h": 40 } }),
            timeout_ms: 600_000
        }
    );
    assert_eq!(
        parse(&["wait", "text", "Saved"]).command,
        Command::Wait {
            window: 0,
            condition: json!({ "kind": "text_appears", "text": "Saved" }),
            timeout_ms: 5_000
        }
    );
}

#[test]
fn parses_other_commands() {
    assert_eq!(parse(&["windows"]).command, Command::Windows);
    assert_eq!(parse(&["say", "hello", "world"]).command, Command::Say { text: "hello world".to_owned() });
    assert_eq!(parse(&["stop"]).command, Command::Stop);
    assert_eq!(parse(&["paths"]).command, Command::Paths { key: None, json: false });
    assert_eq!(parse(&["paths", "cache"]).command, Command::Paths { key: Some("cache".to_owned()), json: false });
    assert_eq!(parse(&["paths", "--json"]).command, Command::Paths { key: None, json: true });
    assert_eq!(parse(&["mcp"]).command, Command::Mcp);
    assert_eq!(parse(&["help"]).command, Command::Help);
    assert_eq!(parse(&["--help"]).command, Command::Help);
}

#[test]
fn rejects_bad_cli_args() {
    assert!(parse_err(&[]).contains("missing command"));
    assert!(parse_err(&["bogus"]).contains("unknown command"));
    assert!(parse_err(&["act"]).contains("action script"));
    assert!(parse_err(&["act", "click #1", "click #2"]).contains("one action script"));
    assert!(!parse_err(&["act", "explode"]).is_empty());
    assert!(parse_err(&["act", "--window", "x", "click #1"]).contains("invalid window"));
    assert!(parse_err(&["act", "--timeout", "5s", "click #1"]).contains("--timeout"));
    assert!(parse_err(&["act", "--json", "click #1"]).contains("--json"));
    assert!(parse_err(&["act", "--bogus", "click #1"]).contains("unknown option"));
    assert!(parse_err(&["elements", "extra"]).contains("no positional"));
    assert!(parse_err(&["find"]).contains("needs a query"));
    assert!(parse_err(&["find", "  "]).contains("empty"));
    assert!(parse_err(&["wait"]).contains("needs a condition"));
    assert!(parse_err(&["wait", "text"]).contains("needs a condition"));
    assert!(parse_err(&["wait", "bogus", "x"]).contains("unknown wait condition"));
    assert!(parse_err(&["wait", "region", "1", "2", "3"]).contains("x y w h"));
    assert!(parse_err(&["wait", "region", "1", "2", "0", "4"]).contains("positive"));
    assert!(parse_err(&["wait", "region", "1", "2", "a", "4"]).contains("invalid w"));
    assert!(parse_err(&["wait", "text", "x", "--timeout", "11m"]).contains("timeout"));
    assert!(parse_err(&["wait", "text", "x", "--timeout", "abc"]).contains("invalid timeout"));
    assert!(parse_err(&["windows", "extra"]).contains("no arguments"));
    assert!(parse_err(&["say"]).contains("needs text"));
    assert!(parse_err(&["stop", "extra"]).contains("no arguments"));
    assert!(parse_err(&["mcp", "extra"]).contains("no arguments"));
    assert!(parse_err(&["--socket"]).contains("needs a path"));
    assert!(parse_err(&["--socket="]).contains("needs a path"));
}

fn elements() -> Vec<Value> {
    vec![
        json!({ "id": 12, "rect": { "x": 10, "y": 20, "w": 100, "h": 40 } }),
        json!({ "id": 4, "rect": { "x": 0, "y": 0, "w": 20, "h": 20 } }),
    ]
}

#[test]
fn converts_action_script_to_batch_ops() {
    let ops = script_to_ops(r#"click #12; type #4 "hi"; key ctrl+s"#, &elements()).unwrap();
    assert_eq!(
        ops,
        vec![
            json!({ "op": "move", "x": 60.0, "y": 40.0, "preset": "balanced" }),
            json!({ "op": "click", "button": "left" }),
            json!({ "op": "move", "x": 10.0, "y": 10.0, "preset": "balanced" }),
            json!({ "op": "click", "button": "left" }),
            json!({ "op": "type", "text": "hi" }),
            json!({ "op": "key", "chord": "ctrl+s" })
        ]
    );

    let ops = script_to_ops(r#"type #4 "a;b""#, &elements()).unwrap();
    assert_eq!(ops.len(), 3);
    assert_eq!(ops[2], json!({ "op": "type", "text": "a;b" }));

    let ops = script_to_ops("scroll #12 down 3", &elements()).unwrap();
    assert_eq!(ops[0], json!({ "op": "move", "x": 60.0, "y": 40.0, "preset": "balanced" }));
    assert_eq!(ops[1], json!({ "op": "scroll", "dx": 0.0, "dy": -3.0 }));

    let ops = script_to_ops("key Ctrl+Shift+Enter", &elements()).unwrap();
    assert_eq!(ops, vec![json!({ "op": "key", "chord": "ctrl+shift+enter" })]);
}

#[test]
fn rejects_bad_action_scripts() {
    assert!(script_to_ops("click #99", &elements()).unwrap_err().contains("unknown element #99"));
    assert!(script_to_ops("wait text \"x\"", &elements()).unwrap_err().contains("lupa wait"));
    assert!(script_to_ops("say \"x\"", &elements()).unwrap_err().contains("lupa say"));
    assert!(script_to_ops("delegate \"x\"", &elements()).unwrap_err().contains("delegate"));
    assert!(script_to_ops("done", &elements()).unwrap_err().contains("done"));
    assert!(script_to_ops("", &elements()).unwrap_err().contains("empty"));
    assert!(script_to_ops(r#"type #4 "unterminated"#, &elements()).is_err());
    let too_many: String = (0..33).map(|_| "click #4").collect::<Vec<_>>().join("; ");
    assert!(script_to_ops(&too_many, &elements()).unwrap_err().contains("too many ops"));
}
