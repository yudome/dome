# Agent tooling

Everything an agent needs is a `yudae` command. Never guess a command.

## CLI

```
yudae restart                              # restart yudaemond and wait until it answers
yudae call <target> <method> [args...]     # -q: quiet no-op if nothing is running
yudae state | doctor | bench | parity | ui tree
yudae mem [--maps N] | mem check | mem leak | mem blame   # where RAM and CPU go, budgets (docs/perf.md)
yudae plugin list | build <id> | load <id> | unload <id> | theme <id> | add <url> | update <id> | reload
yudae vm <verb> ...                        # the VM control plane, below
yudae open <vm> <app>                      # open an app inside the guest
yudae disk scan|view|search|stat|mark|unmark|trash|remove|move|copy|rename|packages|uninstall|clean-packages|caches|clean|watch [args...]
yudae settings get [key]
yudae settings set <key> <value>           # value is JSON when it parses, else a string
yudae bar layout <file.json>
yudae remote on | off | status | link | devices | log   # paired computers (docs/daemon.md, Remote)
yudae remote rights <id> <preset|+right|-right>... | remove <id>
yudae caff [on|off|<N>s|m|h]               # keep awake; no argument toggles it
```

- Output is plain text: records as aligned tables, objects as `key  value` lines, `vm exec` as the command's own stdout, stderr and exit code. Add `--json` anywhere for the raw JSON; scripts and scenarios that parse output must pass it.
- `yudae disk scan [path]` asks for a scan. `yudae disk view [path]` prints the focused `disk` state. `--yes` confirms `uninstall` and `clean`.

- The daemon owns routing. A feature registers its target in its provider (`weather`, `launcher`, `bar`, `menu`, `lock`, `vms`).
- Hyprland binds, scripts and VM scenarios use `yudae call`, never a shell binary directly.
- Changing state from a CLI pushes a refresh; no timers.
- The same command works inside a VM, because the guest runs the same yudaemond.
- `yudae vm key <vm> XF86AudioRaiseVolume` takes hardware names as well as qcodes, so the compositor binds fire. `--hold <ms>` holds the key down for key repeat.

## VM verbs

`yudae vm <verb> [name] [args...]` drives the VM control plane in yudaemond:

- `create [name] [--sandbox [--dev]] [--gl] [--cores N] [--mem MB] [--from <vm|tag>]`, `list`, `state`, `start`, `stop`, `sleep`, `wake`, `park`, `destroy`, `config`
- `exec <vm> <cmd>`, `push <vm> <file> <to>`, `pull <vm> <path> <to>` (any size, sent in pieces), `ui_tree`
- `screenshot <vm> [path]`, `record <vm> start`, `record <vm> stop [to]`
- `key`, `type`, `click`, `move`, `drag <vm> <x> <y> <toX> <toY> [steps]`, `scroll`, `gui`
- `wait <vm> --until <guest|exec:<cmd>|text> [--timeout ms]`
- `snapshot`, `restore`, `fork`, `view`, `release`

A VM guest boots the way the host does: greetd logs `user` in, `system/systemd/user/yudaemond.service` runs the shell daemon for that login only, and the repo greeter takes over after logout. The control plane talks to `yudaemond agent`, a system service that answers vsock `exec` and `state` across logins (`state` is `{"rev":0,"session":false}` with nobody logged in). The guest boots unlocked; `sudo touch /run/yudae-lock-at-start && sudo rm -f /run/greetd.run && sudo systemd-run --no-block systemctl restart greetd` replays the host's locked start. Screenshots run through `vm/guest/yudae-wl`, which picks the live compositor: the user's session, else the greeter's.
- `scenario <vm> <scenario> [--sandbox] [--from <tag>]`, `doctor`

Results are bounded and typed: capped output, exit codes, durations. `--json` gives the raw result.

`vm drag` presses at `x,y`, walks to `toX,toY` in `steps` moves (default 16) and releases. Scenario steps take the same fields with `"do": "drag"`.

`vm key` maps hardware names to the QEMU qcode the guest sees, and `--hold <ms>` keeps the key down for key repeat. Names QEMU has no qcode for (brightness, mic mute) are rejected.

`vm record <vm> start` starts `wf-recorder` at 60 fps in the guest or sandbox; `vm record <vm> stop [to]` stops it, pulls the video (default `vm/runs/shots/<vm>/rec-<ms>.mp4`) and writes `<video>.trace`, one line per frame: time, mean luma, and mean difference to the previous frame. The result summarises frames, fps, luma range, `flashes` (frames whose luma jumps by more than a quarter of the median) and `stalls` (runs of 3 or more identical frames between moving ones). Use it for anything a screenshot is too slow for: flashes, stutters, fades. Scenario steps: `{"do": "record", "action": "start"}` and `{"do": "record", "action": "stop"}`.

`vm create --sandbox --dev` runs the sandbox's daemon from the repo's `target/bin/daemon` (and its `target/bin/tools/yudae-clock.so` clock shim) instead of the installed one, so a daemon change is tested without `nix run .#install -- daemon`. The choice is kept across stop and start.

A scenario stops at its first failing step and reports it under `failed` (step number, action, error, and the step's fields); the VM is kept for inspection and the screenshots so far are in `proof`.

## VM workflow

Structured state first, pixels last:

1. `vm state` - the guest daemon snapshot.
2. `vm exec` / `vm ui_tree` - text and tree.
3. `vm screenshot` / `vm record` - visuals only.
4. `vm wait` - QMP events, Hyprland events and the guest socket. No sleep loops, no screenshot spam.

`vm create` with no name uses the caller's session id as the VM name, so each agent session gets its own VM and a second create reuses it. Never pass another agent's name or a shared name such as `ui`. The budget is all host cores and three quarters of the RAM the host can give when you ask, never under half of what is installed. A VM gets 2 GB unless `mem` is given. A VM counts with its full size; a parked one is frozen, so it counts with what it still has in RAM and no cores, and waking it is never refused. When the budget is full, `create` lists the VMs that hold it; a VM takes two cores unless `cores` is given (one core boots the desktop about 3s slower; memory, not cores, limits how many VMs fit). Going to sleep first takes the guest's spare RAM back (down to 768 MB, or a quarter of a larger VM), then pauses it; waking returns the full size. Idle VMs step down hot to warm at 5 minutes, warm to parked at 15, parked to off at 60 with the disk kept. A VM idle past `YUDAE_VM_IDLE_DESTROY_MS` (default 24h, `0` disables) is destroyed with its disk; `destroyIdleMs` on create overrides it per VM. A scenario destroys its VM when it passes and keeps screenshots in `vm/runs/shots/<name>/`; `"keep": true` in the scenario context keeps the VM for debugging.

`yudae vm scenario shell-ready` is the UI smoke: boot, Hyprland, the shell, screenshot. `yudae vm scenario <vm> <scenario> --from <tag>` runs it on another golden. `pull` steps take a repo-relative `to`.

## Sandbox

`yudae vm create <name> --sandbox` (or `yudae vm scenario <name> <scenario> --sandbox`, or `"backend": "sandbox"` in a scenario context) runs a nested Hyprland on the host instead of a guest: the repo's `config/hypr/hyprland.lua`, its own yudaemond and the shell, in `bwrap` with a pid namespace, a private `/tmp`, its own dbus and `$XDG_RUNTIME_DIR/yudae-sb/<name>` bound as its runtime dir. The repo stays live; writes to `~/.local/state`, `~/.cache` and `~/.config` land in overlays kept in `vm/runs/<name>/upper/{state,home-cache,config}`, so they survive stop and start and never reach the host. It starts in about 2s.

- It runs the checkout you call it from: `create` and `scenario` find the closest folder above the current one with the shell and the Hyprland config, so an agent in a worktree tests its own code. Outside a checkout it runs the daemon's. A sandbox that is up keeps its checkout, and `create` from another one answers `OtherCheckout`: stop it first, or give another name. The scenario file, and a full VM, still come from the daemon's checkout.
- It is for shell and Hyprland behavior. The lockscreen, greeter, session start, real input devices, systemd units and anything needing DRM or a seat stay on the VM.
- Its window is one `aquamarine` client on the host. While a sandbox boots the daemon enables a host rule (`hyprctl eval`) that puts the next nested Hyprland window in `special:yudae-sandbox` at 1536x864, never focused, still rendering, and disables it once that window maps; other nested Hyprland windows are untouched. `vm view` moves it onto the active workspace and focuses it; `vm release` hides it again.
- The verbs are the VM ones. exec, state, ui_tree, screenshot, wait, gui and scenarios go to the sandbox's own daemon socket. key, type, move, click, scroll, drag and input run `yudaemond input <steps>` inside it (see "Input" in `docs/daemon.md`). push and pull copy through the sandbox init's `/proc/<pid>/root`.
- It runs in the cgroup `yudae-vm-<name>`: `cores` and `mem` on create or `vm config` set `cpu.max` and `memory.max` live (0 or unset is unlimited). sleep and park freeze the cgroup, wake thaws it, and the idle tiers apply as for a VM.
- snapshot copies `upper/` to `snapshots/<tag>/` (the sandbox is frozen for the copy), restore needs it stopped, fork makes a stopped copy, and create with `from` starts from another sandbox's overlays.
- In the sandbox `config/hypr/lib/env.lua` sets `sandbox`: `config/hypr/session/start.lua` starts `yudaemond run` instead of restarting the host unit and skips the polkit agent; `config/hypr/config/monitors.lua` sets one 1536x864@60 output, `input.resolve_binds_by_sym` (a virtual keyboard sends its own keymap; without it keybinds never fire) and hides the watchdog warning.
- Stopping kills the namespace init, which ends every process in it.
- Hyprland plugins load from the host's `~/.local/state/yudae/build` through the overlay, so the sandbox runs the plugins the host built. The nested Hyprland is the installed `/usr/bin/Hyprland`, which after a package upgrade can be newer than the running host session; plugins are built for the installed one.

## Guest image

`nix run .#run -- vm -- images` (`vm/mkosi/build`) builds the guest with mkosi from `vm/mkosi/`, on the host, with no provisioning VM:

- `mkosi.conf.d/packages.conf` is the package list; `pins.conf` takes `name=version` pins; `mkosi.extra/` holds the units, scripts, fstab, presets and sudoers; `mkosi.postinst.chroot` creates the `user` account.
- Repos, mirrors, the public keyring and the kernel package are read from the host at build time (`/etc/pacman.conf` and its includes, `/etc/pacman.d/gnupg`, the `pkgbase` of the running kernel). The host's sync databases fix the versions, so the guest gets the exact builds the host has; packages the host has cached are reflinked, not downloaded.
- The host's installed builds of its kernel package (and headers), hyprland, aquamarine, ffmpeg and mesa are taken from the pacman cache into mkosi's local repo, which comes first, so the guest matches the host even after the sync databases moved on. The build fails when they still differ, unless `pins.conf` pins them. `--snapshot YYYY/MM/DD` pins the Arch repos to the archive and tags the image `golden-YYYY-MM-DD`. `--tag name` builds the current package list as `golden-name` in its own work cache and leaves `images/current` alone, so a branch can boot its own image (`yudae vm create <vm> --from name`) without changing anyone else's new VMs.
- The package tree is cached until the package list, pins, repos or host databases change. `mkosi.extra/` needs no rebuild at all: the guest boots with `init=/usr/lib/yudae/init`, which mounts the repo share, copies `vm/mkosi/mkosi.extra` over `/` as root and starts systemd, so a unit, fstab or sudoers edit reaches the next boot of every VM. Presets are the exception (applied at build time; add the `.wants` symlink instead). A change to `mkosi.postinst.chroot` rebuilds in about 20s.
- mkosi writes a directory; the build turns it into a whole-disk btrfs (`root=/dev/vda`, no partition table) with `mkfs.btrfs --rootdir --reflink` inside `unshare --map-root-user`, so file data is cloned from mkosi's cache instead of copied and every file is root's. That raw file is the backing of a thin `golden.qcow2`: no `qemu-img convert`, no compression format any QEMU could lack. Docs and translations are left out.
- Each build lands in `~/.cache/dotfiles/vm/images/<id>/` (`root.btrfs`, a thin `golden.qcow2`, `vmlinuz`, `cmdline`, `manifest.json`) and moves `images/current`. Old ids stay while a VM's backing chain uses them.
- During the package install the build masks the pacman hooks whose work comes again later or is thrown away (`60-depmod`, `texinfo-install`, `10-glibc-locale-gen`); the postinst removes the masks, so pacman in the guest runs every hook.
- File owners other than root are applied at guest boot by `systemd-tmpfiles` from the pacman mtree data. `ldconfig`, the journal catalog and the `.updated` stamps are done at build time, and host-only units (nsresourced, mountfsd, homed, sysext, wait-online and the like) are masked, so a first boot runs none of them.

Agents install extra packages in their own VM with `yudae vm exec <vm> 'mt temp install dev <pkg...>'` and run them with `yudae vm exec <vm> 'mt temp run dev <cmd...>'`; packages live in the temporary environment, not the host or guest system, and need no root password. A package every agent needs goes into `packages.conf` and is rebuilt with `nix run .#run -- vm -- images`; the guest image includes `mt`, `podman`, `crun`, `shadow`, `fuse-overlayfs` and the user's `subuid`/`subgid` range.

For a shell change, `nix run .#sim -- dome` opens it in a window and `nix run .#sim -- dome shot FILE --open NAME` draws one surface to a picture. `nix run .#test -- //desktop/...` runs every test and `nix run .#lint` the gate. Then look at it in your own VM.

`vm view <name>` marks the VM human-controlled, so agent input fails with "human has control", and sets the guest to 2560x1440 at scale 1.6667. `vm release <name>` returns the guest to 1536x864 at scale 1 for agents. There is no host viewer app: inspect a guest with `vm screenshot`, `vm record` or `ui_tree`.
