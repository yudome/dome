# Lupa

Lupa, dome's agent: a lean Rust daemon you talk to (or type to), which works your Hyprland desktop with
keyboard and mouse, opens and organizes files through XDG, and learns from every task. Built from the
"dome voice agent plan".

## Layout

| Part | What it is |
|---|---|
| `crates/core` | the primitives: `Tool` (+ `register!`), `Ctx`, `Screen`, `Input`, `Event`, `Model`, `Ask`, and the agent loop |
| `crates/llm` | `Model` over [genai]: a profile per provider (OpenAI, a ChatGPT plan, Anthropic, Gemini, OpenRouter, compatible, llama), retries, keys, the local `llama-server`, checked JSON for models without tool calls, and the choice between models; `agentd models` lists the models on your key and whether thinking can be off. `agentd login` signs in to ChatGPT so `provider = "chatgpt"` uses that plan instead of a key, `agentd logout` ends it; the sign-in is kept in `credentials/chatgpt.json` under the data folder |
| `crates/client` | `yudae-client`, the one way to talk to yudaemond |
| `crates/tools` | one file per tool: `open files organize undo desktop system settings vm clipboard verify discover observe mouse keyboard type wait memory delegate choose show`, and `bash` when `session.shell` is on. Most are thin calls to yudaemond, which owns the work. `risk.rs` asks before a click, key or text that deletes, sends, buys or runs something |
| `crates/memory` | markdown memories in `$XDG_DATA_HOME/dome/memory` (700/600) with a tantivy index |
| `crates/eyes` | element engine: detector (OmniParser `icon_detect_v3` via ONNX, or a flat-UI fallback), OCR (PP-OCR on the GPU, or `tesseract` in a build without CUDA), ids that stay with their element, and only the changed part read again. Pixels never leave this crate and `hand`: the model gets text |
| `crates/hand` | loads window frames from yudaemond and scales what `eyes` finds to window coordinates. Input goes through `input.send` and `input.paste` |
| `crates/voice` | `dome-speech`: the one speech worker for the microphone and the computer's sound, driven by the daemon over stdin/stdout (TinyASR and Silero VAD on the CPU, `pw-record`) |
| `crates/agentd` | the session daemon: socket protocol, confirms, recall, token budgets, plain commands that need no model (`direct.rs`), idle close with memory review |
| `crates/lupa` | `lupa`, the terminal UI and the CLI, equal to voice |
| `crates/remote` | `dome-remote`: lets paired computers reach this one, each with its own rights, see Remote |
| `crates/bench` | `dome-bench jobs [rounds]` (real file jobs, some with planted instructions; nothing is approved), `dome-bench game 2048\|balloons\|typing\|clicks`, `dome-bench long [name]`, `dome-bench arena <folder> [task]` (Skydive-Arena, from the `skydive-arena` folder of a [MiniSkydive](https://github.com/MiG-NJU/MiniSkydive) clone, Apache-2.0; without a name only the tasks that need no hearing) |
| `config/agent.toml` | example config: model, thinking level and eye models |

A new tool is one file:

```rust
#[derive(Deserialize, JsonSchema)]
pub struct Roll { sides: u64 }
impl Tool for Roll {
    const NAME: &'static str = "roll";
    const DESC: &'static str = "Roll a die.";
    async fn run(self, cx: Ctx) -> Result<Out> { /* … */ Ok("4".into()) }
}
register!(Roll);
```

## Build and set up

```sh
nix run .#build -- lupa && nix run .#install -- lupa
nix run .#run -- link && systemctl --user enable --now agentd.socket
install -Dm644 daemon/agent/config/agent.toml ~/.config/dome/agent.toml
lupa                                          # the terminal UI
lupa "open my newest screenshot"              # one request, then out; also reads a pipe
lupa app                                      # the chat app in its own window
lupa --private "what is in my notes folder"   # only a local model may see it
lupa --model home                             # switch; --stop cancels, --sub prints events
```

The terminal UI writes the chat into the terminal's own scrollback, once and in order (`paper.rs`); only the live text, the question and the input below it are redrawn, so scrolling, search and selection are the terminal's. Memory, history and usage open on the alternate screen. In the terminal UI, `/` lists the commands: `/new`, `/memory`, `/history`, `/jobs`, `/usage`, `/model`, `/load`, `/unload`, `/private`, `/login`, `/logout`, `/plan`, `/stop`, `/clear`, `/help` and `/quit`. Memory, history and usage come from yudaemond (`lupa.shelf`, `lupa.usage`, `memory.*`), and so does the ChatGPT sign-in (`lupa.plan`); the rest goes to the agent socket below.

`nix run .#build -- lupa` builds `agentd` with `onnx` enabled. OCR and the icon detector then run on the GPU and fail with a message instead of using the CPU. Speech runs on the CPU, on four threads. A local GGUF gets every layer on the GPU unless `gpu_layers` says otherwise.

## Scripts, commands and restarts

She has one way to act: the tool `execute`. She writes a script for the whole job, JavaScript run by PsychoScript without network, files or timers of its own. Every call in it takes the normal way (permission, undo, stop) and a no ends the script.

`bash` looks in a read-only box without network; hidden files are covered in your home, the working folder and folders named in the command, up to 2000 folders and 400 files; a command that changes something is shown and asked first. `shell = false` under `[session]` in `agent.toml` turns it off.

A job that is running when `agentd` is asked to stop goes to `parked.json` in the state directory (0600) and goes on at the next start, within 10 minutes. Private turns are not kept, and after a crash nothing is repeated: the cut off answer says what was done and what is unsure. A question that was open is asked again, on the screen even when the job came from a terminal.

## Planned jobs

"Every weekday at 9, sort my Downloads" makes a job (tool `jobs`, asked first); yudaemond keeps it and starts it (`docs/daemon.md`). It runs alone with only what needs no yes. At the first question it stops, keeps its place in `waiting/<job>.json` (0600) and says in the chat what it wants. A plain yes right after goes on from there and counts for that one question; a no forgets it. A job cannot plan jobs. Stop, and locking the screen, end one that runs. `/jobs` lists and removes them (`crates/agentd/src/jobs.rs`).

## Socket

`$XDG_RUNTIME_DIR/dome/agent.sock`, one JSON object per line. The shell never opens it: yudaemond's `lupa` provider
does, connects on the first use and publishes the `lupa` snapshot key.

| Line in | Does |
|---|---|
| `{"sub":true}` | answers `session` (id and recent turns), `models` and any question that still waits, then streams every event; `models` tells the model in use and `offers` every one that can be picked; `ask` on the same connection adds no second copy |
| `{"ask":{"text","from","cwd"?,"local"?}}` | one turn; `from` is `shell`, `voice`, `cli` or, from yudaemond with a `job` number, `job`, all in one session and history. `local` keeps it on this computer: a local model answers or the turn fails, and remote models never see it later |
| `{"model":"name"}` | use this model from the next turn on: an id from `offers`, a name, or `cloud` / `local` for the last one used there. Kept across restarts; answers a `models` event |
| `{"logins":true}` | answers `logins`: every provider and whether it has a key |
| `{"key":{"id","key"}}` | keep an API key for a provider (0600, in `~/.local/share/dome/credentials`), or remove it with `null`; no event ever holds a key |
| `{"chats":true}`, `{"resume":"s1"}` | the earlier chats as a `chats` event; go on with one, answered by `session` |
| `{"plan":true}` or `{"plan":false}` | sign in with a ChatGPT plan (an `open` event carries the page) or stop waiting, or sign out; `models` events tell `plan`: `off`, `out`, `waiting`, `in` |
| `{"new":true}` | forget the open talk and start a new session; waits for the open turn and answers a `session` event |
| `{"load":"name"}` or `{"load":null}` | load a local model now and use it, or unload it; waits for the open turn, and only one local model is loaded at a time |
| `{"confirm":{"id","yes","text"?}}` | answer the pending question; `text` is the picked choice or the typed answer |
| `{"stop":true}` | the one way to cancel: drops the recording, interrupts the model and tools, ends queued turns, refuses the confirmation |

Every turn is an `ask` event and one `end` event: `completed`, `cancelled`, `timed_out` (the model went silent), `refused` (by the user, the model or the day's budget), `partial` (step, token or length limit) or `failed`. A turn that used a model also sends `usage` for the turn, the session and the day, retries included.

A `confirm` event is a yes or no, a pick (`choices`, each with `label` and maybe `at`) or a text (`fill`). A `show` event points at an element and may carry a stroke (`to`). What has a place on the screen gets a `bubble` box beside it (`crates/agentd/src/ui.rs`), on the monitor of its target and never over another choice. Only a yes to `ask` lets an action through; a pick or a text never does.

Models to download yourself:

- Cloud models: no name is built in. The list comes from models.dev, is read again once a day and holds every model of each provider that has a key; a ChatGPT plan brings its own list. A model in `agent.toml` keeps its settings there, and its provider's other models use the same key.
- OpenCode's free models are served to OpenCode only, so Lupa runs the installed `opencode` for them (`harness.rs`), unchanged and without an account: a new folder each time, so no session is left, every OpenCode tool refused, and `bwrap` hiding the home folder and the session. Lupa's own tools are asked for in checked JSON. Without `opencode` and `bwrap` these models are not offered.
- Language models: any `.gguf` in `~/.local/share/dome/models/llm` (`models_dir`) can be picked, loaded and unloaded by its file name.
- Speech: `nix run .#install -- lupa-speech` downloads [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) (Apache-2.0: 32 MB for English, Spanish, Italian and Portuguese, 4 MB to tell languages apart, 2 MB of Silero VAD) to `~/.local/share/dome/models`, and installs the GPU ONNX Runtime, which text reading uses, in `~/.local/share/dome/speech`. `speechModel` in the shell settings is an unpacked `.tzf` file with `silero_vad.onnx` and `tinylid.bin` beside it; other languages have their own file there. It chooses between `speechLanguages` and favours the words in `speechVocabulary`. The engine is `third-party/tinyasr`.
- Text reading: `PP-OCRv6_small_det_onnx` and `PP-OCRv6_small_rec_onnx` from PaddlePaddle (Apache-2.0) as `det.onnx`, `rec.onnx` and `rec.yml` in `~/.local/share/dome/models/ocr`.
- Optional: OmniParser `icon_detect` exported to ONNX (`yolo export model=icon_detect/model.pt format=onnx`).

## Remote

`yudaemond` starts, watches and stops `dome-remote`; Lupa does not have to run. It uses `iroh`: encrypted end to end, direct when the networks allow it, over a relay when not. No port is opened on the router. The free iroh servers see which computers connect to each other, never what is sent, and their makers do not recommend them for production; `remoteRelay` in `settings/remote.toml` sets an own relay.

```sh
nix run .#install -- lupa && nix run .#install -- dome-app && nix run .#run -- link
yudae remote on                      # off by default, stays as set after a restart
yudae remote link                    # a dome:// link (one use, 5 minutes, 5 tries)
yudae remote devices                 # paired computers
yudae remote rights <id> <preset>    # stats, view (a new computer), terminal, full; or +right and -right
yudae remote remove <id>             # cut one off at once
yudae remote off                     # end every session
dome-remote stop                     # end every session, nobody back in until an unlock in person
```

This computer's key and the paired computers' rights are in `server/` in the state directory (0600). Rights are checked here for every call. The app on this computer runs `dome-remote here` and uses no network.

The app is in `../../apps/dome`: `cargo test` and `cargo run` there, `nix run .#build -- --release dome-app` for the app itself: `target/bin/apps/dome/Dome.app` on a Mac, `target/bin/apps/dome/dome-app` on Linux. `nix run .#install -- dome-app` puts it in `~/Applications` or `~/.local/lib/dome`, and `nix run .#test -- //apps/dome:test` runs its tests. The app icons, `apps/dome/icons/dome.icns` and `apps/dome/icons/dome.png`, are `dome-dark.icns` and `dome-dark-512.png` of `nix run .#run -- icons -- dome`, drawn from `assets/icons/dome.svg`. `cargo run --features devtools -- --list-scenes` there names its made-up screens; `--scene chat --settle --snap out.png` instead draws one without a window. Commands live in `crates/core/src/front.rs`; the app's test fails when it lacks one the terminal has.

One JSON object per line. The first line is `{"v":1}`, or `{"v":1,"pair":{"code","name"}}` from a new computer; the answer is `{"hello":{"v","id","computer","rights"}}` or `{"error"}` and the end. `{"rights"}` follows whenever they change. After that:

| Line in | Does |
|---|---|
| `{"ask":{"text","from"?,"local"?}}`, `{"confirm"}`, `{"model"}`, `{"load"}`, `{"logins"}`, `{"key"}`, `{"chats"}`, `{"resume"}`, `{"new":true}`, `{"stop":true}` | as on the agent socket; `from` is `shell` or `voice`, never `job` |
| `{"call":{"n","name","args"}}` | `shelf`, `jobDrop`, `usage`, `plan` (`in`, `out`) of yudaemond's `lupa`, or `pin`, `correct`, `forget` of its `memory`; answers `{"answer":{"n","ok"}}` or `{"answer":{"n","error"}}` |
| `{"mic":"start"}`, `{"mic":{"pcm"}}`, `{"mic":"stop"}`, `{"mic":"cancel"}` | sound of the other computer, base64 of 16 kHz mono i16, goes to `speech.remote` and is not kept; answers `{"mic":{"state":"on\|done\|failed\|off","text"}}` |
| `{"screen":{"run","output","width","height","fps","window"}}`, `{"screen":null}` | pictures of one monitor as streams, `output` is the one on show and `names` lists them all; when every monitor is off or there is none, a virtual one of the size `window`; `{"pointer":[x,y]}` tells where its pointer is, as parts of the picture, when the pictures do not show it; needs `screen` |
| `{"sound":<run>}`, `{"sound":null}` | what the speakers play, as datagrams; needs `sound` |
| `{"clip":true}`, `{"clip":false}` | the clipboard both ways, as streams; needs `clipboard` |
| `{"input":{"take":"<output>"}}`, `{"input":{"key"\|"button"\|"move"\|"wheel"\|"release"}}`, `{"input":null}` | mouse and keyboard; needs `input` |
| `{"term":{"new"\|"open"\|"do"\|"leave"\|"list"\|"end"}}` | shells that outlive the connection; needs `terminal` |
| `{"call":{"name":"hide","args":{"on","width","height"}}}` | hides the PC's screen and answers with the monitor to watch; needs `hide`, and a ping twice a second. `{"hidden":false}` says that it ended |
| a stream with `{"get"}`, `{"put"}`, `{"list"}` or `{"make"}` | files, each on its own stream: one file down or up, what a folder holds, a new folder; reading needs `files`, writing the right to change them. A whole folder is `list` and `make` plus one copy per file; what is already there stays |
| `{"ping":true}` | answers `{"pong":true}`; a computer silent for 90 seconds is let go |

Pictures never queue. `Pace` in `src/screen.rs` compares how long each one takes with the shortest round trip of the path, lowers the bitrate when that grows, climbs in small steps when it is calm, and drops a picture that is later than 150 ms; the next is then a key picture. The app asks for H.264 when it cannot read HEVC.

Agent events arrive as `{"agent":<event>}`, starting with the session. The agent may close when idle (`state` is `closed`); the computer stays connected and its next message starts the agent again. Anything else is `{"refused"}`.

## Tests

`cargo test --workspace` (including an end-to-end session over the socket with the real CLI) and
`node bench/games/games.test.js`. `bench/mock_model.py` is a fake OpenAI-compatible server for running the real
binaries without a key.

## yudaemond

`crates/client` speaks yudaemond's own protocol: discovery through `daemon.commands`, typed calls, and `Watch` for
snapshots and deltas. Its tests read `daemon/src/core/fixtures/catalog.json`, which a Zig test compares with what
the daemon writes, so the two sides cannot drift apart. A change carries an operation ID (`docs/daemon.md`, Agent
actions): when the answer is lost it is asked for again under the same ID, at most three times, and never runs twice. While yudaemond says it is still running the wait goes on, up to 30 minutes or until a stop.

The model gets the actions listed in `KINDS`, as `desktop`, `system`, `settings` and `vm`, in `crates/tools/src/daemon.rs`. Safety, ranges and hidden flags
come from the live catalogue on every use. A command with an unreadable rule is unavailable.

`XDG_RUNTIME_DIR=... cargo test -p yudae-client -- --ignored` checks a running yudaemond in a VM or sandbox.

The app's icons are data: `apps/dome/icons/logos.json` has a logo per provider or maker (from models.dev and Lobe Icons, both MIT, and Simple Icons), and `apps/dome/icons/makers.json` lists each maker's model families. A new family is one word in that file; a name nobody claims gets its first letter.
