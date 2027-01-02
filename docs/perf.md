# Performance

Measured, not guessed.

## Budgets

| gate | budget |
| --- | --- |
| incremental build | under 2s |
| cold build | under 20s |
| binary | under 3MB |
| start, fork to socket ready | under 10ms |
| idle RSS | under 8MB |
| subprocess spawns at steady state | zero |

The gates are measured on the headless daemon, `nix run .#build -- --release //daemon:dome-headless`, binary `target/bin/daemon/dome-headless`. That is the control-plane build used by CI and by tests that do not need the desktop providers. The full desktop daemon is measured separately and reported by `nix run .#bench` as information, because it carries the launcher index, icon cache and every UI provider.

## Tools

- `nix run .#build --` produces refreshable outputs under `target/` and keeps the shared results in `~/.cache/dome/buck2`, capped at 40 GB; see `docs/build.md`.
- `nix run .#bench -- files` runs `dome bench files`: it builds the synthetic file index, rebuilds it with the unchanged-folder reuse path, runs the folder stat scan, mmaps the index, and times name queries. `home` adds the real disk index build. It appends `bench/files.jsonl` and gates the synthetic throughput against `bench/baseline.json` (`files`).
- `dome bench` records binary size, start time, idle RSS, idle CPU over 60s, shell total RSS, and the top RAM/CPU hoggers with deltas against `bench/baseline.json`.
- `nix run .#build` and `nix run .#bench` call the same tools and report the same numbers. Compilation is Buck2's, not a script.
- `nix run .#bench` builds the headless daemon in release, starts it on a temporary runtime dir, measures it, and exits nonzero if a gate fails.

## Measured 2026-11-02

Host: CachyOS, kernel 7.3.1, Zig 0.17.0.

| gate | headless | full desktop daemon |
| --- | --- | --- |
| incremental build | 132-198ms | same build |
| cold build | 9.1s | 80s |
| binary | 360KB | 2.70MB |
| start | 0-1ms | 4ms |
| idle RSS | 3.6MB | 41.6MB |
| steady-state spawns | 0 | 0 |

The full desktop daemon over the 8MB RSS and 20s cold gates is not a regression hidden by the headless pass: `nix run .#bench` prints both numbers. The headless build is the profile that meets the budgets.

## File index, measured 2026-11-16

Host: CachyOS, kernel 7.3.4, Zig 0.17.1, btrfs root.

| fixture | entries | folders | index | build | reuse | stat scan | load | query p50 | query p99 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| synthetic | 20,114 | 44 | 227,204B | 10.7ms | 0.1ms | 0.7ms | 0.01ms | 6.87us | 35.72us |
| home | 878,634 | 70,625 | 18.7MB | 298.8ms | 96.6ms | 20.1ms | 0.02ms | 45.30us | 265.82us |

The home build is `2.94M` entries/s. Reuse rewrites the index from unchanged folder children; the stat scan walks every recorded folder. A cold first build measured separately was 3.0s, and a cold stat scan 48ms.

## Wallpaper, measured 2026-11-25

`dome bench wallpaper <files>` times decoding; nothing is drawn. Budget:

| gate | budget |
| --- | --- |
| image decode, 1440p jpg/png/webp | under 100ms |

Host, RTX 3070, ReleaseSafe, 2560x1440 sources (best of 5):

| file | decode |
| --- | --- |
| jpg (q2, 1.0MB) | 18.7ms |
| png (RGBA) | 70.9ms |
| webp (q90) | 45.7ms |
| avif (libaom still) | 129.6ms |
| jpg 6016x3384, 25MB | 270ms at 1/2 scale, same as `djpeg` |

| video | VA-API, zero copy | software |
| --- | --- | --- |
| 1080p30 h264 | 638 fps decode+upload | 715 fps |
| 1440p60 h264 | 415 fps | 481 fps |
| 2160p60 hevc | 451 fps | 199 fps |

Binary: 4.07MB ReleaseSafe stripped with the renderer, against 3.75MB before it; the 3MB budget was already exceeded. PNG decodes through zune-png in the Rust `daemon/image` crate (42.5 ms against 56.8 ms for wuffs on the current host, 2560×1440 RGBA).

On 2027-01-02 on CachyOS (i7-7700K, 8 threads), ReleaseSafe, best of 5-9 runs, the `daemon/image` crate also does RGBA scaling through fast_image_resize and PNG encoding through the png crate, and wallpapers no longer spawn vipsthumbnail:

| work | before | after |
| --- | ---: | ---: |
| png encode, 2560x1440 photo RGBA | 349ms, 8.12MB | 32.5ms, 7.58MB |
| png encode, 2560x1440 flat UI | 106ms, 66KB | 4.6ms, 76KB |
| cover scale 2560x1440 to 1920x1080 | 28.6ms | 5.2ms |
| cover scale 2560x1440 to 682x384 tile | 8.3ms | 1.9ms |
| upscale 1280x720 to 2560x1440 | 12.0ms | 4.9ms |
| wallpaper thumbs and previews, 28 files, 56 outputs | 8.2s, 56 vipsthumbnail processes | 2.2s, 0 processes |
| jpeg full decode 4608x2733 | 57.7ms | 51.2ms |
| jpeg full decode 6016x6016 | 415.9ms | 330.4ms |
| jpeg scaled decode 3008x3008 (TurboJPEG path kept) | 308.3ms | 306.5ms |
| webp decode 2560x1440 (image-webp, rejected) | 45.6ms | 115ms |
| wallpaper ink luma, 2560x192 band | 47.6ms | 0.47ms |
| capture bgra to rgba, 2560x1440 | 4.24ms | 1.39ms |
| fc-match / fc-list subprocesses | 19ms / 13ms | 0.4ms / 0.4ms |
| launcher index gzip decode | 22.2ms | 8.8ms |
| launcher row ranking, 1.38M calls | 247ms | 48.5ms |

The full release daemon grew from 5.41MB to 6.72MB: fast_image_resize contributes about 623KB of SIMD kernels, zune-jpeg about 341KB, the png stack about 103KB, and the flate2/zlib-rs gzip path and fontconfig/capture changes add the rest.

Zero-copy frames match the software path pixel for pixel (same mean RGB of the last frame). AV1 falls back to software on this driver. Still pick: 40s 2048x872 AV1 in 2.0s; 4s 2160p60 in 1.9s.

Guest (virtio-gpu, software decode), `--live` on 1080p30: 30.0 commits/s, 30.0 presented/s, 0 dropped, 20.6% CPU, 150MB RSS; paused 0 commits and 0 decodes in 3s at 0.00% CPU; settle landed 0.00ms from the still frame, then 0 commits. Audio probe: 48k frames/s while playing, 0 after cork. Real fullscreen window (F11) paused the video at 0.925s and leaving fullscreen resumed at 0.925s. Resolution sweep on a 60Hz headless guest output, fade per mode:

| mode | decode | apply total | fade frames in 400ms | daemon CPU ticks over 2s |
| --- | --- | --- | --- | --- |
| 1920x1080 | 408ms (5K jpg) | 511ms | 24 | 95 |
| 2560x1440 | 82ms (png) | 165ms | 25 | 20 |
| 3840x2160 | 458ms (5K jpg) | 925ms | 23 | 77 |

The guest readback through virgl dominates at 2160p (467ms over decode); the host cost per resolution is not measured yet.

Fade: 400ms at the output rate (25 frames on a 60Hz headless output, ink at +120ms with the default ease).

## VM viewer, measured 2026-11-03

Host: RTX 3070, 615.78.08, Hyprland 0.57.0, QEMU 11.1.3, guest 2560x1440 at scale 1.6667, 279.96Hz. CPU from `/proc/<pid>/stat` deltas, GPU from `nvidia-smi` at 500ms, RSS from `/proc/<pid>/status`. 60s per scenario.

### GTK baseline (C1)

| scenario | qemu CPU | GPU | qemu RSS |
| --- | --- | --- | --- |
| S0 idle desktop | 20.8% | 6.8% | 1.80GB |
| S1 launcher open/close every 500ms | 125.6% | 23.9% | 2.06GB |
| S2 continuous animation | 363.6% | 29.8% | 2.13GB |

### Measured configs

`refreshRate` 279.96 is the guest CRTC mode, not delivered frames. The deliverable metric is frames the viewer actually receives per second. CPU from `/proc`, GPU from `nvidia-smi`, 30-60s.

| config | guest | qemu CPU | other CPU | GPU | RSS | status |
| --- | --- | --- | --- | --- | --- | --- |
| C1 GTK S0 | 2560x1440 1.6667 | 20.8% | - | 6.8% | 1.80GB | measured |
| C1 GTK S1 | 2560x1440 1.6667 | 125.6% | - | 23.9% | 2.06GB | measured |
| C1 GTK S2 | 2560x1440 1.6667 | 363.6% | - | 29.8% | 2.13GB | measured |
| C5 pump S2 | 1536x864 1.0 | 194.4% | pump 13.4% | 38.7% | qemu 1.86GB, pump 19MB | measured |
| C2 viewer windowed S0 | 2560x1440 1.6667 | 61.9% | viewer 14.1, hypr 10.8 | 14.2% | qemu 1.78GB, viewer 263MB | measured |
| C2 viewer windowed S1 | 2560x1440 1.6667 | 141.7% | viewer 25.4, hypr 16.1 | 29.1% | qemu 1.81GB, viewer 263MB | measured |
| C2 viewer windowed S2 | 2560x1440 1.6667 | 441.3% | viewer 44.5, hypr 21.3 | 30.5% | qemu 1.82GB, viewer 263MB | measured |
| C3 viewer fullscreen S0 | 2560x1440 1.6667 | 73.6% | viewer 16.9, hypr 7.4 | 11.9% | qemu 1.81GB, viewer 262MB | measured |
| C3 viewer fullscreen S1 | 2560x1440 1.6667 | 139.3% | viewer 26.1, hypr 11.9 | 9.4% | qemu 1.81GB, viewer 264MB | measured |
| C3 viewer fullscreen S2 | 2560x1440 1.6667 | 439.3% | viewer 44.2, hypr 18.6 | 37.8% | qemu 1.86GB, viewer 266MB | measured |
| C4 ScanoutMap/pixmap | 2560x1440 | - | - | - | works, not timed |
| C6 egl-headless S2 | 1536x864 1.0 | 201.7% | - | 29.1% | 1.92GB | measured |

Agent VMs run `-display egl-headless` (C6), or `none` without GL.

C2/C3 do **not** pass the C1 GTK bar: qemu CPU is 61.9-441.3% windowed and 73.6-439.3% fullscreen against GTK 20.8-363.6%, and the viewer adds 14.1-44.5% CPU and ~262MB RSS. The viewer is a real Quickshell process, not a thin GTK child; the honest result is that the native path is heavier. GPU is 11.9-37.8% against GTK 6.8-29.8%. Fan-out and frame count were not re-instrumented in this run.

The C4 fallback is proven separately with a non-GL guest (`virtio-gpu-pci`, llvmpipe, `-display dbus,p2p=yes`): QEMU sends `ScanoutMap` with a 2560x1440 memfd, stride 10240; the viewer mmaps it, swizzles BGRA to RGBA and uploads the texture. The first full scanout is lost to the listener-registration race, so the viewer nudges `SetUIInfo` once after connecting to force a fresh scanout. The screenshot is `vm/runs/demo/proof/scanout-map.png`. Not timed yet; the pixmap path copies and swizzles the whole frame.

The native viewer does receive 150 `UpdateDMABUF` frames/s on the animation, so the ack/toy-client throttle from the spikes is gone. A screenshot of the viewer shows the guest bar, the animation and the sidebar.

### Frame path now proven

1. The guest cycles dmabuf scanouts. QEMU exports them with `ScanoutDMABUF2`, fourcc ``A B G R 8 8 8 8``/``X B G R``, modifier `0x0300000000e08014`. The viewer imports with `EGL_LINUX_DMA_BUF_EXT` and draws a `QSGSimpleTextureNode`.
2. QEMU caches the export by texture id; repeat scanouts become `UpdateDMABUF`.
3. The guest overlay alpha is fixed: `quirks:skip_non_kms_dmabuf_formats = false` makes Hyprland advertise non-KMS ARGB formats and system Mesa exposes 25 ARGB8888 configs.

### Venus + zink attempt (2026-11-03)

Venus was tried as the virgl alpha fix. QEMU ran with `virtio-gpu-gl-pci,blob=on,hostmem=2G,venus=on`; the guest installed `vulkan-virtio`. `vulkaninfo` sees `Virtio-GPU Venus (NVIDIA GeForce RTX 3070)` and `VK_KHR_wayland_surface`, but windowed use is broken on this host: `vkcube` selects the Wayland WSI and dumps core, and zink fails with `ZINK: failed to choose pdev` on every window surface, falling back to llvmpipe. `eglinfo -p wayland` sees zink only through the EGL device path, not a window. QEMU was reverted to plain `virtio-gpu-gl-pci`. Proof: `vm/runs/demo/proof/venus-vkcube.log`, `venus-gl-zink.txt`, `venus-gl-virgl.txt`.

Works since 2026-12-27 (QEMU 11.1.4, virglrenderer 1.3.0, NVIDIA 620.85.02, guest Mesa 26.3.2) and is on for every GL VM. Same image, 3 GB guest, after opening all 15 panels:

| | software Vulkan | Venus |
| --- | --- | --- |
| dome-shell RSS | 280MB | 94MB |
| dome-shell idle CPU | 6.4% | 0.6% |
| guest memory used | 743MB | 585MB |

Venus costs one `virgl_render_server` per VM on the host, 139MB PSS.

### Mesa fork attempt (2026-11-03)

Superseded by a one-line Hyprland quirk. The guest compositor filtered ARGB out of its dmabuf feedback because the virtio-gpu primary plane is XR24-only. `quirks:skip_non_kms_dmabuf_formats = false` makes Hyprland advertise non-KMS formats too; the system Mesa then exposes 25 ARGB8888 configs with alpha 8, and the guest launcher shows the wallpaper behind it. No Mesa or Hyprland fork is needed. Proof: `vm/runs/demo/proof/launcher-alpha-hyprland-quirk.png`. The local Mesa fork was deleted.

### Guest parity (P1-P5)

- P1/P2: host DP-2 is 2560x1440, scale 1.6666666, 279.961Hz; guest Virtual-1 is 2560x1440, scale 1.6666666, 279.95999Hz.
- P3: host and guest both use `/home/user/Documents/Wallpaper/wallhaven-0p2em3_2560x1440.png`; the guest snapshot's `wallpaper.active` reports the same image.
- P4: 676 host font families against 642 guest; the missing ones are CachyOS extras (Arabic/Syriac PCF), no guest-only families. The shell font `GoogleSansCode Nerd Font` resolves in both. Icon themes are the same 8; host has one extra `cachyos.svg` icon, not a theme. `breeze_cursors` is present in both.
- P5: fixed by the Hyprland non-KMS quirk; see the proof above.

### VM image build

`nix run .#run -- vm -- bench [tag]` runs `vm/images build --force` in `~/.cache/dome-vm-bench` (`DOTFILES_VM_BENCH` moves it, `DOTFILES_VM_BENCH_CACHE` the cache) and appends one JSON line to `.bench/images.jsonl` (gitignored).

Old `vm/images` script (cloud image plus a provisioning VM) against the mkosi pipeline, with the NVIDIA bits (`conduit-guest`, headers, dkms), on this host:

| run | old script | mkosi, first cut | mkosi now |
| --- | --- | --- | --- |
| full build, host package cache seeded | 95.4s | 98.5s | 47s |
| full build, every package downloaded (489) | fails: cloud image gone (404) | 109.6s | 89.9s |
| edit under `mkosi.extra/` | full rebuild | 39-47s | none, copied from the repo share at boot |
| edit to `mkosi.postinst.chroot` | full rebuild | 39-47s | 20-21s |
| edit to `vm/guest/*` | full rebuild | none, read from the repo share | none |
| image on disk | 3308MB | 1555MB (zlib qcow2) | 238MB own, the rest reflinked from the mkosi cache |
| files in the image | - | 110k | 80k |
| guest boot (`systemd-analyze`) | - | 8.8s | 4.0-4.4s |
| create to the bar mapped, default cores | 17.5s | 15.7s (1 core) | 8.4-10.4s (2 cores) |

A full build is now about 1s of prep, pacman 25s (7.6s signature checks, 16s single-threaded extraction), hooks 8.7s, depmod, hwdb and mkosi's cache copies 3.5s, the setup script 5s and mkfs 10s. Gone from it: DKMS compiling `conduit-guest` (7s, now a cached module) with the 22k-file kernel headers, three hooks that redid later work (`60-depmod` 2.4s, `texinfo-install` 1.9s, `10-glibc-locale-gen` 1.2s), and 4.5s of deleting the old cache and output, now done after the build. Rejected: putting the whole host cache into mkosi's local repo to skip signature checks (`repo-add` of 541 packages takes 11s), `quiet` on the kernel command line (no measurable change), launching Hyprland without `start-hyprland` (same time to the bar), and a warm-up boot committed into the golden image (filled the Quickshell, Mesa and font caches but saved 0.3-0.5s per boot for 20s per build). mkfs takes 4.8s on a settled tree but 7-10s right after mkosi writes it, while the host filesystem still processes the new reflinks.

Where the edit rebuild went: mkosi's `Format=disk` ran `mkfs.btrfs --rootdir` through systemd-repart (24s, a full copy, and mkosi does not pass `SYSTEMD_REPART_MKFS_OPTIONS_BTRFS` on) and the qcow2 conversion took 14s. Now mkosi stops at a directory (11s) and the build runs `mkfs.btrfs --reflink --nodesize 4096 -O ^free-space-tree,^block-group-tree` itself: 6s with a warm page cache, about 10s right after mkosi; the default node size and features took 9-11s. Boot lost `ldconfig.service` (1.2s on the critical path), the update units and `systemd-nsresourced` (2.4s). `vm/images overlay` is 31ms, 27 of them `qemu-img create`.

The old viewer overlay (`Ctrl+Alt+O`, removed) with a terminal printing every 2ms, viewer open at 2560x1440 on a 280Hz host: old image 240 fps received / 132 shown, mkosi image 260 / 128, about 4ms average frame on both; Conduit path 158 / 148.

The mkosi image boots the host's kernel directly, with no bootloader and no initrd.

### Clock

QEMU uses `-rtc base=utc,clock=host`, so the guest RTC is the host wall clock. `vm/desktop` runs `hwclock -s` at Hyprland start, applies the host timezone from `vm/hoststate/timezone`, then disables NTP. `hwclock -s` can leave the clock behind by part of a second, so the daemon sets it in milliseconds each time it has run `vm/desktop` (boot, takeover) and after a wake. `setGuestMode` disables NTP too. Guest `NTP=no`, `systemd-timesyncd` inactive/disabled; guest and host wall clocks stay within the vsock measurement margin.

### Full daemon budget

The headless daemon still passes 3.6MB idle RSS and 9.1s cold build against 8MB/20s. The full desktop daemon measures ~41.6MB/80s because it carries the launcher index, icon cache and every UI provider. Proposal: keep 8MB/20s as the control-plane gate and make the full desktop budget informational (48MB/90s), or lazy-load the launcher index/icons behind first use. That change is not made in this round; the measured numbers are the finding.

### Open bench work

- C2/C3 are measured above; they miss the C1 GTK bar.
- C6 `egl-headless` on the same guest sizes for the agent comparison.
- Mouse input latency still needs a tablet marker capture.
- Per-delivered-frame CPU/GPU, not just totals.

## Disk scanner, measured 2026-11-11

`nix run .#bench -- disk` builds a seeded synthetic tree, runs V0 sequential, V1 threaded and V2 io_uring batched statx at 1/2/4/8/16/nproc, plus V3 btrfs `TREE_SEARCH_V2`, keeps only exact versions, and writes every measured variant to `.bench/disk.jsonl`. The first accurate run seeds the `disk` block in `daemon/bench/baseline.json`; later runs fail when the winner drops under 80% of that baseline or the cache grows past twice its baseline. `--files=N` changes the tiny-file count, `--real` adds `$HOME`, and `--cold` drops the page cache through `dome-fsd` (`org.dome.fs.bench`) or directly when the benchmark itself runs as root.

Measured in the VM, kernel 7.2.11, Zig 0.17.1, 20k tiny files:

| metric | warm | cold |
| --- | --- | --- |
| winner | v2 io_uring, 1 thread | v2 io_uring, 1 thread |
| throughput | 756k entries/s | 545k entries/s |
| syscalls | 0.01 per entry | 0.01 per entry |
| cache | 5.7kB, sub-millisecond `mmap` load | same |
| accuracy | exact against `statx` block totals | exact |

V1 thread counts are measured too; 8 and 16 threads lose to 1-2 because of lock and path allocation overhead. V3 reads the same exact tree on a btrfs subvolume but btrfs inline extents make its `nbytes` total disagree with `st_blocks` for tiny files on this fixture, so it fails the exact gate and is not shipped. The io_uring path is the only scan path; if it is unavailable the scan fails with a clear error.

Reference scanners ncdu, gdu, dua and hyperfine are reported when present. Installing them needs root and is asked for at bench time, never done automatically.

## Desktop memory, measured 2026-11-27

`dome mem` reads `/proc/<pid>/status` and `smaps` of dome-shell, Hyprland and dome and splits private memory (PSS plus SwapPss) into heap, gpu (`/dev/nvidia*`, `/dev/dri`), driver (NVIDIA, LLVM, Mesa libraries), shm (memfd), files and code. It also reports swap (`VmSwap`), wakeups per second (voluntary context switches across the process tasks), child processes started from the daemon snapshot, and for dome the service cgroup's `memory.events` and `memory.stat`. `--maps N` lists the N biggest mappings per process, `--json` for scripts. smaps of another user's process (guest Hyprland) is denied; the row then says `rss only`.

- `dome mem measure [--seconds 45] [--json] [name...]` samples the default names over 45 s unless asked otherwise and prints the same rows with the service memory counters. `dome mem --seconds 45 --json dome` is the scriptable form.

- `dome mem check [--profile host|vm]` gates RSS and CPU per process and the total against `daemon/mem.json`; exit 1 over budget or when one of the three is not running.
- `dome mem leak [--profile vm]` cycles the surfaces in `daemon/mem.json` through `dome-shell call`. After warmup it compares the lowest readings in the first and second halves of the measured rounds. Both anonymous and shared resident memory must stay within the `growthMb` increase independently. A failed IPC command or a missing process sample stops the test. The normal process budgets still apply after settling.
- `nix run .#bench -- mem` runs `check --profile host` and the `mem-budget` VM scenario (`leak --profile vm` in a fresh guest); `nix run .#bench -- mem host` only the host check.
- The vm profile allows dome 6% CPU because a scenario's `wait until exec:` polls through the guest daemon while `check` measures; alone it idles at 0.7%.

### Find expensive surfaces

Run these in a test session with the Dome shell running. They close popups and open each surface in `daemon/mem.json`. The session should stay idle while sampling. Use one surface name to repeat a measurement quickly.

| Command | What to inspect |
| --- | --- |
| `nix run .#run -- blame` | First table ranks RSS kept after close. Second table ranks RSS growth while open. Each total RSS column shows the whole shell process at that sample. |
| `nix run .#run -- blame -- mem launcher` | Recheck the launcher to separate first-use cache costs from repeated growth. |
| `nix run .#run -- blame -- cpu` | Sort by the total CPU increase above each surface's preceding idle interval. |
| `nix run .#run -- blame -- cpu powerMenu` | Isolate the power menu and compare the shell, Hyprland and daemon CPU changes. |
| `dome mem --maps 10 dome-shell` | Inspect the largest current mappings by proportional memory size. |


Memory changes are relative to the sample before opening. RSS counts resident pages. The anonymous and shared columns show parts of RSS. The PSS column identifies the category with the largest positive change, weighting shared pages by the number of processes using them. For `shm` check window buffers. For `heap` inspect decoded assets and native allocations. Missing smaps data shows as unavailable. Background work and garbage collection can move these process-wide estimates in either direction. Use the leak test to confirm repeated growth.

CPU uses measured process tick rates. Each idle interval and open interval lasts at least three times `stepMs` with a 500 ms minimum. The open interval includes IPC, creation and animations. A 100 point rise costs one core. A dash indicates an unavailable process. Missing IPC replies stop the run. A successful call alone cannot prove that a data-dependent widget was visible.

For scripts use `dome mem blame [surface] --json` or `dome mem cpu [surface] --json`. Absolute process RSS in KiB is available as `rssKbWhileOpen` and `rssKbAfterClose`. The anonymous deltas remain `openKb` and `keptKb`. RSS and shared changes are `openRssKb`, `keptRssKb` and `keptSharedKb` in KiB. The memory report adds `openPssGrowth` and `keptPssGrowth` with category and KiB. CPU mode skips smaps. Absolute CPU fields retain their previous names. `idleCpu` and `extraCpu` give per-process baselines and changes.

Found and fixed:

| cause | before | after |
| --- | --- | --- |
| picker strip decoded the 9 theme wallpapers (up to 7680x4320) at full size, kept forever | quickshell 1138MB after opening the picker (VM) | tiles from `dome-tiles.sock`, only while shown |
| picker covers and previews at 1024/1280 sourceSize times the display scale | +110MB while open | +11MB, freed on close |
| clipboard image preview at full size | unbounded | sized to the preview box |
| every client parsed the full ~150KB snapshot per publish (vms, network, system tick each second) | 47 full snapshots in 15s, 7.4MB | delta lines, 1-10KB |
| Hyprland, quickshell and dome loaded Mesa's EGL beside NVIDIA's on an NVIDIA-only host | +26-35MB mapped per process | `__EGL_VENDOR_LIBRARY_FILENAMES` set in `system/lockscreen/session` (Hyprland) and `config/hypr/config/envs.lua` (its children) |
| dome ran EGL for every wallpaper apply, and the driver (NVIDIA shader compiler, Mesa LLVM, `/dev/nvidiactl`) stayed mapped after `eglTerminate` | 196-227MB, 222MB after one fade (guest) | 75MB at login, 106MB after three fades (guest); 97MB host. Stills and `fade` on the CPU and the compositor, login apply 126ms instead of 309-977ms |

Guest (2 cores, 2560x1440, GL): quickshell 204MB idle, 256MB after `mem leak` (15 surfaces, 5 rounds, no growth), Hyprland 145MB, dome 213MB. The same leak run with the old picker: quickshell 1011MB, `FAIL`.

`dome mem blame` in the guest, open MB: cpu 17.8, wallpaper 10.7, weather 10.6, network 10.5, launcher 9.8, notifications 9.0, the rest under 8.

The two lines above and the table are from the Quickshell shell, which `dome-shell` replaced on 2026-12-25. Measured side by side on the host GPU (sandbox, 1536x864, warm shader cache, bar and popups closed): Quickshell 200-220MB RSS, `dome-shell` 174MB, 162MB with `--profile ship`. In a guest without a GPU the drawing library compiles shaders in the process and keeps the window buffers there, so `dome-shell` reads higher (213MB) than Quickshell (187MB), whose buffers belong to the driver.

## Rules

- An optimization that breaks parity does not count.
- Re-run bench after every change that touches a hot path.
- A deliberate simplification with a known ceiling gets a `ponytail:` comment naming the ceiling and the upgrade path.
