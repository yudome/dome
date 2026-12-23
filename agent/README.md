# dome agent

dome's voice agent: a lean Rust daemon you talk to (or type to), which works your Hyprland desktop with
keyboard and mouse, opens and organizes files through XDG, and learns from every task. Built from the
"dome voice agent plan".

## Layout

| Part | What it is |
|---|---|
| `crates/core` | the primitives: `Tool` (+ `register!`), `Ctx`, `Screen`, `Input`, `Event`, `Model`, `Ask`, and the agent loop |
| `crates/llm` | `Model` over [genai]: any provider or OpenAI-compatible endpoint, from config; `agentd models` lists which can run `mode = "decide"` |
| `crates/tools` | one file per tool (22), the undo log, and yudaemond actions as tools |
| `crates/memory` | markdown memories in `$XDG_DATA_HOME/dome/memory` (700/600) with a tantivy index |
| `crates/eyes` | element engine: detector (OmniParser `icon_detect_v3` via ONNX, or a flat-UI fallback), OCR (ocrs), numbered marks, per-window cache |
| `crates/hand` | windows (`hyprctl`), capture (`grim`), input through dome-hypr, `wtype` fallback, clipboard paste |
| `crates/voice` | push-to-talk mic (cpal), whisper + Silero VAD (whisper-rs), spoken yes/no |
| `crates/agentd` | the session daemon: socket protocol, confirms, recall, idle close with memory review |
| `crates/dome-ask` | the CLI, equal to voice |
| `crates/bench` | `dome-bench tasks` and `dome-bench game 2048\|balloons\|typing` |
| `dome-hypr/` | Hyprland plugin (C++, hyprpm): a `dome` hyprctl command for input to one window and borders |
| `quickshell/dome/` | the widget under the clock, the status line and reply bubbles |
| `setup/` | systemd user socket + service, Hyprland binds |
| `config/agent.toml` | example config: model, thinking level, voice and eye models |

A new tool is one file:

```rust
#[derive(Deserialize, JsonSchema)]
pub struct Open { target: String }
impl Tool for Open {
    const NAME: &'static str = "open";
    const DESC: &'static str = "Open a path or URL with its default app.";
    async fn run(self, cx: Ctx) -> Result<Out> { /* … */ Ok("opened".into()) }
}
register!(Open);
```

## Build and set up

```sh
cargo build --release -p agentd -p dome-ask --features agentd/cuda          # whisper on CUDA; add agentd/onnx,agentd/ocrs for the full element engine
install -Dm755 target/release/{agentd,dome-ask} -t ~/.local/bin
install -Dm644 config/agent.toml ~/.config/dome/agent.toml   # pick your model here
install -Dm644 setup/agentd.{socket,service} -t ~/.config/systemd/user && systemctl --user enable --now agentd.socket
# hyprland.conf: source = <repo>/setup/hyprland.conf ; plugin: hyprpm add <repo> && hyprpm enable dome-hypr
# quickshell: copy quickshell/dome next to your shell.qml and add `DomeOverlay {}`
dome-ask "open my newest screenshot"
```

Models to download yourself (paths go in `agent.toml`): whisper `ggml-large-v3-turbo.bin` and
`ggml-silero-v5.1.2.bin`; optionally OmniParser `icon_detect` exported to ONNX
(`yolo export model=icon_detect/model.pt format=onnx`) and ocrs' `text-detection.rten` / `text-recognition.rten`.

## Tests

`cargo test --workspace` (44 tests, including an end-to-end session over the socket with the real CLI) and
`node bench/games/games.test.js`. `bench/mock_model.py` is a fake OpenAI-compatible server for running the real
binaries without a key.

## Placeholders

yudaemond's socket path, its `describe`/`call` messages and its action names (`crates/tools/src/daemon.rs`)
are placeholders until checked against yudaemond's hub.
