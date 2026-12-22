# Architecture

TLDR: one repo, split by what a thing is. xmake is the single entry point. `vm` runs disposable KVM machines for real-session tests. One IPC door for commands.

## Layout

```
dotfiles/
  config/            plain app configs, one dir per app, each symlinked to ~/.config/<name>
  plugins/           source-only plugins: hypr, theme, shell, app, zsh; see docs/plugins.md
  hypr/              hyprland conf; the one non-config symlinked, hyprland reads ~/.config/hypr
    hyprland.lua     ordered requires only
    lib/env.lua      repo, guest, sandbox, state
    config/          monitors, envs, general, looknfeel, animations, layouts, input, rules
    binds/           binds, actions, focus, versions
    session/         programs, autostart, start
    generated.lua    dofiles $XDG_STATE_HOME/yudae/hypr/plugins.lua
  shell/             quickshell, run with `quickshell -p`, never symlinked
    features/<name>/ one folder per feature: App.qml Store.qml widget, panel, feature.json
    ui/              generic primitives: icons, text, controls, rows, overlays, data visuals, scroll
    appkit/          app chrome: AppWindow, AppScaffold, AppHeader, AppSidebar, AppPage, Metrics, Motion
    surfacekit/      every non-app surface: Overlay window, popup chrome (PanelPage, PanelHeader, PanelRow, PanelFooter, ProcessPanel)
    app-<name>.qml   one entry per app (gallery); `yudae app open <name>` runs it
    native/          Yudae.Native C++ QML module (WallVideo, GridSource) + yudae-pump
    lockscreen ->    symlink to ../lockscreen so its QML resolves `qs`
    config/          one TOML per settings category; icons.toml holds every glyph
  lockscreen/        the lock screen and the greeter: one Surface, PAM or greetd auth, video backdrop, greeter Hyprland config
  daemon/            yudaemond (Zig); src/providers/<feature>/ pairs with features/<name>
  systemd/           user units and the root fsd helper units
  vm/                mkosi/ guest image, images (overlays), net (per-VM netns), scenarios; xmake vm, bench and doctor
  docs/              reference: how the system is shaped
  .agents/skills/    task guides: how to do X
  xmake.lua + one xmake.lua per dir
  xmake/             xmake Lua modules: checks, tasks, util
  PLANS.md AGENTS.md README.md
```

## Rules

- A feature has one name. `features/weather/` on the QML side, `providers/weather/weather.zig` on the daemon side. Add or delete both together.
- Settings, caches and persisted state live in `$XDG_STATE_HOME/yudae` and `$XDG_CACHE_HOME/yudae`, never in the repo, which VMs mount read-only. `daemon/src/lib/sys/paths.zig` and `shell/services/Paths.qml` are the two ways to reach them.
- `config/` has no code. Anything with logic leaves it.
- `AGENTS.md` is an index. Procedure goes in `.agents/skills/`, reference in `docs/`.
- Only `xmake link` writes into `~/.config`. It refuses to overwrite a real file and prints what it would replace.
- The shell and greeter run from the repo path, never from `~/.config`.
- The lock lives in the main shell process: `lockscreen/Lock.qml` holds a fresh `WlSessionLock` per lock. It locks on idle (`lockAfterMinutes`), on the power menu's Lock (`yudaemond lock`), on logind `Lock` and before sleep, and again after a shell or daemon crash in the same Hyprland session (Hyprland's `allow_session_lock_restore`). The daemon's `lockscreen` provider owns the state: it publishes `locked` and the profile, keeps the `yudae-locked-<instance>` flag in `$XDG_RUNTIME_DIR`, and takes `lock`, `unlock` and `power` (`suspend`, `reboot`, `poweroff` only) commands. There is no lock script and no lock shortcut.
- Boot logs straight in: greetd's `initial_session` starts Hyprland as the user with `YUDAE_LOCK_AT_START=1`, and the shell locks once on its first start in that Hyprland, before it even reaches the daemon (a `yudae-started-<instance>` marker in `$XDG_RUNTIME_DIR` keeps reloads from locking again). Unlocking is the login, so there is no second compositor and no black screen. The greeter only shows after a logout.
- The greeter is `shell/greeter.qml`, run by greetd inside a minimal Hyprland (`lockscreen/hypr/greeter.lua`, which takes `hypr/config/{monitors,envs,input}.lua` from the repo) and installed with `sudo xmake install greeter` from the repo it should run from. It draws the same `lockscreen/Surface.qml` as the lock plus a user cell next to the power cells; it swaps the card for a menu with a back arrow, the user row and the session row. Tab steps the session, Up and Down the user, Escape closes the menu. Users (`/etc/passwd`) and sessions (`/usr/share/wayland-sessions`) come from the profile the daemon writes; the chosen one starts through `lockscreen/session`, which sends its output to `~/.local/state/session.log`.
- Lock and greeter play their wallpaper on every show: a video plays and settles on its still frame through `Yudae.Native.WallVideo`, which shares the daemon's decoder and settle curve (`daemon/src/c/video.c`, `settle.c`). `lockWallpaper` and `greeterWallpaper` pick `desktop`, `lock` or a path. The daemon writes the choice, the still pick, preview frames and a greeter-readable copy of the media to `/var/tmp/yudae-lockscreen/<machine-id>/profile.json`, one folder per machine.
- Terminal wallpapers (`wallpaper` plugins) split differently: yudaemond runs the program and owns the grid, Quickshell draws it. `features/wallpaper/PluginWallpaper.qml` is a `WlrLayer.Bottom` window per screen above wallrender's background surface, `GridWall.qml` draws the grid from a glyph atlas with bloom, and the lock (`lockscreen/Backdrop.qml`) uses the same `GridWall` with the live stream; the greeter shows the grid snapshot from the profile. wallrender is paused while a terminal wallpaper is active. Image and video wallpapers do not touch any of it.
- After `lockIdleSeconds` without input only the wallpaper shows; moving the mouse or a key brings the controls back. An idle lock starts that way.
- `xmake lockscreen` opens the preview app (`shell/app-lockscreen.qml`): lock or greeter, mock auth, wrong password, idle. `yudae vm scenario <vm> greeter-lock` runs the real lock and greeter in a VM.

## UI layers

- `ui` imports nothing from `appkit`, `surfacekit` or features. `appkit` and `surfacekit` import `ui`. Features import all three. Never reverse.
- `ui`, `appkit` and `surfacekit` never talk to the daemon (`Yudae`); state and daemon calls live in `features/<name>/Store.qml`, views compose the kits.
- Colors from `Config` (`AppPalette` in apps), sizes from `Config`/`Metrics`, durations from `Config`/`Motion`.
- The `shell-checks` test enforces this in `xmake test` and `xmake lint`; the full standard is `plans/appkit.md` and `docs/design-system.md`.

## xmake

xmake orchestrates, it does not replace the real builders.

| task | does |
| --- | --- |
| `xmake` | daemon, launcher index, `Yudae.Native` QML module, `yudae-pump` |
| `xmake install` | daemon into `~/.local/bin`, the `yudae` link, and the native pieces, then `yudae restart`; `xmake install fsd` and `xmake install greeter` ask for root first |
| `xmake plugin` | rebuild every `plugins/*/Makefile` into `~/.local/state/yudae/build/<id>`; hypr plugins keep `make` |
| `xmake link` | symlink `config/*`, `hypr/`, the user units, the kded6 dbus service and the icons into `$HOME` |
| `xmake lint` | qmllint on `shell/` and `lockscreen/`, plus the color, kit, slider and face checks |
| `xmake lockscreen` | the lock screen preview app |
| `xmake test` | daemon parsers/protocol tests, plugin conformance, QML lint, the kit and face checks, and every app plus the shell loaded in a headless cage |
| `xmake test hypr-check/hypr` | load every module `hypr/hyprland.lua` requires under a stub `hl`, then check the workspace versions |
| `xmake bench` | headless daemon cold build, size, start, idle RSS and spawns, then `yudaemond bench` against `bench/baseline.json` |
| `xmake dead-code` | list Zig declarations in `daemon/src` that nothing references; `--strict` fails on findings |
| `xmake vm ...` | VM images and the image build bench; running VMs are `yudae vm` |
| `xmake doctor` | host and VM checks, `--json` for machines |

`xmake` drives Zig directly for the daemon, the launcher index and the cover tool, and the system `make` for hypr plugins. The build time, binary size and cache size go to `.bench/build.jsonl` in `after_build`, and the daemon cache is pruned over `YUDA_BUILD_CACHE_MB` (300). `xmake f --headless=y` builds `yudaemond-headless`, the minimal control-plane daemon that carries the performance gates.

There is no wrapper: `/usr/bin/xmake` runs the real thing. `shell/native` builds the Quickshell native module and the VM pump; the daemon runs `qemu-system-x86_64` from `PATH`, or the NVIDIA path (`~/qemu-linux/install`, Conduit) when `backend=auto` selects it. `YUDAE_QEMU` and `YUDAE_NVIDIA_QEMU` override both.

## Build caches

Run `xmake` normally. The daemon build hashes project sources, generated dependencies, build recipes, Zig version, command arguments and output files. A match skips Zig. A miss refreshes Zig's local parsed sources so that an edit with the same timestamp and size is still compiled. The desktop and headless builds have separate caches. The launcher and Qt targets keep their existing build rules.

- After changing system headers, libraries or the compiler in place, force a rebuild with `xmake build -r yudaemond`. System files outside the project are not hashed.
- `YUDA_FAST_BUILD=0` disables the daemon shortcut. `YUDA_ZIG_SERIAL=0` allows parallel Zig code generation. The daemon defaults to `-j1` for repeatable output.
- `YUDA_BUILD_CACHE_MB` defaults to 300 MiB per local Zig cache. A successful compile over budget drops local compiler intermediates and keeps the validated build record.
- When `agent/Cargo.toml` exists, desktop builds include `xmake build agent-dev`. For a separate Lupa checkout with the CLI and engine packages, use `xmake build lupa-dev`. This leaves the external release and install recipes intact.
- The Rust dev targets run Cargo with incremental compilation and limited debug information by default. Cargo handles crate freshness. Override with `CARGO_INCREMENTAL` or `CARGO_PROFILE_DEV_DEBUG`. Use Cargo with build-dir support to keep intermediates in `build/cargo-cache/<name>` and binaries in `build/rust/<name>/debug`.
- `YUDA_RUST_CACHE_MB` defaults to 4096 MiB per Rust workspace. After success, an over-budget build drops incremental state first, then the dedicated intermediate directory if still over budget. The next build may need to compile dependencies again. The limits exclude final outputs and global tool caches. Set either limit to 0 to disable its cleanup.

Run `bash tests/build-cache.sh` for isolated cache checks. It requires Xmake, Zig, Cargo and the daemon link libraries.
