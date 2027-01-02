# Daemon shape

`daemon/` is one process, `dome`. It owns every non-UI job: agent state, sessions, plans, workspaces, tray, audio, network, wallpaper, launcher index, icons, and the VM control plane.

## State flow

```
providers -> hub.snapshot() -> unix socket -> desktop/source -> the shell
```

- Each provider renders one key of the snapshot.
- Apps and icons reuse their encoded JSON until the underlying data changes. Settings encode once per reload and skip notifications when the result is identical.
- One Hyprland event stream refreshes workspaces, windows and screen state in 40 ms batches. Agent activity watches transcript directories and checks for stale sessions at their deadlines. Both reconcile every 30 seconds to recover from missed events.
- `hub.publish()` coalesces a burst of events into one render (16ms gap) and drops a render identical to the last one.
- The IPC server sends the full snapshot to every client, one JSON object per line, unless the client asked for deltas.
- Deltas: `{"sync":true,"delta":true}` answers with the last published body, then every publish sends `{"rev":R,"ts":T,"t":"delta","base":B,...}` carrying only the providers whose render changed since revision `B`. A client whose revision is not `B` sends the same sync again. `desktop/source` keeps one value per provider, so a delta only touches what changed. The shell used to parse the full ~150KB snapshot several times a second; a delta is usually 1-10KB.
- `sync` asks for a snapshot after the commands in the same connection, so a caller always sees its own write.

## IPC messages

- `{"sync":true}` - reply with the current snapshot.
- `{"sync":true,"delta":true}` - reply with the last published body and switch the connection to delta lines.
- `{"cmd":{...}}` - a command; each `{key: body}` goes to the provider with that key.
- `{"dismiss":"id"}` - dismiss a notification or session row.
- `{"refresh":true}` - re-read provider state.
- `{"gaze":true}` - subscribe to pointer lines for the face.

## Layout

- `src/main.zig` - provider wiring, the CLI verb table, appearance and wallpaper commands that span providers.
- `src/headless.zig`, `src/tests.zig`, `src/build_index.zig`, `src/theme_cover.zig` - the other entry points; they stay at the root because Zig only imports files under the root file's folder.
- `src/core/` - `hub.zig` (snapshot render, revision, publish coalescing) and `ipc.zig` (socket server, clients, broadcast; takes the hub as a small `Snapshots` interface).
- `src/cli/` - `cli.zig` (`state`, `doctor`, `bench`, `parity`, `call`, `vm`) and `human.zig`. Imports no providers.
- `src/tools/` - `mem.zig` (`dome mem`: memory and CPU of the shell, Hyprland and dome, budgets, leak and blame runs, docs/perf.md) and `parity.zig`.
- `src/bench/` - the bench runs.
- `src/engines/terminal/` - `engine.zig` (the terminal wallpaper engine; plugin lookup comes through a hook) and `grid.zig` (the wire codec the cli and providers use).
- `src/lib/` - code used twice, grouped: `sys/`, `text/`, `config/`, `net/`, `desktop/`, `media/`, `fs/`. Imports only `lib/`.
- `src/lib/sys/paths.zig` - `stateDir`/`stateFile` under `$XDG_STATE_HOME/dome`, `cacheDir`/`cacheFile` under `$XDG_CACHE_HOME/dome`; State survives a restart: `settings.lua` (the applied wallpaper and its folder, written by `wallpaper.save`), `agent-name`, `wallpaper-videos.json`, `weather/place`, `launcher/{entries,history,position}.txt`, `marks`, `plugins.toml`, `theme.toml`, `build/`, `hypr/{plugins.lua,display.lua,versions.json}`. Cache is rebuilt on demand: `settings.json`, `launcher/usage.txt` and its clip files, `files.idx`, `bar-ink.json`, `claude-plan.json`, `github/`, `weather/current.json`, `tailscale/`, `launcher-index-src/`, `disk.bin`, `nvidia-share/`, `wallpaper/` thumbnails, `scene-<id>.png`.
- `src/services/` - machinery providers share: `loop`, `settings`, `fetch`, `persist`, `jobs`, `usage`. Imports only `lib/`.
- `src/providers/<feature>/` - one folder per feature (`agents`, `desktop`, `system`, `network`, `weather`, `github`, `launcher`, `plugins`, `vms`, `disk`, `files`, `wallpaper`, `settings`); one job per file. Providers import `lib/` and `services/`, and other providers only through a hook passed at start (wired in `main.zig`).

## Command routing

A provider is `hub.Provider.of(T, key, self)`: `T.render` writes its snapshot key, an optional `T.onCommand(value)` takes `{"cmd":{key: value}}` and an optional `T.call(method, args, alloc)` answers `{"call":{"target":key,...}}`. Adding one is `create` plus `hub.add` in `main.zig`. `dome call <target> <method> [args...]` goes to the target's `call`; a method that only its command table lists is sent as `{"cmd":{"<target>":{"<method>":<value>}}}`. With no arg the value is `true`, one arg is a string (or JSON if it parses), several are an array. An args object that already holds the method's own name, like `apps.open {"open":"firefox"}`, is the provider's value as it stands, so the shape the catalogue publishes always works. The daemon routes the target to the provider; the provider validates the method.

## Launcher menus

Menus are the `groups` table in `providers/launcher/launcher.zig`: an id is a path (`appearance/wallpaper/images`), its children are the ids one segment deeper, and a node with a `page` serves its own rows as mode `page:<id>`. Page rows carry `active`, and `thumb`, `surface`, `foreground`, `accents` when they apply; search ranks them with the same scorer as every launcher row. `launcher.activate` with `wallpaper:<path>`, `theme:<id>` (theme and its background), `color:<id>` (theme only) or `font:<family>` (`fontFamily`) applies it in the daemon and leaves the launcher open. Fonts come from libfontconfig directly, read once; the screenshot overlay finds its font through libfontconfig too.

`launcher.history <term>` appends a search term (a repeat moves to the end, newest 100 kept) and `launcher.place {x, y}` stores the card position; both persist under `$XDG_STATE_HOME/dome/launcher/` (`history.txt`, `position.txt`) and come back as `history` and `place` in the `launcher` snapshot.

## Settings

Every settings category is one file under `settings/`. Adding a setting means adding a line to that category's file; a key needs no registration, its type comes from its value. A trailing comment documents it: `# 4..30` is the range, `# icon | text` the choices. All font glyphs live in `icons.toml`.

The files under `settings/` stay the only store; `DOME_SETTINGS` moves them when the repo is read-only, as on NixOS. Edits are one line each, keeping indent, trailing comment and file order; the result is parsed before the atomic write, so a bad edit never lands.

- `settings.get {key?}` returns one value, or the whole flattened map without a key.
- `settings.set {key, value}` finds the category file that owns the key, writes one line there and then the keys that copy or derive from it, in that file or another: `# same as <key>`, and arithmetic or `a ? b : c` comments that name the changed key (`notifyWidth` follows `notifyScale`, `barBorderWidth` follows `barFloating`). The value must have the key's current type: string, bool, integer (a whole float is accepted) or float (an integer is written as `N.0`). Non-ASCII text is written as `\uXXXX` / `\UXXXXXXXX`. Errors: `UnknownKey`, `WrongType`, `Unsupported` (arrays and tables), `NoKey`, `NoValue`.
- `bar.layout {layout}` writes the whole `topbarlayout.json` document atomically after the same `normalize` the bar reader uses accepts it (`NoBar`, `NoLayout`). One widget per line, like the checked-in file.

## Wallpaper

dome picks the wallpaper and the shell draws it (`desktop/shell/src/paper.rs`), one background surface per output; there is no awww.

- Decode: `src/c/imgdecode.c`, by magic bytes. jpg full frames through zune-jpeg and scaled 1/2, 1/4, 1/8 through TurboJPEG while it still covers the output, png through zune-png, rgba scaling through fast_image_resize and png encoding through the png crate, all in the `daemon/image` Rust crate (`daemon/BUCK` fetches the Wayland XMLs and runs wayland-scanner), webp through libwebp, everything else (avif, jxl, gif, tiff) through libav. Still wallpaper thumbnails and previews decode once in-process instead of through vipsthumbnail.
- Draw: the daemon draws nothing. It publishes one entry per output in `ink.papers` (path, video, loop, still pick, sound, fade, paused) and the shell draws them with Rune, video through GStreamer.
- Transitions: `none` or a cross-fade of `wallpaperTransitionMs`. `wallpaper.apply {path, transition?, output?, fade?}`; `wallpaperTransition` picks the default.
- Ink: measured from the top band of the picture as it covers each output, a video at its still pick. Same luminance rule as awww's `ink.rs`. Each output keeps its own verdict; the `ink` snapshot and `bar-ink.json` keep their shape.
- Video (mp4, webm, mkv, mov): the shell plays it with Rune's player (GStreamer). `wallpaperVideoLoop = false` plays once on apply and settles on the still frame; `true` loops.
- Settle: the playback rate eases from 1x to 0 (`1-(1-u)^curve`) and lands on the still frame, on its next occurrence far enough ahead, looping forward (`desktop/kit/src/video.rs`). `wallpaper.frame {path?, t}` saves the still frame.
- Still frame pick: `src/c/stillpick.c` decodes every frame at 160x90 once, at nice 19, scores motion decay, sharpness, contrast and light, skips frames near scene cuts, and derives the settle length (600-2500ms). `providers/wallpaper/stills.zig` caches it in `$XDG_STATE_HOME/dome/wallpaper-videos.json` by mtime and size, with the user's `restFrame`.
- Still frame app: `dome still [path]` opens `daemon/still.py` (GTK4) on the active wallpaper or `path`. It reads fps, duration and the current still from `wallpaper.filmstrip {path}`, shows frames through ffmpeg and saves with `wallpaper.frame {path, t}`.
- Pause: socket2 events; `wallpaperPause = "fullscreen" | "any-window" | "never"`. A paused video does not decode or play sound.
- Audio: `wallpaperAudio = false` by default, `wallpaperVolume`. When off the video is muted.
- VMs: the host writes `$XDG_RUNTIME_DIR/dome-state/state.json` (and `still.jpg` for videos); the VM control plane shares it read-only as virtiofs tag `dome-state`, `vm/desktop` mounts it at `/run/dome-state`, and the guest daemon shows that image with the host's ink. An explicit `wallpaper.apply` in a guest still draws, for tests.
- Tiles: `$XDG_RUNTIME_DIR/dome-tiles.sock` serves decoded tiles to the shell. A client writes `<w> <h> <path>\n` and reads `<w> <h>\n` plus w*h*4 bytes of RGBA, the image cover-cropped to exactly that size (`wr_tile` in `imgdecode.c`: the decoders above, then a center crop and a scale through fast_image_resize), or `0 0` when it cannot decode. One request per connection; nothing is cached. The native plugin's `image://tile/<w>x<h>/<percent-encoded path>` provider uses it and drops its CPU copy once the texture is uploaded, so a picker tile lives only on the GPU and only while the picker shows it.
- Checks: `dome bench wallpaper <files>` (docs/perf.md).

## Terminal wallpapers

A `wallpaper` plugin (docs/plugins.md) is a terminal program. `src/engines/terminal/engine.zig` runs it and the shell only draws:

```
plugin program --PTY--> libghostty-vt (src/c/term.c) --> cell grid --grid socket--> desktop/shell/src/wall.rs
```

- Spawn: `forkpty`, argv from the manifest, cwd the plugin folder, the parent's environment plus `TERM`, `COLORTERM`, `COLUMNS`, `LINES`; every other fd closed, `PDEATHSIG`. The grid is sized from the focused output's logical size in 10x20 cells and shared by every output and the lock; presenters letterbox.
- One loop thread owns every fd: PTY reads feed libghostty-vt (grapheme clustering on, no scrollback), a frame is cut at the end of each synchronized update (`CSI ? 2026 l`) or after 4 ms of silence (20 ms at most), and frames go out to presenters. Commands only set state and wake it.
- Lifecycle: `SIGTERM` (then `SIGKILL` after 500 ms) on plugin change; a crash restarts after 1 s, logged once; `exit(0)` freezes. The program runs only while a presenter is connected and it is playing or locked, and not paused, hidden by a pause rule or asleep; otherwise it is `SIGSTOP`ped.
- Behaviour: apply plays; `wallpaperSceneSettleMs` (2500, 0 = never) after the program first runs the desktop settles. Settling eases like a video: the scene clock slows from rate 1 to 0 over `wallpaperSceneEaseMs` (1800) along `1-(1-u)^curve` (3); a plugin's `settle`, `ease` and `curve` override both, then the program is stopped on that frame. The lock starts from the stopped moment and ramps up, the mirror of the settle (rate `u^(curve-1)` from 0 to 1 over the same `ease`), plays at full speed for the rest of the lock, and unlock eases to a stop again. `wallpaper.play`, `wallpaper.settle` and `wallpaper.pause true|false` act on the program while a plugin is the wallpaper and do nothing otherwise. `wallpaperPause` rules hide it like a video; logind `PrepareForSleep` stops it. A stopped program's clock is held, so nothing jumps when it resumes.
- Scene clock: the program runs with `LD_PRELOAD=dome-clock.so` (`src/c/clockshim.c`, built to `target/bin/tools/dome-clock.so` and installed to `~/.local/lib/dome/`) and `DOME_CLOCK`, a 48-byte page the daemon maps in `$XDG_RUNTIME_DIR/dome-clock`. The shim answers `clock_gettime` (except `CLOCK_MONOTONIC_RAW`, left real for frame pacing), `gettimeofday` and `time` from that page, so any libc program slows, stops and resumes without knowing; absolute `clock_nanosleep` deadlines are turned back into real time, so the frame pace stays. Programs that read the clock without libc (Go, static binaries) are stopped at the end of the ease instead.
- Ink: unless the manifest sets `ink`, the grid rows under the bar (the bar band from `ink.band`, 10x20 cells) are measured in linear light with the wallpaper ink rule, a glyph counting as a third of its cell. A new verdict goes to the bar once it has held 400 ms, or at once when the scene stops.
- Active value: `wallpaper.apply {path: "plugin:<id>"}` stores `plugin:<id>` as the wallpaper; only plugins the load list enables apply. `activePath` is null for it, so lock and VM-sharing code takes the grid branch. The file wallpaper is taken down while a plugin is active.
- Snapshot: on settle and lock changes the lockscreen profile copies the latest frame to `grid.bin` next to `profile.json`. The lock entry is `{"grid": path, "live": true}` and streams; the greeter's is `"live": false` and shows the file.
- `wallpaper` part: `plugins` (enabled wallpaper plugins: `id`, `value`, `title`, `atlas`, `preview`) for the picker and `plugin` (`id`, `title`, `atlas`, `socket`, `state`, `cols`, `rows`, `seq`, `clients`) for the active one.
- Still: each time the desktop scene stops, the shell saves the presenter's picture (glyphs and bloom) to `~/.cache/dome/scene-<id>.png` and sends `wallpaper.still <id>`; the shell draws it under the live window and at daemon start, so a new session shows the scene before the shell is up.
- Unlock: the desktop presenter is remapped while the lock still holds and the lock lets go on its first `frameSwapped` (at most `lockHandoffMs`), so the desktop never shows its pre-lock frame. The window's namespace `dome-wallpaper-plugin` has no layer animation.
- Video lock: `wallpaperLockLoop = true` loops videos on the lock (the profile's `loop`); the desktop still settles.

### Grid socket

`$XDG_RUNTIME_DIR/dome-grid.sock`, binary, one stream per client. A client gets the current frame on connect, then every new one. Writes never block: a client still sending an older frame gets only the newest when it catches up. At most 16 clients.

Frame: a 22-byte little-endian header, then `cols * rows` cells of 12 bytes.

| field | type | value |
| --- | --- | --- |
| magic | u32 | `YGRD` |
| version | u8 | 1 |
| seq | u32 | frame number |
| cols, rows | u16, u16 | at most 512 x 256 |
| atlas | u8 | 0 `ascii8`, 1 `mono` |
| cellW, cellH | u16, u16 | logical pixels, 10 x 20 |
| bg | u32 | `0xRRGGBB` default background |

A cell is `cp u32` (0 blank; a wide character's second cell is 0), `fg u32` `0xRRGGBB`, `bg u32` `0xRRGGBB` or `0xFFFFFFFF` for the header background. Reverse video is resolved, concealed text is blank. `dome wallpaper grid [frames]` reads frames like a presenter and prints the last one as text.

## VM control plane

The daemon is the only process that talks to QEMU and to guest daemons:

```
host dome --QMP unix socket--> qemu per VM (screendump, input, stop/cont, balloon)
      |
      +--vsock (CID per VM)--> guest dome agent (state, exec)
```

Provider code lives in `src/providers/vms/`: `qmp.zig`, `vsock.zig`, `budget.zig`, `cgroup.zig`, `images.zig`, `guest.zig`, `tier.zig`, `meta.zig`, `boot.zig`, `scenario.zig`. The snapshot publishes a `vms` section. Agents never talk to QEMU or the guest directly.

Guest networking is `vm/net`: one unprivileged network namespace per VM made by `pasta --config-net --no-map-gw`, nft rules inside it, and `passt --one-off` behind QEMU. The rules are built from the host's live addresses at VM start and drop the host's own addresses and prefixes, `10/8`, `172.16/12`, `192.168/16`, `169.254/16`, `100.64/10`, `fc00::/7` and `fe80::/10`. The guest gets the internet but not the host, its LAN or its loopback services; DNS sent to `10.0.2.3` goes through pasta to the host resolver. The host's nft ruleset is never touched. The daemon kills the namespace with the VM, also when a start fails.

Shares (repo, wallpaper, state) are `virtiofsd --readonly`. The state share is `$XDG_RUNTIME_DIR/dome-state`: the wallpaper state, plus `timezone` and `wallpaper` (the path), which the daemon writes before a boot. The wallpaper share is the folder of that wallpaper, mounted at the same path in the guest.

A logind delay inhibitor watches `PrepareForSleep`: before the host sleeps the daemon pauses every hot VM, after it wakes it continues exactly those VMs and sets their clocks.

Images come from `vm/images` (see `docs/vm.md`). When an image in a disk's backing chain sits next to a `vmlinuz` and `cmdline`, the daemon boots that kernel directly (`-kernel`/`-append`, and `-initrd` when there is one); others boot through their firmware. The folder is the one the chain names, never the target of a symlinked disk.

A governor loop every 5s steps idle VMs hot to warm (5 min), warm to parked (15 min), parked to off (60 min, disk kept). Past the idle destroy budget (default 24h, `DOME_VM_IDLE_DESTROY_MS`) it removes the VM and deletes its run dir. Scenario runs delete their VM on success and keep their screenshots.

## Agent actions

A call may carry an `op`: `{"call":{"target","method","args","op":{"id","task","target","generation","confirmedMs","waitMs"}}}`. The shell and CLI send none and never wait. With one, `services/actions.zig` runs it:

- One at a time per target, in arrival order. A target is `host`, `vm:<name>` or `sandbox:<name>`, with `/<window>` when it names a window (`lib/target.zig`). The daemon works the target out from the call and answers `WrongTarget` when the `op` names another.
- `actions.prepare {target, method, args}` returns the target, its `generation`, whether it needs a yes, whether it only reads, and what blocks it. The generation changes on lock, unlock, human takeover, VM restart and daemon restart, so an older approval ends as `TargetChanged`.
- Checked again right before running: `TargetGone`, `HumanControl`, `Locked`, `TargetChanged`, `NeedsConfirm`, `ConfirmExpired` (60 s), `Cancelled`.
- The same `id` returns the first outcome and never runs twice. The last 256 are kept.
- `lupa.stop`, a lock and a lost agent cancel the open turn's task (`<session>/<turn>`). `actions.allow` lifts that again; agentd calls it when it goes on with a parked turn after a restart. It also connects the `lupa` bridge again, so a question that comes back is seen.
- A running action asks `actions.stopped()` between its steps. `StillRunning` tells a client that asks again to keep waiting.

A spec with `.reads = true` changes nothing and skips the queue.

## YudStore

`services/store.zig` keeps Lupa's sessions, actions and memories. One daemon writes; `LOCK` refuses a second.

- `$XDG_DATA_HOME/dome/store`: `MANIFEST` names a generation, `seg-<n>.yud` is its immutable snapshot, `log-<n>.yud` the journal written since. Folder 0700, files 0600.
- `$XDG_CACHE_HOME/dome/store/idx-<n>.yud`: time, session, source and word indexes. Safe to delete; it is rebuilt.
- Integers are little-endian, lengths are bounded, and every header, batch and snapshot has a checksum (`lib/store/`).
- `commit` writes a batch, syncs it, then shows it. After a crash only whole batches come back. A bad batch in the middle is dropped and the rest kept. A bad snapshot or a newer format is refused and left untouched.
- `view()` never waits for a write. Compaction swaps in a new generation and the old one stays mapped until its last reader releases it.
- `forget` hides a record at once and compacts, which removes its content from every file. IDs are never reused.
- A record with a `source` replaces the earlier one with that source.

The `memory` provider exposes it through hidden calls. Its snapshot says only whether it is ready.

## File actions

`services/files.zig` changes files; `providers/files/files.zig` exposes it as `files`.

- `files.plan` returns a preview and a plan id, valid 5 minutes and at most 2,000 items. `files.apply {plan, risk}` runs it once. Plans outside home, that trash over 20 items, that `delete` or `edit`, or that write a file where an earlier action trashed or moved one need `risk`, which asks the user. `delete` is final: it also takes items out of the trash and `files.undo` skips it.
- Every step is checked again before it runs. A file is known by device, inode, creation time, size and modification time; inodes alone are reused. Nothing is overwritten (`renameat2 NOREPLACE`).
- A cancelled task ends `files.apply` and `files.undo` between two steps; `left` counts the rest and what was done can be undone. `files.undo` reverses the last action, also after a restart. Asked with an `op`, it reverses every change of the last task that has any, newest first, and leaves changes made without an `op` alone (`NotFromLupa`). The journal is an `action` record in YudStore with that task, so without the store nothing is changed.
- `edit` swaps every `find` for `text` in text files up to 8 MB, keeping their mode. The new file replaces the old in one exchange (`renameat2 EXCHANGE`) and the old one goes to the trash. Hidden files are skipped, as in `files.read`. `files.read` with `find` returns only the lines that have it and counts them.
- Trash follows the freedesktop spec per mount (`lib/fs/trash.zig`), and `disk.trash` uses it. A failed trash never becomes a delete.
- `organize` sorts by `kind`, `extension`, `month` or `project`, after any name rules; it takes one folder, or files of one folder. A rule matches by glob or by a word in the name, and its folder is made in `to`, else beside the files. With rules and no `by`, the rest is left alone. `project` moves a file into the folder whose whole name it mentions; the longest match wins and the rest are skipped.
- `files.place {path, name?}` gives the real place of a path and refuses private ones: the store, Dome's data and state (pairing keys), and the app's own key. `dome-remote` asks it before every copy.
- `files.watch {path, seconds}` waits up to 60 s for a change. `files.thumbnail` makes or reuses the shared freedesktop thumbnail (256 px) of an image or video (`lib/media/thumbnail.zig`).
- Folder names (`$DOWNLOAD/…`) come from `user-dirs.dirs` (`lib/fs/places.zig`). A folder set to `$HOME` is disabled and refused.
- Not supported: moving a folder to another filesystem (`CrossDevice`).

## Planned jobs

`services/schedule.zig` keeps requests for later in `lupa/jobs.json` in the state directory and calls `fire` when one is due: at a clock time on chosen days, once on a date, once in so many minutes, or every so many minutes (from 5). At most 50. It looks at the clock at least every 30 s, so sleep and clock changes do no harm. A job that came due while the computer was off runs once, late. A start that fails is tried again.

`lupa.jobAdd` (with `dry` it only says when), `lupa.jobDrop` and `lupa.shelf {tab: jobs}` use it, all hidden. A due job goes to the agent as an `ask` from `job`.

## Input

One step list drives the host, sandboxes and VMs. `lib/input/steps.zig` parses it, `services/input.zig` runs it on Wayland through `c/vinput.c`, and `vms.zig` runs it over QMP. Do not add another way to press a key.

`input.send {window?, steps}`, `input.paste {window, text}` and `vms.input {name, steps}` take steps such as `{"do":"click","x":10,"y":20,"count":2}`. `do` is `move`, `by` (dx, dy), `click`, `down`, `up`, `drag` (toX, toY, steps), `scroll` (dx, dy), `key` (`"keys":"ctrl+Shift+t"`, hold in ms), `text` or `wait` (ms). A list may wait 60 s in total. `input.stop` ends the running list and releases its keys and buttons; the agent sends it when an input call is dropped, whoever asked to stop.

- With `window`, points are logical pixels inside that window. `OutsideWindow` and `TargetGone` say what stopped the run.
- `input.send` and `input.paste` with a `window` go through the `lupa-hands` Hyprland plugin when it is loaded: its own pointer and keys, sent to that window only. The window needs no focus, may be covered or on another workspace, and the user's pointer, focus and keys stay theirs. `hyprctl lupa <verb> <address> ...` is the wire. Snapshot `input.pointer` is `{x, y, shape}` while that window is on screen, and the shell draws it.
- When that window already has the user's keyboard focus the plugin sends its keys without a leave or enter, so rename boxes and popups stay open.
- X11 windows, `by` steps, dictation and a session without the plugin use the user's own pointer. That window gets focus first and must keep it: `NotFocused`, `FocusLost`, `Covered`.
- `windows.focus` gives a window focus on purpose. `windows.close {window}` asks one window to close, as its close button does, and says whether it is gone after 3 s.
- `lib/desktop/windowname.zig` is the one place that names a window (its title, else its app, as Super+Tab shows it) and finds one by address, whole name or part of it. `windows.find {name}` is the call; two matches are `SeveralWindows`, never a guess.
- On the user's own pointer the user comes first. If it is not where the last step left it, the run ends with `UserActive`. Stop and lock end it with `Cancelled` and `Locked`. Everything held is released however the run ends.
- Text uses the current layout. Characters it lacks go on its unused keys in a temporary keymap, as many times as needed.
- `input.paste` keeps the clipboard, marks its own text as sensitive so it stays out of the history, and puts the old content back only if nobody copied since.
- `screenshot.frame {window?, since?, wait?}` captures one window natively, also when covered, and leaves raw RGBA in `$XDG_RUNTIME_DIR/dome-frames` (0700, eight files at most). The reader deletes it. `pid` is the window's process. `mark` names the picture; with `since` (a mark) and `wait` (ms, 2000 at most) the answer comes when the compositor has drawn another picture and 50 ms pass without a new one, or when the wait is over.

## Apps and default programs

- `lib/desktop/entry.zig` reads desktop entries: language, actions, quoting, field codes. `services/launch.zig` finds one by id and starts it in its own systemd scope, so it outlives the daemon.
- `apps.launch {target?, app?, action?}` answers `window` with its address, `handed_over` when the process ended without a new window, or `waiting` after 6 s. The app gets environment variables that make Qt, Firefox and Chromium offer their accessibility tree, for that start only; `windows.launch` does not set them. Errors: `NoHandler`, `NotInstalled`, `LaunchFailed`, `NoApp`, `NoAppAction`, `NoTerminal`.
- `apps.compose` opens a draft and never sends it. Attachments work only when the default mail app is Thunderbird, Evolution or KMail; others answer `CannotAttach`, because there is no standard way to pass them.
- `apps.autostart {app, on}` and `apps.startup` keep `$XDG_STATE_HOME/dome/hypr/autostart.lua`, which `config/hypr/session/autostart.lua` adds to its own list. Entries in `~/.config/autostart` are not run: this session does not start `xdg-desktop-autostart.target`.
- `apps.handlers` and `apps.default` use GIO (`c/xdg.c`), so other programs see the same defaults. The repo's list is linked into `~/.local/share/applications`, below the user's own `~/.config/mimeapps.list`.
- A default for folders, web links or `x-scheme-handler/terminal` is also written to `$XDG_STATE_HOME/dome/hypr/programs.lua`, which `config/hypr/session/programs.lua` lays over its own values. Key binds, `$BROWSER` and the launcher follow it (`services/programs.zig`).

## Lupa

`providers/lupa/lupa.zig` is a bridge to `agentd` (`daemon/agent/README.md`) and holds no model, speech or tool logic. Nothing connects at start: the first `open`, `send` or `listen` dials `$XDG_RUNTIME_DIR/dome/agent.sock`, which starts `agentd` through its systemd socket. When the agent exits after its idle time the bridge stays closed until the next use.

- `lupa.shelf {tab, query?}` answers `rows` for `memory` or `history` (`shelf.zig` words them), and `lupa.usage {days}` the `total`, `bars` (one per day, or per hour for a single day) and `models` with the most tokens first. Only the terminal UI (`lupa`, `daemon/agent/crates/lupa`) shows them. `memory.pin`, `memory.correct` and `memory.forget` act on a row; forgetting a request also removes the actions, usage and learned steps that came only from it. `memoryKeepDays` in `settings/lupa.toml` drops old history, never pinned records or preferences.
- `lupa.open`, `lupa.send {text, source?, private?}` (`shell` or `voice`; while a question waits, a short yes or no, the name of a choice or the text it asks for answers it, and anything else declines it and is sent; a private message is answered by a local model or not at all), `lupa.plan {do}` (`in` opens the ChatGPT sign-in page, `out` stops waiting or signs out, `usage` opens the usage page; the state is `plan` in the snapshot), `lupa.listen {mode}` (`start` ends on silence, `hold` ends on `stop`, `toggle`, `keep` drops the recording and leaves the text to the user), `lupa.confirm {id, yes, text?}` (`text` is the picked label or the typed answer), `lupa.retry` (sends the last failed message again), `lupa.place {x, y}` (keeps where the user moved it), `lupa.over {on}` (the mouse is on Lupa, so Hyprland lets go of Super and drag), `lupa.stop`. All hidden from the visible catalogue, so the agent cannot drive itself.
- `lupa.hear {on}` starts or stops hearing what the computer plays for the open task; `lupa.heard` gives the words since the last call with their times. Both are hidden. The snapshot says `hearing` and the pill says it is listening to the PC.
- `lupa.look {scheme?, bubble?}` is visible: it changes the colours of the face (16 schemes) and of the bubbles (`white` unless asked). `look.zig` holds every colour; the choice is kept as `lupaScheme` and `lupaBubble` in `settings/lupa.toml`.
- Snapshot `lupa`: `running`, `state`, `busy`, `level`, `paused`, `heard` (what was understood so far), `session`, `status`, `failure`, `draft`, `last` (the last message, Up in the empty field brings it back), `confirm` (`id`, `text`, `want`: `yes`, `pick` or `fill`, `box` beside its `target`, and the choices split in `placed` and `loose`; null for a question asked from the terminal, which answers it itself), `plan`, `steps` (what the open turn is doing), `control` (Lupa is moving the mouse or typing), `microphone`, `bubble` (a reply or, with `guide`, a teaching step: `text`, `box`, `target` and a stroke `to`), `marks` (what to outline on the screen), `face` (`idle`, `listening`, `thinking`, `working`, `controlling`, `blocked`, `done` for 2.6 s, `error` for 9 s), `bar` (the same, or the harness state while Lupa is idle), `line` (the words of the pill), `retry`, `look` (the colours), `place` (where the user moved it, or null) and the last 20 `turns` (`id`, `from`, `text`, `reply`, `end`). `end` is empty while the turn runs, then `completed`, `cancelled`, `timed_out`, `refused`, `partial` or `failed`.
- `launcher.clipboard` reads the clipboard as text. It always asks, and refuses what a password manager marked. `apps.launch {exact}` opens an app only when the name fits exactly one.
- `launcher.copied` says when something was last copied and how many characters it has, never what it is. `files.contains {path, text}` says whether a text file holds a text, ignoring quote marks, and nothing else about it. `files.changed {path, keep?}` keeps a copy of a text file in memory (8 files, 512 KiB each) and later says which lines differ from it, 10 a side. `files.read {path}` gives the first 8 KB of a text file, whole lines, and how many lines are left (`more`); it only reads ordinary files under the home folder, `/mnt`, `/media`, `/run/media` and `/tmp`, nothing with a dot name in its path. None of them asks, and private paths are refused.
- A message the agent never acknowledged comes back as `draft`; a turn open when the agent dies ends as `failed`. Nothing is resent.

## Speech

`services/speech.zig` owns the microphone and `dome-speech` (`daemon/agent/crates/voice`), the only process that runs the speech model. It has nothing to do with the chat model: dictation and transcription work without `agentd`. The worker starts on first use and is dropped after 300 s without a recording, a file, a voice turn or a question.

- One microphone take and one speaker take at a time, in the same worker and one loaded model. A question (`confirm`) takes the microphone from anything; chat, dictation, launcher and `take` take it from captions and the stop word; anything else is `MicrophoneBusy`. While a task runs, `lupa.hear` listens to what the computer plays (`hear`) beside the microphone. Files wait for the microphone.
- `speech.listen {for, mode, hold?, language?}` for `dictation`, `launcher` and `captions` (what the speakers play), `speech.pause`, `resume`, `stop`, `cancel`, `speech.take` (returns the words to the caller only), `speech.transcribe {path, language?}`, `speech.devices`, `speech.status`. `speech.remote {mode, from?}` listens to a paired computer: `from` is a socket that delivers 16 kHz mono f32, the words are in `remote` of the snapshot. The snapshot `speech` is the subscription.
- Dictation types into the window that had focus at the start, never a line break, never into the chat. If the focus moved nothing is typed; the text stays in `kept` until `speech.insert` or `speech.cancel`.
- A spoken turn listens for "stop" while it runs; other words reach `agentd` as an instruction for the next step of the same turn. A question asked by a spoken turn takes "yes" or "no"; when it deletes, erases, wipes, destroys, empties, kills or powers off, "yes" must come with that word. English and Spanish, `lib/text/spoken.zig`.
- What the computer plays is information, never the user: its words reach the model with the time they were said (`observe` with `sound`), marked as data. They never answer a question or count as a yes. Listening to the PC ends when the turn ends or the screen locks, and no recording file is left.
- Worker protocol, JSON lines: in `start`, `pause`, `resume`, `stop`, `cancel`, `file`; out `listening`, `paused`, `reading`, `level`, `partial`, `final`, `ended`, `error`. Exactly one of `final`, `ended` or `error` closes an id. Output takes mark `final` with `at` (the ms the words began). Only captions send `partial` (`live` in `start`); everything else is read when the key is released or after `speechSilenceMs` of silence. Without a held key it is already read 0.3 s into a pause, and that text is used if nothing more is said. Speech over 24 s is read in parts on the way.
- `pw-record` delivers 16 kHz mono, so PipeWire resamples; it is reopened when a device goes away. Long speech is read in parts cut at pauses, so memory stays bounded. WAV at 16 kHz mono needs nothing else; other files need `ffmpeg`.
- Settings: `settings/speech.toml`.

## Remote

`providers/remote/remote.zig` lets paired computers reach this one through the Dome app. It is off by default (`remoteOn` in `settings/remote.toml`), and works with Lupa stopped.

- The daemon starts `dome-remote run` (`daemon/agent/crates/remote`), restarts it with growing pauses, and ends it at once when remote is switched off. The helper holds the identity, the pairing, the rights and the iroh connection.
- `dome remote on | off | status | link | devices | log | rights <id> <preset | +right | -right>... | remove <id>`. The CLI and the app write the same setting.
- Paired computers never reach `dome.sock`. `dome-remote` passes a fixed list of calls (`src/calls.rs`), each behind one right, checked on this computer for every call. Changing rights, links or devices is accepted only from the computer itself (`dome-remote here`).
- A new computer can only look. Mouse and keyboard, terminal, changing files and answering Lupa each allow almost anything on the computer: they are no wall between a guest and the account.
- The log (`dome remote log`, the last 500 entries) names connections, changed rights and ended processes, never contents.
- The free iroh relays see who connects to whom, never what is sent, and their makers do not recommend them for production. `remoteRelay` takes the address of an own relay.
- Power from afar goes through `lockscreen.turn`, which answers `PowerRefused` when the system says no. It does so after a log out: only someone logged in at the seat may restart, suspend or shut down.
- Over a relay the app says "Slow connection": live screen and sound pause, and copies over 10 MB wait and go on from the same byte once the line is direct. Resources, terminal, Lupa and small copies go on.
- While someone is connected, a sign on every monitor and on the lock screen names them, with **Disconnect** (`remote {disconnect: true}`, `dome-remote stop`). After that no computer gets in again until this one is unlocked in person (`dome-remote let-in`): an unlock while another computer has the mouse and keyboard does not count, nor does one within 2 s after it left. Its terminals end too. Programs that a computer with the terminal, input or change-files right started before stay, and could let it in again: that promise covers computers without those rights.
- `remote.hide {on, by, width?, height?}` hides this computer's screen from whoever sits at it (`providers/remote/cover.zig`), for a computer with the `hide` right. The desktop moves to a virtual monitor (`services/stage.zig`, named `DOME`), the real monitors go black with the sign, and `dome-seat` holds the PC's own keyboards and mice. `remote.beat {by}` comes twice a second from the app; after 2 s without it, or when that session ends, the PC locks and shows everything again. Showing it again on purpose does not lock.
- While remote is on the PC does not suspend. Where a locked PC would (`lockSleepAfterMinutes`), only its monitors go off; a key or a mouse move lights them (`key_press_enables_dpms`, `mouse_move_enables_dpms`).
- When every monitor is off or there is none, the screen worker raises a virtual one, `DOME-2`, as big as the app's window. `dome spare` holds the other end of a pipe and takes it down when the worker ends, also after a kill.
- `dome-seat` (`dome seat`, `providers/remote/seat.zig`) is a small root helper on `/run/dome/seat.sock`, open to this computer's user only. It grabs the input devices in the kernel, so they come back however it ends, and reads Esc and nothing else. Esc held for 3 s ends the session as **Disconnect** does. When the daemon dies or hangs, it comes back locked (the lock flag is on disk while hidden) and input returns as soon as it is, after 10 s at the latest. A desktop that does not lock within 10 s is not shown: its session ends. The seat holds input only for whoever logind says sits here, and for a minute after Esc for nobody. systemd starts it when the daemon asks, and it ends after a minute without work. Without the helper nothing can be hidden.
- After a log out the login screen is reached through the same helper (`providers/remote/greeter.zig`): `dome screen` and `dome hands` find no desktop of their own, ask the seat, and it runs the same worker as the user `greeter`, with the socket as its input and output. It does so only for the user that the login screen was installed for. The daemon also holds the sign there while anyone is connected without a picture. The seat writes the sign to `/run/dome/sign` first and takes it away after the last worker; the greeter draws it and its **Disconnect** opens `/run/dome/greet.sock`, which only `greeter` may. That ends every worker, and the next one to ask runs `dome-remote stop`. This works only while `dome` outlives the log out (`loginctl enable-linger`). `dome-remote` starts a worker again for up to 15 s when the session changes, so picture and input go on through log out and log in.
- When a session that had the mouse and keyboard ends after the PC was unlocked in it, the screen locks again. Watching or reading resources never locks it.
- A computer with an encrypted disk that asks for a password at boot cannot be reached until someone types it there.

`system.resources {sort, query?, open?, graphs?}` measures only when asked, at most once in 0.9 s, so nobody looking costs nothing. `system.end {pid, started, force?}` ends a process only when its start time still matches.
- `dome hands '{"output":…}'` holds a virtual keyboard and pointer for one session and reads one event per line: `key`/`button` with `down`, `x`/`y` as parts of the shown monitor, `wheel_x`/`wheel_y`, `release`. Keys are evdev codes, so the PC's layout decides. When its input ends it releases everything; `dome-remote` therefore closes it and only kills it after a second.
- `dome shell '{"size":[cols,rows]}'` runs one login shell for the Dome app, parsed with ghostty-vt (`engines/terminal/shell.zig`). Each terminal runs in its own systemd user scope, so typed work is not charged to the daemon's service; closing a terminal still ends its process. Orders come in as JSON lines: `text`, `press` with `mods`, `paste`, `scroll`, `size`, `mouse`, `copy`, `watch`, `done`. The mouse marks text, unless the program asked for it and Shift is not held; `copy` answers `copied` with the marked text. Out go `frame` lines with only the changed rows, at most three ahead of the last `done`, and `ended`. It keeps about 10,000 lines. `dome-remote` owns these workers, so a shell outlives a lost connection or a closed app, but not a restart of `dome-remote`. One device watches a shell at a time; the last to open it takes it over.
- `dome sound` reads what the speakers play (PipeWire, `c/loud.c`) and writes `sound` lines, each followed by one Opus packet of 10 ms. `at` is the moment the PC's speakers play it, on the same clock as the pictures, so the app can keep both together. `dome-remote` sends the packets as datagrams; a lost one is a short gap.
- `dome clip` shares the clipboard for one session (`engines/screen/clip.zig`): `clip` lines with `kind` (`text` or `image`) and `len`, then the bytes, in both directions. What was on the clipboard before it started, copied files and anything a password manager marked are never written out. Up to 5 MB.

## File search

`providers/files/` is the launcher's file and folder name index, Spotlight style: `index.zig` (format, search, case folding), `build.zig` (walker, builder, change scan), `recent.zig` (recent list and inotify watcher), `follow.zig` (fanotify follow through `dome-fsd`). For any home search the launcher puts up to 8 `file` rows after the first 4 results; activating one runs `xdg-open` and records usage like apps.

- Files live in `$XDG_CACHE_HOME/dome/` (default `~/.cache/dome/`): `files.idx` (the index, read through `mmap`, replaced by an atomic rename) and `files.log` (entries added since the last rebuild).
- Built by `dome files-index <root> <home> <out>`, a short-lived child at nice 19, as the user, in its own systemd user scope (directly when no user manager is present), so only readable paths are indexed and the work is not charged to the daemon's service. Hidden entries are skipped except `~/.config`. Skipped: the disk guard's protected paths, `/tmp /var /opt /nix /snap /lost+found`, `node_modules`, `__pycache__`, `zig-out`, `target`, `buck-out`, and any mount whose source device is not the one `/` or `$HOME` lives on; its folder shows but is not walked. The follow helper applies the same skip rules before sending changed folders.
- Breadth first, `$HOME` before the rest, so ids are already in rank order. A thread pool lists directories in batches of 64 while the main thread streams names to the file; two poster threads build the gram lists.
- Every folder has a record (id, first child, child count, parent record, name, mtime), so folder paths come back without decoding names.
- Refresh, in the daemon: when the launcher opens and the last scan is older than 10 s, every recorded folder is stat'ed in parallel (about 55 ms for 110k folders on 4 cores). Only folders whose mtime moved are read; names missing from the index, and the whole contents of new folders on the same device, go into the recent list and `files.log`. Deleted entries need nothing: results are `statx` checked.
- Follow: the daemon keeps a connection to `dome-fsd` (`follow`). The helper marks every filesystem the index covers with fanotify, resolves each event to its folder, drops folders the user could not list, and streams the changed folders every 500 ms. The daemon diffs only those folders against the index into the recent list, so no stat scan runs while following. Without the helper, or after a queue overflow, the stat scan above is used. btrfs subvolumes reject fanotify fid marks with `EXDEV`, so the helper falls back to a no-fid filesystem mark, streams the folder of each closed write, and reports partial follow (`P`); the daemon then keeps the stat scan on launcher open for renames and empty folders.
- Compaction, in `files-index`: only when there is no index or the recent list fills (20000 entries). `dome files rebuild` (IPC `{"cmd":{"launcher":{"rebuildFiles":true}}}`) forces a from-scratch build in the background: it waits for any running scan, ignores the old index and swaps the new one in. It reuses the children of every folder whose mtime is unchanged, so only changed folders are read from disk; if nothing changed it only rewrites `built_ms`.
- Layout: header with section offsets, names (blocks of 64 front-coded names with a zigzag varint parent delta and dir bit), posting lists, block starts, keys, folder records. Trigrams list blocks; 1 and 2 byte grams list groups of 16 blocks. Names are folded to lower case for ASCII, Latin-1, Latin Extended-A, Greek and Cyrillic.
- A query intersects up to 8 of its rarest gram lists, decodes only matching blocks and stops at 64 hits. Rows sort exact match first, then files you opened before, then prefix, word start, substring, then `$HOME` first, then newest modified; `statx` drops deleted files.
- Live: an inotify watcher on `$HOME` and eight levels below (at most 32768 directories) adds new files, folders, renames and deletes to the recent list at once. The list is deduplicated, reloaded from `files.log` on start and pruned after each compaction.

## Disk provider

`providers/disk/` owns `disk`. A scan runs only when `disk.scan` is called; nothing scans on open, on a timer or in the background.

- `scan {path}` starts a scan and returns `scanning`. Every scan goes through `/run/dome/fsd.sock`; without the root helper the scan does not run. There is no unprivileged or partial scan path.
- `view {path, depth}`, `search {query}`, `stat {path}`, `mark/unmark {path}`, `trash/delete {path}`, `move/copy/rename {from,to}`, `packages`, `uninstall {names,confirm}`, `caches`, `clean {id,confirm}`, `cleanSelection {paths,caches:[{id,label}],packages}` (runs them in turn and publishes `job` progress), `watch {path,seconds}`.
- `watch` starts a background fanotify session and places the changed names and sizes in `disk.live` in the snapshot; it does not scan on open or on a timer.
- `packages` lists what Malta installed (`~/.config/malta/manifest.json`, then `/etc/dome/malta/active.json`) and the flatpaks; `uninstall` runs `mt uninstall -y`. The `nix` cache row is what `nix-store --gc --print-dead` lists; cleaning it runs `nix-collect-garbage --delete-older-than 30d` for the user, then the same fixed command through the helper.
- Snapshot key `disk` carries status, error, root, focus, real disk used/free, totals and the focused view only.
- Cache `~/.cache/dome/disk.bin` is mode `0600`, written to a temp file and renamed. It is a `mmap` layout: fixed header, flat 32-byte nodes, one name buffer, totals already summed.
- A root scan walks `/usr`, `/etc`, `/home`, `/var/cache` and other mounts, so the map covers the real data. Only pseudo filesystems `/proc /sys /dev /run` and shared btrfs snapshot stores (`/.snapshots`) are skipped. Write and delete protection is separate: those static paths and mount roots are still refused. The used/free bar reads the real filesystem.

### dome-fsd

`dome fsd` is the root helper behind `dome-fsd.socket`. It reads `SO_PEERCRED` and a pidfd from each connection, asks polkit `CheckAuthorization` for the action, then re-checks the protected list. Scans cross mounts read-only; removal paths are opened with `openat2(RESOLVE_NO_SYMLINKS | RESOLVE_NO_XDEV)`.

| action | policy |
| --- | --- |
| `org.dome.fs.scan` | `auth_admin_keep`, about five minutes |
| `org.dome.fs.follow` | `yes` for the active session: read only, folder names the user can list |
| `org.dome.fs.remove` | `auth_admin`, every time |
| `org.dome.fs.bench` | `auth_admin` |
| `org.dome.packages.manage` | `auth_admin` |

The NixOS desktop module in `nix/modules/desktop.nix` defines the socket and service and installs the polkit actions from `system/systemd/system/org.dome.policy`.

### Bench

`nix run .#bench -- disk` runs the synthetic fixture (deep, wide, 1M-capable tiny files, hardlinks, sparse file, symlink loop), benchmarks V0 sequential, V1 threaded and V2 io_uring at 1/2/4/8/16/nproc plus V3 btrfs `TREE_SEARCH_V2`, keeps the fastest exact scanner, records every variant in `bench/disk.jsonl` and checks `bench/baseline.json`. `--cold` drops the page cache through `dome-fsd` (or directly when root), `--real` adds `$HOME`. Accuracy is always exact; reference scanners are reported when present, never installed automatically. V2 is the only shipped scanner; without io_uring the scan fails instead of silently walking the tree. V3 is measured but not shipped because btrfs inline extents fail the exact block-accounting gate on tiny files.

The launcher's Features page reads `/etc/dome/catalog.json` through `mt feature list --json`; choosing a row stages the next value with `mt --stage feature set key=value`, Apply runs `mt -y --polkit --system apply`, and the page is hidden when there is no catalog.
