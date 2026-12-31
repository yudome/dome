# VMs

TLDR: guests draw on the host GPU through virtio-gpu; `yudae vm doctor` says what is missing.

## Which one

| Mode | Use it for | What it keeps out |
| --- | --- | --- |
| Nix shell (`nix develop`, `mt temp`) | tools for a task | nothing: it only changes `PATH`, it is not a sandbox |
| Desktop sandbox (`yudae vm create --sandbox`, bwrap) | the shell, Hyprland config and the daemon from a checkout you trust | your home, keys, D-Bus and network; it shares the host's kernel and GPU driver |
| VM (`yudae vm create`, KVM) | code you do not trust, and the lock, greeter, session, units and network | everything but the read-only shares |

## Check

```bash
yudae vm doctor          # the checks, one per line
nix run .#doctor          # host + vm checks
nix run .#doctor -- --json  # machine readable vm checks
```

The host's tools come from `YUDAE_QEMU`, `YUDAE_VIRTIOFSD`, `YUDAE_PASST`, `YUDAE_VIRGL` and `YUDAE_KWIN`, then `PATH`, then `/usr/lib` for the two Arch keeps there; the check prints the path it found.

Each failing check prints a fix. The checks live in `daemon/src/lib/sys/vmhost.zig`. The verdict is `gl`, or `broken` when a check fails. Agents run `yudae vm doctor`, not install commands.

## Display

OpenGL goes through virgl and Vulkan through Venus (`venus=on`, needs `virgl_render_server` on the host; the daemon hands QEMU its path in `RENDER_SERVER_EXEC_PATH`), so `dome-shell` draws on the host GPU. Without that file guests draw Vulkan on the CPU.

There is no host viewer app; `vm screenshot` uses guest `grim`, so it works without a viewer.

Wallpaper: the host wallpaper directory is shared as virtiofs tag `wallpaper` and the
host daemon's wallpaper state, timezone and wallpaper path as read-only tag
`yudae-state`; `vm/desktop` mounts both and the guest yudaemond follows the host's still image and ink.

## Images

An image is a folder, on NixOS a store path: `golden.qcow2` (may be a symlink), `vmlinuz`, `initrd` (optional), `cmdline` and `manifest.json`. Without `vmlinuz` the disk boots through its firmware.

```bash
vm/images build [edition]             # nix build .#<edition>-image; dome, agent or a template (dome default)
vm/images ensure [edition]            # build it only when it is missing
vm/images overlay <vm> [edition|tag]  # a VM's disk on top of an image
vm/images snapshot|restore <vm> <tag>
vm/images list
vm/images bench [tag] [edition]       # build time and closure size, into .bench/images.jsonl
```

Editions and templates are `dome`, `agent`, `shell`, `coding`, `project` and
`testdesk`. `vm/images overlay <vm> <folder>` also accepts any folder that holds
`golden.qcow2`, so `yudae vm create x --from /path/to/image` boots a candidate
image folder directly.

Images link from `~/.cache/dotfiles/vm/images/<edition>`; `current` is the default edition. A VM's run folder holds `base`, a garbage collector root for its image, so a parked VM keeps booting after a new build and `nix-collect-garbage`. Disks over an older image outside the store keep working.

## Files

VMs and sandboxes live in `DOTFILES_VM_RUNS`, else the repo's `vm/runs`, else `~/.local/state/yudae/vms` when the repo is read-only. A relative `vm/runs/...` given to `pull` or `record` lands there too.

## Network

`yudae vm create x --net open` (default) gives the guest internet access while
the per-VM network namespace drops the host, LAN, link-local and private
ranges. `--net off` starts QEMU with no network device and does not start
passt or a namespace. `--net github,nix` or `--net a.example.com,b.example.com`
allows only those domains and their subdomains: dnsmasq inside the namespace
resolves only them, puts the answers in an nftables set, and the output policy
drops everything except DNS to that resolver and TCP 22/80/443 to the set.
Direct-IP bypass and other resolvers are dropped; IPv6 is dropped in restricted
mode. Presets `github` and `nix` expand to their domains. The policy is kept in
`vm.json` across stop/start and fork. No TLS interception or credential
forwarding is done; it is a network boundary, not a guest-integrity boundary.
`YUDAE_DNSMASQ` or `dnsmasq` on `PATH` is needed for restricted mode.

## Shares

`yudae vm create x --share /host/folder[:ro|:rw][=/guest/path]` can be repeated
up to eight times, read-only by default. The host folder is resolved through
symlinks and refused if it is the home folder, a dot-directory under it
(`~/.ssh`, `~/.config`, `~/.claude`, ...), `/tmp`, `/nix`, `/etc`, `/run`,
`/var`, `/proc`, `/sys`, `/dev`, a VM run folder or anything containing those.
Guest targets must be under `/mnt/` or `/srv/` (at least two levels), `/workspace`,
or another user's `/home/NAME/...`; they may not overlap each other, `/home/user/dotfiles`,
or system paths. Mounts use `nosuid,nodev`. Each share is a virtiofsd sidecar (`share0`, `share1`, ...)
and is re-checked on every start; shares persist across stop/start and fork.
`--no-repo` leaves out the live checkout share (guests still see their own
immutable packaged source at `/home/user/dotfiles`). Shares are explicit host
access, not a sandbox; keep secrets out of shared folders.

## Lifecycle

- Memory budget: `budget.zig` allows three quarters of the host's current
  `MemAvailable`, clamped to `MemTotal - 1 GiB`.
- `yudae vm snapshot <name> <tag>` on a running VM takes a disk-only internal
  snapshot through QMP (`blockdev-snapshot-internal-sync` on `disk0`). It is
  block-consistent, not RAM-inclusive; `restore` still needs the VM stopped.
- `yudae vm fork <new> --from <name>` works against a running source: the disk is
  copied with `qemu-img convert -U` over the same base. The copy is a live-disk image, so treat it as
  crash-consistent.

## Audio

Every VM gets an output-only Intel HDA card (`ich9-intel-hda` plus
`hda-output`). With the `snd-aloop` kernel module loaded
(`/etc/modules-load.d/yudae-audio.conf`), QEMU runs with `-audiodev
alsa,id=snd0,out.dev=yudaeN` and a per-VM `vm/asound.conf` alias:
`hw:Loopback,0,N` playback, paired with `hw:Loopback,1,N`. A small
`vm/audio-bridge` process reads that capture side and feeds the private
`yudae-vm` sink through `pacat`.

The guest is never a PipeWire client: its audio goes through the ALSA loopback,
so a PipeWire restart only affects the bridge, which reconnects by itself. QEMU
never appears as an output or application in the desktop audio graph; the
WirePlumber rule `config/wireplumber` disables the ALSA Loopback card and hides
the VM nodes, and the shell's audio lists skip `yudae-*`.

`yudae-vm` is a private null sink, so a VM that is not being viewed is silent.
`yudae vm view` loads a `module-loopback` from `yudae-vm.monitor` to the current
default sink; `release` or a stopped VM unloads it. The daemon watches the
PulseAudio socket with inotify and recreates the sink and loopback after a server
restart; a 30 s safety pass covers module loss and clears the selection after a
20 s grace.

If `snd-aloop` or QEMU's `alsa` backend is missing, the daemon falls back to
`-audiodev pa` (and then `none`). The `pa` fallback does not reconnect after a
host PipeWire restart; the ALSA path does. The guest never captures the host
microphone (`hda-output`).
