# lupa handoff

lupa is a local computer-use agent for Hyprland. It sees the desktop through the accessibility tree, with its own OCR and detector engine as a fallback. It acts through a virtual input seat, and it plans with a local Gemma 4 E2B or an OpenCode cloud model. Most features work in sandboxes. None of it is installed on the user's machine yet. Your job is to ship it.

## Step 0: commit, then split into its own repo

1. Commit everything in `~/dotfiles` in small per-area commits, with one-line messages in the style of `git log --oneline`.
   - Never commit `config/nvim` (not ours), or any path containing "plan" (enforced by `.githooks/pre-commit`).
   - No push.
   - 36 files are uncommitted. Interrupted agents left some of them half-done (see step 1). Commit them as they are, as a snapshot.
2. Create a separate repo `~/lupa`, preserving history: `git subtree split --prefix=lupa -b lupa-split`, then `git init ~/lupa` and pull that branch.
   - It contains the Rust workspace (`lupa/*` crates), `lupa/hypr` (the Hyprland plugin), `lupa/train`, `lupa/bench/games` and `lupa/xmake.lua`.
   - Copy in `vm/scenarios/lupa-*.json` and the lupa docs sections (`docs/perf.md`, the lupa parts of `docs/architecture.md`).
3. What stays in `~/dotfiles` and talks to lupa over its socket/protocol:
   - the daemon provider `daemon/src/providers/lupa/lupa.zig`;
   - the shell UI `shell/features/lupa/`;
   - `xmake.lua` target `lupa-cursors`, plus the `includes(... "lupa")` line.
   Point `~/dotfiles` at `~/lupa`: keep `xmake` building and installing lupa from the new path (an `includes` of an external path or a git submodule, whichever builds cleanly). Grep for every `lupa/` path in `xmake.lua`, `xmake/`, `docs/`, `vm/`, `.agents/skills/` and `AGENTS.md`, and update them.
4. Verify that `xmake build`, `xmake install --dry` (if supported) and `cargo build --release` all work in `~/lupa`. Commit in both repos. Ask the user before pushing anywhere.

From here on, work in `~/lupa`. Touch `~/dotfiles` only for the daemon, shell and Hyprland config.

## Rules (from `~/dotfiles/AGENTS.md`; keep them in the new repo's AGENTS.md)

- **Git:** no git writes unless the user asks; one request covers one commit pass.
- **Installs:** never install packages or run `xmake install`/`yudae restart` on the host without asking.
- **Testing:** test only in your own VM or sandbox (`yudae vm create --sandbox --dev`; destroy it afterwards). Never test on the user's desktop.
- **No synthetic CPU load:**
  - bound background jobs with `setsid timeout --foreground`, and leave nothing running;
  - never `grep -r` into `target/`, `~/lupa-data` or `~/.local/share/opencode`.
- **GPU work** runs only under `flock ~/lupa-data/gpu.lock`.
- **Code style and data:**
  - no comments in code;
  - logic lives in the daemon or Rust, and QML only draws;
  - data lives in `~/lupa-data`, and paths go through `lupa_core::paths`;
  - the maintainer's name appears only in attribution metadata.
- **Ship, don't measure.** One sandbox verification per feature is enough. Don't add new gates, audits or training rounds unless the user asks.

## Current state

- **Host:** the new daemon is installed. `~/.local/bin/lupa` and the Hyprland plugin are OLD builds.
- **Build:** `cargo build --release -p lupa-cli -p lupa-engine` passes on the snapshot. The tests were NOT rerun.
- **Works in sandboxes:**
  - perception: a11y first, with the eyes fallback (~10 ms per screen change on the GPU);
  - typed and voice tasks;
  - the daemon command catalogue, with the confirm pill;
  - instant voice commands: open app, workspace N, scroll, play/pause/next/previous track, mute/volume;
  - safety: authorization from the user's own words only, the lock/cancel input gate, re-resolving the target before acting;
  - memory: redb + BM25 + bge-small;
  - the reflex `watch` loop: aim 750+ hits/min, typing 9.7k WPM on a11y.
- **Models** (all in `~/lupa-data/models`):
  - Gemma 4 E2B Q4_0 + mmproj;
  - Foreword STT r5;
  - detector r2;
  - OCR and icon embedder.

## Tasks, in order

1. **Stabilize the snapshot.**
   - Run, in the lupa workspace: `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`.
   - Run, in dotfiles: `xmake test daemon-tests/zig`.
   - Possibly half-done areas:
     - `omni/src/{core,llama,lib}.rs` and `engine/src/*`: the grounding prompt-template fix and PROTO 4;
     - `agent/src/fast.rs` and `intents/src/lib.rs`: the fast commands;
     - `app/src/shared.rs` and `app/src/daemon.rs`: the lock-subscription rewrite;
     - `agent/src/reflex.rs`: watch safety.
   - Fix what's broken. If a hunk's intent is unclear, revert it rather than guess.
2. **Turn Gemma image-grounding off by default.** This is image → Gemma → point, in `app/src/shared.rs::resolve_point`.
   - It is right about 1 time in 4 (75/280).
   - With the LoRA second context (`models/omni/gemma-grounding-r3.lora.gguf`) it gets 53/280, worse than base, and the cause is unknown.
   - Make it opt-in via config. When neither the a11y list nor the eyes list matches, lupa says it can't find the target. Keep the code.
3. **Enable accessibility for Chromium, Electron and Steam.** They publish no AT-SPI tree by default.
   - Add the right global env/flags in the Hyprland config (`~/dotfiles/hypr`, via `xmake link`): `ACCESSIBILITY_ENABLED=1`, plus `--force-renderer-accessibility` through `chromium-flags.conf` / `electron-flags.conf` or the equivalent.
   - Verify in a sandbox that `lupa elements` lists the buttons of a Chromium page and of one Electron app.
4. **Install on the host, after asking the user.**
   - Run `xmake install` (lupa, engine, worker, plugin, shell, daemon), then `yudae restart`.
   - Check `yudae --json state` for `lupa.running`, and `lupa paths`.
   - The user then tries Super+K with `LUPA_BRAIN=opencode/<free model>`; the local Gemma planner is weak, at ~75% on simple planning.
5. **HiDPI and multi-monitor.**
   - Capture dimensions include the monitor scale, but only the downscale is transmitted (`hypr/lupa.cpp:599-623`, `app/src/capture.rs:100-106,555-571,827-842`).
   - The overlay lives on one screen only (`shell/Root.qml:359`, `shell/features/lupa/LupaOverlay.qml:21-47`).
   - Fix: send a per-window pixel→logical transform, and create one overlay per output. Verify in a VM at 1.5× scale.
6. **Lower priority.**
   - **Allocations:** ~1.2k per frame, 77% of them from parsing the full daemon state JSON just for the lock flag (`app/src/daemon.rs` `spawn_lock_subscription`). Parse a typed struct, or subscribe to the lock field only.
   - **Idle wakeups:** 100/500 ms polling loops at `app/src/engine.rs:794,857,894`, `app/src/lib.rs:582` and `app/src/a11y.rs:375`. Replace them with blocking waits, and keep stop/kill under 200 ms.
   - **Wake coverage:** only 70% across 6 phrases (`bench/src/benches/wake.rs`). Check each phrase, e.g. whether "press one" accepts number words.
   - **Voice `open X`:** it misses when STT garbles the app name ("labor wolf" for librewolf). Fuzzy-match the app name against the installed apps list; the daemon's `rank.zig` already ranks apps.
   - **Delegation:** it ignores the existing verifier (`app/src/delegates.rs`, `delegate/src/verify.rs`) and reports "finished" even on error.
   - **Reflex watch:** it can switch to another field or keep clicking when a dialog appears (`agent/src/reflex.rs:89-201`). Bind the watch to its original target, require a unique match, and stop on a new window or dialog.
   - **Idle footprint:** 495 MB RSS and 312 MB VRAM at idle. Ask the user what should stay loaded.

## Known numbers (recorded in `~/lupa-data/eval/*.json`)

| Area | Numbers |
|---|---|
| Planning | llm-gemma 0.75 |
| Audio/video answers | omni 0.658 |
| Detector | mAP50 0.333 (icons weak) |
| STT, voice commands | test clean / noisy 0.960 / 0.929 |
| STT, fresh commands | 0.887 / 0.835: below the gates, because "open X" app names get garbled |
| Wake model latencies | all pass on a quiet host |
| Eyes latencies | all pass |

## Useful commands

```
yudae vm create --sandbox --dev         # own sandbox; pass its name to every yudae vm verb
yudae vm exec <name> '<cmd>'; yudae vm screenshot <name>; yudae vm destroy <name>
lupa paths --json                        # resolved data dirs
LUPA_BENCH_SANDBOX=1 lupa-bench --filter agent   # game benches (inside a sandbox)
vm/scenarios/lupa-live.json              # live acceptance: typed task in a sandbox
```
