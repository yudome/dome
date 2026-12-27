# VMs

TLDR: guests draw on the host GPU through virtio-gpu; `yudae vm doctor` says what is missing.

## Check

```bash
yudae vm doctor          # the checks, one per line
bazel run doctor             # host + vm checks
bazel run doctor -- --json   # machine readable vm checks
```

Each failing check prints a fix. The checks live in `daemon/src/lib/sys/vmhost.zig`. The verdict is `gl`, or `broken` when a check fails. Agents run `yudae vm doctor`, not install commands.

## Display

OpenGL goes through virgl and Vulkan through Venus (`venus=on`, needs `/usr/lib/virgl_render_server` on the host), so `dome-shell` draws on the host GPU. Without that file guests draw Vulkan on the CPU.

There is no host viewer app; `vm screenshot` uses guest `grim`, so it works without a viewer.

Wallpaper: the host wallpaper directory is shared as virtiofs tag `wallpaper` and the
host daemon's wallpaper state as read-only tag `yudae-state`; `vm/desktop` mounts both
and the guest yudaemond follows the host's still image and ink.

## Lifecycle

- Memory budget: `budget.zig` allows three quarters of the host's current
  `MemAvailable`, clamped to `MemTotal - 1 GiB`.
- `yudae vm snapshot <name> <tag>` on a running VM takes a disk-only internal
  snapshot through QMP (`blockdev-snapshot-internal-sync` on `disk0`). It is
  block-consistent, not RAM-inclusive; `restore` still needs the VM stopped.
- `yudae vm fork <new> --from <name>` works against a running source: the disk is
  copied with `qemu-img convert -U`. The copy is a live-disk image, so treat it as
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
