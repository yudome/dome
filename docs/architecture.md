# Architecture

TLDR: one repo, split by what a thing is. `./dome` is the single entry point. `vm` runs disposable KVM machines for real-session tests. One IPC door for commands.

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
  desktop/           the desktop shell and the framework it is built with (Rust); see desktop/README.md
    shell/           dome's shell, package `dome-shell`: bar, popups, launcher, Lupa, lock, greeter
    kit/ source/ run/ parts and theme, live data, the program modes
    check/           `cargo gate`: static rules, pixel checks, budgets
    starter/         a small shell to copy
  agent/             Lupa (`agentd`) and `dome-remote`, the helper that paired computers connect to (Rust); see agent/README.md
  app/               Dome, the app for Mac and Linux that watches and controls computers (Rust)
  apps/              standalone apps: oculus (player) and malta (package manager, Linux)
  assets/            icons/ has one SVG per tool, the source of every exported icon
  settings/          one TOML per settings category; icons.toml holds every glyph; topbarlayout.json is the bar
  lockscreen/        the session wrapper and the Hyprland config of the greeter
  daemon/            yudaemond (Zig); src/providers/<feature>/
  systemd/           user units and the root helper units (fsd, dome-seat)
  vm/                mkosi/ guest image, images (overlays), net (per-VM netns), scenarios; ./dome run vm, bench and doctor
  docs/              reference: how the system is shaped
  .agents/skills/    task guides: how to do X
  dome BUCK .buckconfig
  build/ third-party/ build rules and toolchains, generated crate rules; see docs/build.md
  tools/             the `./dome` launcher and the task scripts
  PLANS.md AGENTS.md README.md
```

## Rules

- A feature has one name. `weather.rs` in the shell, `providers/weather/weather.zig` in the daemon. Add or delete both together.
- Settings, caches and persisted state live in `$XDG_STATE_HOME/yudae` and `$XDG_CACHE_HOME/yudae`, never in the repo, which VMs mount read-only. `daemon/src/lib/sys/paths.zig` is the way to reach them.
- `config/` has no code. Anything with logic leaves it.
- `AGENTS.md` is an index. Procedure goes in `.agents/skills/`, reference in `docs/`.
- Only `./dome run link` writes into `~/.config`. It refuses to overwrite a real file and prints what it would replace.
- The shell and greeter are one program, `dome-shell`, never started from `~/.config`.
- The lock lives in the shell process (`desktop/shell/src/lock.rs`) and uses Hyprland's session lock, so a crash leaves the screen locked and the next start locks again. It checks the password itself through PAM (`pam.rs`) and works with the daemon down, from the profile and settings it last saw. The daemon's `lockscreen` provider watches idle time (`lib/desktop/idle.zig`, `lockAfterMinutes`, `lockSleepAfterMinutes`, held off by caffeine), logind `Lock` and sleep, publishes `locked` and the profile, keeps the `yudae-locked-<instance>` flag in `$XDG_RUNTIME_DIR`, and takes `lock`, `unlock` and `power` (`suspend`, `reboot`, `poweroff` only) commands. There is no lock script and no lock shortcut.
- Boot logs straight in: greetd's `initial_session` starts Hyprland as the user with `YUDAE_LOCK_AT_START=1`, and the shell locks once on its first start in that Hyprland, before it even reaches the daemon (a `yudae-started-<instance>` marker in `$XDG_RUNTIME_DIR` keeps reloads from locking again). Unlocking is the login, so there is no second compositor and no black screen. The greeter only shows after a logout.
- The greeter is `dome-shell greeter`, run by greetd inside a minimal Hyprland (`lockscreen/hypr/greeter.lua`, which takes `hypr/config/{monitors,envs,input}.lua` from the repo) and installed with `./dome install greeter` from the repo it should run from. It runs `target/bin/desktop/shell/dome-shell` (`DOME_SHELL` overrides the path). It draws the same card as the lock plus a user cell next to the power cells; it swaps the card for a menu with a back arrow, the user row and the session row. Tab steps the session, Up and Down the user, Escape closes the menu. Users (`/etc/passwd`) and sessions (`/usr/share/wayland-sessions`) come from the profile the daemon writes; the chosen one starts through `lockscreen/session`, which sends its output to `~/.local/state/session.log`.
- Lock and greeter play their wallpaper on every show: a video that loops plays muted through Rune's player; one that does not slows onto its still frame on the same player, on GStreamer. `lockWallpaper` and `greeterWallpaper` pick `desktop`, `lock` or a path. The daemon writes the choice, the still pick, preview frames and a greeter-readable copy of the media to `/var/tmp/yudae-lockscreen/<machine-id>/profile.json`, one folder per machine.
- Terminal wallpapers (`wallpaper` plugins) split differently: yudaemond runs the program and owns the grid, the shell draws it. `desktop/shell/src/wall.rs` draws the grid with bloom on a surface per screen above the file wallpaper's, and the lock uses the same code with the live stream; the greeter shows the grid snapshot from the profile. Image and video wallpapers are drawn by `desktop/shell/src/paper.rs`.
- After `lockIdleSeconds` without input only the wallpaper shows; moving the mouse or a key brings the controls back. An idle lock starts that way.
- `yudae vm scenario <vm> greeter-lock` runs the real lock and greeter in a VM.

## UI layers

- Only `desktop/kit` uses Rune. The shell is built from kit parts; a missing part goes into the kit.
- `kit`, `source` and `run` know nothing of `yudaemond`; `desktop/shell` does.
- Colors, sizes, spaces and times are tokens from `desktop/shell/theme.toml`, filled from the settings by `look.rs`.
- `./dome lint` (the `desktop/check` rules) enforces this; the look is described in `docs/design-system.md`.

## Building

`./dome` runs Buck2 with one build service shared by every worktree. Settings, caches, releases and how to change a rule are in `docs/build.md`.

| task | does |
| --- | --- |
| `./dome build dome` / `daemon` / `lupa` / `malta` / `oculus` | build one piece; root aliases also cover `daemon-c`, `daemon-headless`, `daemon-sim`, `build-index`, `theme-cover`; `./dome test` takes `daemon-tests`, `malta-tests`, `oculus-tests` and `//tools:` with `oculus_ui_test`, `plugin_check`, `hypr_check`, `icons_test`, `desktop_gate_test` |
| `./dome install` | daemon into `~/.local/bin`, the `yudae` link, shell, agent binaries, Dome app and cursors, then `yudae restart`; `./dome install fsd`, `./dome install greeter` and `./dome install seat` build as the user, then ask for root themselves |
| `./dome run plugin` | rebuild every `plugins/*/Makefile` into `~/.local/state/yudae/build/<id>`; hypr plugins keep `make` |
| `./dome run link` | symlink `config/*`, `hypr/`, the user units, the kded6 dbus service and the icons into `$HOME` |
| `./dome run icons` | export `assets/icons/*.svg`, dark and light, as svg, png, pdf, ico and icns into `build/icons`; `./dome run icons -- malta --format png --size 64 512 --tone dark --out DIR` picks. All but svg need `rsvg-convert` |
| `./dome lint` | the static rules of `desktop/check` on `desktop/` |
| `./dome run desktop-gate` | the static rules plus the measured frame, idle and RAM budgets of `desktop/examples`, `dome-shell` and the starter when `DESKTOP_DRAWN` is not `0` |
| `./dome test` | every test: daemon parsers/protocol, plugin conformance, desktop, agent, app and the standalone apps |
| `./dome test //tools:hypr_check` | load every module `hypr/hyprland.lua` requires under a stub `hl`, then check the workspace versions |
| `./dome sim dome` | quick builds of the shell and the daemon, then the shell in a window fed by a private daemon (Linux only: elsewhere `DOME_SIM_HOST=USER@HOST` names the machine that runs it over ssh, without one the data is made up). The daemon sees a throwaway copy of `$HOME` and none of the session's sockets. `./dome sim dome shot FILE` saves a picture |
| `./dome build --release dome-app` | the Dome app: `target/bin/app/Dome.app` on a Mac, `target/bin/app/dome-app` on Linux; `./dome install dome-app` installs it, `./dome test //app:test` tests it |
| `./dome bench` | headless daemon cold build, size, start, idle RSS and spawns, then `yudaemond bench` against `bench/baseline.json` |
| `./dome run dead-code` | list Zig declarations in `daemon/src` that nothing references; `./dome run dead-code -- --strict` fails on findings |
| `./dome run vm -- ...` | VM images and the image build bench; running VMs are `yudae vm` |
| `./dome doctor` | host and VM checks, `./dome doctor -- --json` for machines |
| `./dome run blame -- [mem\|cpu] [surface]` | rank shell surfaces by memory or CPU above idle |

The task scripts are Python in `tools/`. `sim` and VM processes leave the build's memory limit through `systemd-run --scope --slice=app.slice`.

The daemon runs `qemu-system-x86_64` from `PATH`. `YUDAE_QEMU` overrides it.
