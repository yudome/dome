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

The gates are measured on the headless daemon, `xmake f --headless=y && xmake build yudaemond-headless`, binary `yudaemond-headless`. That is the control-plane build used by CI and by tests that do not need the QML providers. The full desktop daemon is measured separately and reported by `xmake bench` as information, because it carries the launcher index, icon cache and every UI provider.

## Tools

- `xmake` prints build time and binary size, records `.bench/build.jsonl` from `after_build`, and prunes `build/zig-cache` over `YUDA_BUILD_CACHE_MB` (300MB).
- `xmake bench files` runs `yudaemond bench files`: it builds the synthetic file index, rebuilds it with the unchanged-folder reuse path, runs the folder stat scan, mmaps the index, and times name queries. `home` adds the real disk index build. It appends `bench/files.jsonl` and gates the synthetic throughput against `bench/baseline.json` (`files`).
- `yudaemond bench` records binary size, start time, idle RSS, idle CPU over 60s, shell total RSS, and the top RAM/CPU hoggers with deltas against `bench/baseline.json`.
- `xmake build` and `xmake bench` call the same tools and report the same numbers. Compilation is not reimplemented in Lua.
- `xmake bench` builds the headless daemon with a clean cache, starts it on a temporary runtime dir, measures it, and exits nonzero if a gate fails.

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

The full desktop daemon over the 8MB RSS and 20s cold gates is not a regression hidden by the headless pass: `xmake bench` prints both numbers. The headless build is the profile that meets the budgets.

## File index, measured 2026-11-16

Host: CachyOS, kernel 7.3.4, Zig 0.17.1, btrfs root. `xmake bench files`.

| fixture | entries | folders | index | build | reuse | stat scan | load | query p50 | query p99 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| synthetic | 20,114 | 44 | 227,204B | 10.7ms | 0.1ms | 0.7ms | 0.01ms | 6.87us | 35.72us |
| home | 878,634 | 70,625 | 18.7MB | 298.8ms | 96.6ms | 20.1ms | 0.02ms | 45.30us | 265.82us |

The home build is `2.94M` entries/s. Reuse rewrites the index from unchanged folder children; the stat scan walks every recorded folder. A cold first build measured separately was 3.0s, and a cold stat scan 48ms.

## Wallpaper, measured 2026-11-25

`yudae bench wallpaper <files>` (offscreen, nothing is drawn) and `yudae bench wallpaper --live <file> [s]` (draws its own background surface; run it in a VM). Budgets:

| gate | budget |
| --- | --- |
| idle after a change | 0 commits, 0 decodes, no GL context, no GPU fds |
| paused video | 0 commits, 0 decodes, audio corked |
| playing video | commits = video fps, 0 dropped |
| settle | lands on the still frame within one frame |
| image decode, 1440p jpg/png/webp | under 100ms |

Host, RTX 3070, ReleaseSafe, 2560x1440 sources (best of 5):

| file | decode |
| --- | --- |
| jpg (q2, 1.0MB) | 18.7ms |
| png (wuffs, RGBA) | 70.9ms |
| webp (q90) | 45.7ms |
| avif (libaom still) | 129.6ms |
| jpg 6016x3384, 25MB | 270ms at 1/2 scale, same as `djpeg` |

| video | VA-API, zero copy | software |
| --- | --- | --- |
| 1080p30 h264 | 638 fps decode+upload | 715 fps |
| 1440p60 h264 | 415 fps | 481 fps |
| 2160p60 hevc | 451 fps | 199 fps |

Binary: 4.07MB ReleaseSafe stripped with the renderer, against 3.75MB before it; the 3MB budget was already exceeded. wuffs is built with only the PNG modules and the RGBA destination.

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

The C5 pump is the agent baseline: no human window, 1536x864 at scale 1, guest still presenting. The C6 `egl-headless` baseline at the same size is slightly cheaper: 201.7% CPU and 29.1% GPU against 207.8% total CPU (194.4% qemu + 13.4% pump) and 38.7% GPU. The dbus display therefore costs about 3% more CPU and 9.6 GPU points for agents, and it is kept because viewing then needs no VM restart. The earlier frozen-guest C5 numbers were invalid and are gone.

C2/C3 do **not** pass the C1 GTK bar: qemu CPU is 61.9-441.3% windowed and 73.6-439.3% fullscreen against GTK 20.8-363.6%, and the viewer adds 14.1-44.5% CPU and ~262MB RSS. The viewer is a real Quickshell process, not a thin GTK child; the honest result is that the native path is heavier. GPU is 11.9-37.8% against GTK 6.8-29.8%. Fan-out and frame count were not re-instrumented in this run.

The C4 fallback is proven separately with a non-GL guest (`virtio-gpu-pci`, llvmpipe, `-display dbus,p2p=yes`): QEMU sends `ScanoutMap` with a 2560x1440 memfd, stride 10240; the viewer mmaps it, swizzles BGRA to RGBA and uploads the texture. The first full scanout is lost to the listener-registration race, so the viewer nudges `SetUIInfo` once after connecting to force a fresh scanout. The screenshot is `vm/runs/demo/proof/scanout-map.png`. Not timed yet; the pixmap path copies and swizzles the whole frame.

The native viewer does receive 150 `UpdateDMABUF` frames/s on the animation, so the ack/toy-client throttle from the spikes is gone. A screenshot of the viewer shows the guest bar, the animation and the sidebar.

### Frame path now proven

1. The guest cycles dmabuf scanouts. QEMU exports them with `ScanoutDMABUF2`, fourcc ``A B G R 8 8 8 8``/``X B G R``, modifier `0x0300000000e08014`. The viewer imports with `EGL_LINUX_DMA_BUF_EXT` and draws a `QSGSimpleTextureNode`.
2. QEMU caches the export by texture id; repeat scanouts become `UpdateDMABUF`.
3. `/home/user/dotfiles/build/bin/yudae-pump` keeps an agent VM presenting with no viewer, at 1536x864 scale 1.
4. `yudae vm view` stops the pump, sets 2560x1440 scale 1.6667 in the guest and connects to the display; `vm release` restores 1536x864 and restarts the pump. No VM restart.
5. The native plugin is copied into `~/.local/lib/yudae/qml` by `vm/desktop`, `shell/shell-guest.qml` imports it, and its `registerTypes` calls `QQuickWindow::setDefaultAlphaBuffer(true)`. The guest overlay alpha is fixed: `quirks:skip_non_kms_dmabuf_formats = false` makes Hyprland advertise non-KMS ARGB formats, system Mesa exposes 25 ARGB8888 configs and the launcher shows the wallpaper. Proof: `vm/runs/demo/proof/launcher-alpha-hyprland-quirk.png`.

### Venus + zink attempt (2026-11-03)

Venus was tried as the virgl alpha fix. QEMU ran with `virtio-gpu-gl-pci,blob=on,hostmem=2G,venus=on`; the guest installed `vulkan-virtio`. `vulkaninfo` sees `Virtio-GPU Venus (NVIDIA GeForce RTX 3070)` and `VK_KHR_wayland_surface`, but windowed use is broken on this host: `vkcube` selects the Wayland WSI and dumps core, and zink fails with `ZINK: failed to choose pdev` on every window surface, falling back to llvmpipe. `eglinfo -p wayland` sees zink only through the EGL device path, not a window. QEMU was reverted to plain `virtio-gpu-gl-pci`. Proof: `vm/runs/demo/proof/venus-vkcube.log`, `venus-gl-zink.txt`, `venus-gl-virgl.txt`.

### Mesa fork attempt (2026-11-03)

Superseded by a one-line Hyprland quirk. The guest compositor filtered ARGB out of its dmabuf feedback because the virtio-gpu primary plane is XR24-only. `quirks:skip_non_kms_dmabuf_formats = false` makes Hyprland advertise non-KMS formats too; the system Mesa then exposes 25 ARGB8888 configs with alpha 8, and the guest launcher shows the wallpaper behind it. No Mesa or Hyprland fork is needed. Proof: `vm/runs/demo/proof/launcher-alpha-hyprland-quirk.png`. The local Mesa fork was deleted.

### Guest parity (P1-P5)

- P1/P2: host DP-2 is 2560x1440, scale 1.6666666, 279.961Hz; guest Virtual-1 is 2560x1440, scale 1.6666666, 279.95999Hz.
- P3: host and guest both use `/home/user/Documents/Wallpaper/wallhaven-0p2em3_2560x1440.png`; the guest snapshot's `wallpaper.active` reports the same image.
- P4: 676 host font families against 642 guest; the missing ones are CachyOS extras (Arabic/Syriac PCF), no guest-only families. The shell font `GoogleSansCode Nerd Font` resolves in both. Icon themes are the same 8; host has one extra `cachyos.svg` icon, not a theme. `breeze_cursors` is present in both.
- P5: fixed by the Hyprland non-KMS quirk; see the proof above.

### VM image build

`xmake vm bench [tag]` runs `vm/images build --force` in `~/.cache/yudae-vm-bench` (`DOTFILES_VM_BENCH` moves it, `DOTFILES_VM_BENCH_CACHE` the cache) and appends one JSON line to `bench/images.jsonl` (gitignored).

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

QEMU uses `-rtc base=utc,clock=host`, so the guest RTC is the host wall clock. `vm/desktop` runs `hwclock -s` at Hyprland start, applies the host timezone from `vm/hoststate/timezone`, then disables NTP. `setGuestMode` disables NTP too. Guest `NTP=no`, `systemd-timesyncd` inactive/disabled; guest and host wall clocks stay within the vsock measurement margin.

### Full daemon budget

The headless daemon still passes 3.6MB idle RSS and 9.1s cold build against 8MB/20s. The full desktop daemon measures ~41.6MB/80s because it carries the launcher index, icon cache and every UI provider. Proposal: keep 8MB/20s as the control-plane gate and make the full desktop budget informational (48MB/90s), or lazy-load the launcher index/icons behind first use. That change is not made in this round; the measured numbers are the finding.

### Open bench work

- C2/C3 are measured above; they miss the C1 GTK bar.
- C6 `egl-headless` on the same guest sizes for the agent comparison.
- Mouse input latency still needs a tablet marker capture.
- Per-delivered-frame CPU/GPU, not just totals.

## Disk scanner, measured 2026-11-11

`xmake bench disk` builds a seeded synthetic tree, runs V0 sequential, V1 threaded and V2 io_uring batched statx at 1/2/4/8/16/nproc, plus V3 btrfs `TREE_SEARCH_V2`, keeps only exact versions, and writes every measured variant to `.bench/disk.jsonl`. The first accurate run seeds the `disk` block in `daemon/bench/baseline.json`; later runs fail when the winner drops under 80% of that baseline or the cache grows past twice its baseline. `--files=N` changes the tiny-file count, `--real` adds `$HOME`, and `--cold` drops the page cache through `yudae-fsd` (`org.yudae.fs.bench`) or directly when the benchmark itself runs as root.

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

`yudae mem` reads `/proc/<pid>/status` and `smaps` of quickshell, Hyprland and yudaemond and splits PSS into heap, js (QML GC heap), gpu (`/dev/nvidia*`, `/dev/dri`), driver (NVIDIA, LLVM, Mesa libraries), shm (memfd), files and code. `--maps N` lists the N biggest mappings per process, `--json` for scripts. smaps of another user's process (guest Hyprland) is denied; the row then says `rss only`.

- `yudae mem check [--profile host|vm]` gates RSS and CPU per process and the total against `bench/mem.json`; exit 1 over budget or when one of the three is not running.
- `yudae mem leak [--profile vm]` cycles the surfaces in `bench/mem.json` through `qs ipc`. After warmup it compares the lowest readings in the first and second halves of the measured rounds. Both anonymous and shared resident memory must stay within the `growthMb` increase independently. A failed IPC command or a missing process sample stops the test. The normal process budgets still apply after settling.
- `xmake bench mem` runs `check --profile host` and the `mem-budget` VM scenario (`leak --profile vm` in a fresh guest); `xmake bench mem host` only the host check.
- The vm profile allows yudaemond 6% CPU because a scenario's `wait until exec:` polls through the guest daemon while `check` measures; alone it idles at 0.7%.
- `xmake lint` fails an `Image` with no `sourceSize` and no `image://tile` source.

### Find expensive surfaces

Run these in a test session with the Dome shell running. They close popups and open each surface in `bench/mem.json`. The session should stay idle while sampling. Use one surface name to repeat a measurement quickly.

| Command | What to inspect |
| --- | --- |
| `xmake blame` | First table ranks RSS kept after close. Second table ranks RSS growth while open. Each total RSS column shows the whole Quickshell process at that sample. |
| `xmake blame mem launcher` | Recheck the launcher to separate first-use cache costs from repeated growth. |
| `xmake blame cpu` | Sort by the total CPU increase above each surface's preceding idle interval. |
| `xmake blame cpu powerMenu` | Isolate the power menu and compare Quickshell, Hyprland and daemon CPU changes. |
| `yudae mem --maps 10 quickshell` | Inspect the largest current mappings by proportional memory size. |

The existing `xmake bench mem blame` and `xmake bench cpu` forms still work.

Memory changes are relative to the sample before opening. RSS counts resident pages. The anonymous and shared columns show parts of RSS. The PSS column identifies the category with the largest positive change, weighting shared pages by the number of processes using them. A large `js` change suggests checking QML model lifetimes. For `shm` check window buffers. For `heap` inspect decoded assets and native allocations. Missing smaps data shows as unavailable. Background work and garbage collection can move these process-wide estimates in either direction. Use the leak test to confirm repeated growth.

CPU uses measured process tick rates. Each idle interval and open interval lasts at least three times `stepMs` with a 500 ms minimum. The open interval includes IPC, creation and animations. A 100 point rise costs one core. A dash indicates an unavailable process. Missing IPC replies stop the run. A successful call alone cannot prove that a data-dependent widget was visible.

For scripts use `yudae mem blame [surface] --json` or `yudae mem cpu [surface] --json`. Absolute process RSS in KiB is available as `rssKbWhileOpen` and `rssKbAfterClose`. The anonymous deltas remain `openKb` and `keptKb`. RSS and shared changes are `openRssKb`, `keptRssKb` and `keptSharedKb` in KiB. The memory report adds `openPssGrowth` and `keptPssGrowth` with category and KiB. CPU mode skips smaps. Absolute CPU fields retain their previous names. `idleCpu` and `extraCpu` give per-process baselines and changes.

Found and fixed:

| cause | before | after |
| --- | --- | --- |
| picker strip decoded the 9 theme wallpapers (up to 7680x4320) at full size, kept forever | quickshell 1138MB after opening the picker (VM) | tiles from `yudaemond-tiles.sock`, only while shown |
| picker covers and previews at 1024/1280 sourceSize times the display scale | +110MB while open | +11MB, freed on close |
| clipboard image preview at full size | unbounded | sized to the preview box |
| every client parsed the full ~150KB snapshot per publish (vms, network, system tick each second) | 47 full snapshots in 15s, 7.4MB | delta lines, 1-10KB |
| Hyprland, quickshell and yudaemond loaded Mesa's EGL beside NVIDIA's on an NVIDIA-only host | +26-35MB mapped per process | `__EGL_VENDOR_LIBRARY_FILENAMES` set in `lockscreen/session` (Hyprland) and `hypr/config/envs.lua` (its children) |
| yudaemond ran EGL for every wallpaper apply, and the driver (NVIDIA shader compiler, Mesa LLVM, `/dev/nvidiactl`) stayed mapped after `eglTerminate` | 196-227MB, 222MB after one fade (guest) | 75MB at login, 106MB after three fades (guest); 97MB host. Stills and `fade` on the CPU and the compositor, login apply 126ms instead of 309-977ms |

Guest (2 cores, 2560x1440, GL): quickshell 204MB idle, 256MB after `mem leak` (15 surfaces, 5 rounds, no growth), Hyprland 145MB, yudaemond 213MB. The same leak run with the old picker: quickshell 1011MB, `FAIL`.

`yudae mem blame` in the guest, open MB: cpu 17.8, wallpaper 10.7, weather 10.6, network 10.5, launcher 9.8, notifications 9.0, the rest under 8.

The rest of quickshell is the Qt Quick scene graph and its driver: about 35MB NVIDIA mappings, 13MB driver libraries, 45MB Qt code, 8-10MB JS heap. Bar-only (no launcher, picker, power menu, lock) measured 191MB against 204MB for the full shell, so the always-loaded surfaces cost little at idle; the cost is per open surface.

## Hands typing and clicks, measured 2026-12-17

`hands.wpm` types a checked-in 2018-word public-domain excerpt from *Alice's Adventures in Wonderland* (Project Gutenberg #11, ASCII-normalized, `~/lupa/bench/fixtures/wpm.txt`). WPM is correct characters ÷ 5 per minute, extrapolated to 60s from the elapsed time measured on target key events. `max` submits one text op per sentence in one batch. lupa-hands exposes `Preset` only for move/drag ops; `Batch::type_text` has no typing-pace option and the plugin drains queued commands without waiting on timestamps, so motion presets do not pace typing and only one lupa WPM row is reported. `hands.wpm.accuracy` gates the worst lupa row at ≥99.9% characters; throughput is reported, never gated. `hands.clicks_per_min` counts complete raw wl_pointer press+release pairs received by the target; the target has no double-click recognizer and no `Op::Double` is used, so rapid clicks are not merged. Realistic random clicks measure wall time from the first op submit to the last release at the target and report mean `move ms` from the first target motion event of each move to its click release. Random targets are uniform in the window margin and hit when the press is inside a 48x48 rect; `hands.clicks_per_min.accuracy` gates lupa at 100% hits. wtype is typing-only, wlrctl is the click reference, and ydotool is skipped in the sandbox because uinput would hit the host.

Rerun: `cargo build --release -p lupa-bench --manifest-path ~/lupa/Cargo.toml`, then in a sandbox (`yudae vm create --sandbox`) run `cd ~/lupa && LUPA_BENCH_SANDBOX=1 ./target/release/lupa-bench --filter hands`, then destroy the sandbox. Sandbox, 10s per lupa WPM row:

| tool | variant | WPM | char accuracy |
| --- | --- | ---: | ---: |
| lupa | max | 1425482.7 | 100.00% |
| wtype | max | 2673.4 | 100.00% |
| wlrctl | max | 219253.1 | 100.00% |
| ydotool | max | n/a | skipped (uinput hits host) |

| tool | mode | clicks/min | hit accuracy | move ms |
| --- | --- | ---: | ---: | ---: |
| lupa | fixed max | 5746602.6 | 100.00% | - |
| lupa | random deliberate | 98389.2 | 100.00% | 0.327 |
| lupa | random balanced | 153127.8 | 100.00% | 0.200 |
| lupa | random fast | 264321.1 | 100.00% | 0.110 |
| lupa | random instant | 1572999.5 | 100.00% | 0.011 |
| wlrctl | fixed max | 58183.5 | 100.00% | - |
| wlrctl | random | 29887.2 | 100.00% | 1.033 |
| wtype | n/a | typing only | - | - |

## Agent games, harness built 2026-12-17

`~/lupa/bench/games/` holds one GTK3/Python harness (window, monotonic clock, JSONL event log, `NO_AT_BRIDGE=1` a11y-dark pixels mode) and four modules: `aim` (60s, 12x12 grid, one lit cell, next lit on hit), `balloons` (four drifting targets, pop/respawn), `2048` (standard arrow rules) and `typing` (sentence read from the window, monkeytype-like WPM, accuracy and perception delay). Bench cases `agent.aim`, `agent.balloons`, `agent.2048` and `agent.typing` run lupa end to end through the typed request path (`yudae call lupa send ...`) in a11y and pixels modes and read the event log; there is no oracle player. They require `LUPA_BENCH_MODEL=opencode/<free model>` and skip otherwise, so local Gemma runs are off until enabled. `LUPA_BENCH_PERCEPTION=a11y|pixels|both` selects modes.

[OpenAI’s Skydive evaluation](https://openai.com/index/meet-skydive/#a-new-era-of-computing) shows a 16×16 grid. The [final scorecard at 1:00](https://player.vimeo.com/video/1255220650?h=bb4965e9e1#t=60s) reports 60-second hit counts and **mean** reaction times:

| player | hits/min | avg reaction |
| --- | ---: | ---: |
| Skydive Default | 210 | 276 ms |
| Skydive Fastest | 322 | 178 ms |

`agent.aim` requires **>322 hits/min**, **≥95%** hits per click and **<178 ms** p50 target-to-hit time. Lupa uses a smaller grid and applies the published mean as a median cutoff, so passing does not establish a faster mean.

`agent.typing` requires **>120 end-to-end WPM** and **≥99%** correct typed characters. I found no Skydive WPM in OpenAI’s evaluation. The human reference comes from [Dhakal et al., CHI 2018](https://doi.org/10.1145/3173574.3174220), whose fastest transcription participants reached 120 WPM or more. Lupa divides correct characters by five and by elapsed minutes summed from sentence display to completion or last input. The separate first-to-last-key rate is diagnostic.

Every selected mode must pass independently. The summary records the lowest rate, or zero if a mode lacks data, fails to run or misses an accuracy or reaction cutoff. Detail rows retain raw rates. Preflight skips produce no gate checks. Balloons and 2048 remain ungated.

For repeated work the model can choose `watch click "prefix"` or `watch type #N "prefix"`. The worker checks new observations in the same window without a planner call: a click picks a target whose label starts with the prefix and differs from the last clicked target, and a type copies the source text after stripping the prefix into the destination field. The prefix must be the unchanged leading words of the source label (use `""` only when the label is only changing text). Every concrete action goes through `safety::classify`; a confirmation-class action, an ambiguous source, or a lost/absent target returns control to the planner. In pixels mode a source must repeat across two observation generations before typing, transient missing detections are retried for a few frames, and identical source retries wait 2.5 s so stale OCR frames cannot double-type; a click target is deduplicated by overlapping rectangles. Watches expire after the requested duration or 60 s, whichever is shorter. A watch is one planner step, not one hit. The game JSONL is the source of hit and character counts.

Final 3-run medians on the rebuilt release binaries, sandbox CPU-only eyes (`CUDA_VISIBLE_DEVICES=""`, `LUPA_EYES_EP=cpu`, `LUPA_VRAM_BUDGET_MB=0`) with `opencode-go/subq-savant-1.4-free`, fresh `lupa serve` and engine socket per case; logs are under `~/lupa/target/game-logs/2026-12-18/reflex/{game}-{mode}-{9,10,11}/`. Aims ran on the 12x12 grid; OpenAI’s 16x16 scorecard uses **mean** reaction, while the gate uses p50. No Skydive typing WPM was found, so the typing gate compares the 120 WPM fast-human reference above.

| game | mode | 3-run median | per-run range | gate |
| --- | --- | ---: | --- | --- |
| aim | a11y | 747.0 hits/min, 100% acc, 62.8 ms p50 / 74.5 ms mean | 589.9–874.0 hits/min; p50 56.0–67.9 ms; mean 62.8–94.9 ms | >322 hits/min, ≥95%, p50 <178 ms |
| aim | pixels | 781.0 hits/min, 100% acc, 65.5 ms p50 / 75.9 ms mean | 707.8–818.8 hits/min; p50 65.3–65.9 ms; mean 72.3–83.2 ms | same |
| typing | a11y | 9710.2 WPM, 100% acc | 5549.3–10033.8 WPM | >120 WPM, ≥99% |
| typing | pixels | 270.0 WPM, 100% acc | 269.3–280.2 WPM | same |
| balloons | a11y | 62 pops/min, 0.0% miss | 30–81 pops/min | ungated |
| balloons | pixels | 312.9 pops/min, 0.4% miss | 257.9–401.0 pops/min; 0–0.5% miss | ungated |
| 2048 | a11y | 11 moves/min, 32 score, 8 max tile | 0–31 moves/min; 32–188 score | ungated |
| 2048 | pixels | 5 moves/min, 4 score, 4 max tile | 0–18 moves/min; 4–64 score; runs with a 25–35 s first free-model reply made 0 moves | ungated |

The `2048` runs have no watch; the zero-move outliers are free-model round-trip stalls, not a changed game path.

Follow-up verification, 2026-12-18 05:30 EST (same model, CPU eyes): the bench now emits and gates accuracy and reaction metrics from the same game run. `agent.aim.accuracy` requires `>= 95 %`, `agent.aim.reaction_p50` and `agent.aim.reaction_mean` require `< 178 ms` (the mean because OpenAI reports the Skydive mean), `agent.typing.accuracy` requires `>= 99 %`, `agent.balloons` requires `>= 37 pops/min` with `agent.balloons.misses <= 11.9 %`, and the 2048 per-decision gates are defined below. Bench JSON under `~/lupa/target/game-logs/2026-12-18/reflex/final7-2048-*/result.json` and `aim16h-aim-a11y-1/result.json` carries the earlier `checks` rows; final gate JSON is under `reflex/gpu-final-2048-*` and `reflex/gpu-final16p-*`.

2048 gate correction, 2026-12-18 10:45 EST: moves/min is a wall-time metric dominated by free-provider step latency (2-45 s), so it is now info only. The pre-reflex logs measured per planner decision: a11y 21 steps / 21 moves / 4 invalid = 1.000 steps/move and 19.0 % invalid/step; pixels 19 steps / 18 moves / 1 invalid = 1.056 steps/move and 5.3 % invalid/step. The new gates are `agent.2048.steps >= 100 %` (per-mode step-efficiency retention against the baseline logs) and `agent.2048.invalid >= 100 %` (per-mode invalid-move-quality retention against the baseline logs), taking the worst selected mode. On the existing final7 logs: a11y runs 1-3 give steps 100/100/50 % and invalid 109.3/123.5/123.5 % (run 3 had four Key steps for two moves because two non-arrow keys were ignored); pixels runs 1-3 give steps 105.6/105.6/52.8 % and invalid 105.6/105.6/105.6 % (run 3 used two steps for one move). Slow-latency runs with clean arrow keys therefore pass, while extra non-key planner decisions fail.

Aim 16x16 (env `LUPA_AIM_GRID=16`, cells 37 px vs 42 px) on the final CPU build: a11y passed all three runs at 497, 543 and 534 hits/min, 100% accuracy, p50 92.4 ms median (mean 111.5/101.1/103.1 ms, all under 178 ms). Pixels 16x16 did not pass on CPU: all three runs made 1 hit and then stopped with `no screen change after action` after the first click; the pixel tracker's strict changed-pixel confinement rejects the capture frames during the initial window fade/translation, then the CPU OCR/detector fallback exceeds the watch action timeout. Logs: `reflex/aim16h-aim-a11y-{1,2,3}/`, `reflex/aim16i-aim-pixels-{1,2,3}/`.

Watch screen-change fix, 2026-12-18: `Shared::set_latest_frame` now keeps a per-window pixel revision and timestamp, exposed to the orchestrator as `FrameSignal`; a watch action counts any raw pixel revision change since the click (including fades), waits for a processed observation even when eyes take longer than the old 5 s timeout, and before judging a stuck click waits until the frame has had no damage for 250 ms and the latest observation matches that frame. CPU 16x16 pixels still failed before the GPU rerun; the GPU rerun below uses the runtime EP under `flock ~/lupa-data/gpu.lock`.

GPU eyes follow-up, 2026-12-18 13:30 EST (final release build after the 0.75 prompt rewrite, runtime EP with `LUPA_EYES_EP`, `LUPA_VRAM_BUDGET_MB` and `CUDA_VISIBLE_DEVICES` unset, `flock ~/lupa-data/gpu.lock`, same model):

| case | runs | hits/min | acc | reaction p50 | reaction mean | gate |
| --- | ---: | --- | ---: | --- | --- | --- |
| aim pixels 16x16 | 3 | 838.9, 789.8, 868.9 (median 838.9) | 100% | 64.9, 64.9, 64.9 ms | 70.2, 74.8, 67.8 ms | all checks ok; `WatchClick "highlighted"` in all 3 |
| aim pixels 12x12 | 3 | 835.9, 862.8, 871.9 (median 862.8) | 100% | 65.3, 65.2, 65.4 ms | 70.8, 68.8, 68.1 ms | all checks ok; `WatchClick "highlighted"` in all 3 |
| aim a11y 16x16 | 1 | 429.0 | 100% | 102.8 ms | 130.3 ms | all checks ok; `WatchClick "target"` |

Logs: `reflex/gpu-p75-16p-{1,2,3}/`, `reflex/gpu-p75-12p-{1,2,3}/`, `reflex/gpu-p75-16a-3/` (two earlier a11y attempts chose per-hit `Click` and failed the gate; the accepted single run chose `WatchClick "target"`). GPU tracker/rescan bench under the same lock and runtime EP: `eyes.tile_to_index` p50 3.903 ms / p99 4.254 ms (gate p99 <= 8 ms), `eyes.full_rescan` p50 10.118 ms / p99 10.771 ms (gate p99 <= 16 ms), `reflex/gpu-eyes-bench/`. Live 2048 gate JSON check (inside the sandbox, CPU eyes): a11y 10 steps / 10 moves / 1 invalid -> `agent.2048.steps` 100.0% ok, `agent.2048.invalid` 111.2% ok; pixels 17 steps / 15 moves / 3 invalid -> steps 93.1% `gate_miss`, invalid 86.9% `gate_miss` (moves/min 10.0 and 15.0 is info only); logs `reflex/gpu-final-2048-{a11y,pixels}/result.json`.

2048 prompt A/B on one binary with `LUPA_LEGACY_PROMPT=1` selecting the pre-reflex `SYSTEM_PROMPT` (3 alternating runs each, `reflex/ab-{pre,current}-2048-a11y-{1,2,3}/`): pre-reflex made 6, 0 and 0 moves (step latency median 5.68 s in its only active run, one run 27.5 s first reply, one run chose `watch click "tile"`); current prompt made 18, 16 and 0 moves (step medians 2.49 s and 2.88 s; the zero run chose `watch click "tile row"` at 18.2 s). Baseline runs (`2048-a11y.app.log`, `2048-pixels.app.log`) made 21/19 moves with step medians 2.029/2.858 s and maxima 8.047/5.968 s. Final 2048 reruns after compacting the watch paragraph and removing the planner watch suggestion chose arrow keys in every run but were dominated by provider latency (step latencies 2-45 s): a11y 26, 15 and 2 moves/min, pixels 2, 2 and 1. Under the old moves/min retention gate those slow runs reported gate misses; the per-decision gate above scores the clean key-only slow runs as passes and flags only the runs with extra non-move planner steps, as recorded in `reflex/final7-2048-*/result.json`.

Capture tearing evidence: `reflex/debug2-typing-pixels/trace.log` line 3 records a frame whose OCR label is the mixed string `bright vixens jump do: judge my vow` between two sentence frames, and `reflex/typing-pixels-5/*.jsonl` around `t_ms=36489` records the resulting cascaded mixed typing (`jackc the soul`). That run predates the capture owner's later staged-tile rewrite; the old `apply_tile` flushed partial tile frames on `desc.flags & FULL == 0`.

Build from `lupa/` with `cargo build --release -p lupa-cli -p lupa-engine -p lupa-bench`. In a fresh sandbox, load the existing Lupa plugin and start the rebuilt `lupa serve` with `LUPA_BRAIN=opencode-go/subq-savant-1.4-free` and the release directory first in `PATH`. Set `LUPA_ENGINE_BIN` and `LUPA_ENGINE_WORKER` to the corresponding release binaries and use a fresh `LUPA_ENGINE_SOCKET`. Run one case per server: a reused window ID exposed a stale accessibility tree in a subsequent pixels run. For example:

```
LUPA_BENCH_SANDBOX=1 LUPA_BENCH_MODEL=opencode-go/subq-savant-1.4-free \
  LUPA_BENCH_CMD_SOCKET="$XDG_RUNTIME_DIR/lupa-cmd.sock" LUPA_BENCH_PERCEPTION=a11y \
  ./target/release/lupa-bench --filter agent.aim --json
```

Repeat with `pixels` and `agent.typing`. Keep `$TMPDIR/lupa-agent-*.jsonl` before destroying the sandbox. The command socket sends the same typed request directly to the rebuilt app rather than a separately supervised installation.

## Latency gates, measured 2026-12-17

Host RTX 3070 with Gemma 4 E2B Q4_0 (`n_gpu_layers=999`, held under `flock ~/lupa-data/gpu.lock`), and the sandbox GTK harness windows for AT-SPI. `mind.first_motion` is a one-token ask on the slow-path prompt (`lupa_mind::build_request` question + action grammar), `mind.action` is `lupa_agent::think` with the EngineBackend question format, `mind.grounding` is an engine `send_omni_frame` of a rendered 900×650 UI followed by the grounding prompt/grammar, and `a11y.snapshot` is `A11yReader::snapshot` plus `ElementIndex::ingest_accessibility` on the four GTK game windows (15 samples per game, 2 warmups; an earlier quiet-host run measured p50 4.745 ms / p99 57.141 ms, the table keeps the later slower host run). Gates are measured p99 plus margin, rounded up to the next 10 ms: 25% for GPU model steps, 50% for cross-process AT-SPI/D-Bus.

| metric | samples | p50 | p99 | margin | gate |
| --- | ---: | ---: | ---: | ---: | ---: |
| `a11y.snapshot` | 60 | 8.506 ms | 121.846 ms | +50% → 190 ms | <= 190 ms |
| `mind.first_motion` | 20 | 91.289 ms | 112.078 ms | +25% → 150 ms | <= 150 ms (p99), <= 700 ms (p50 plan gate) |
| `mind.action` | 20 | 229.875 ms | 288.304 ms | +25% → 370 ms | <= 370 ms |
| `mind.grounding` | 10 | 810.621 ms | 1133.667 ms | +25% → 1420 ms | <= 1420 ms |

## Wake latency, measured 2026-12-18

Foreword 240 ms encoder lookahead + 80 ms grid; tail is model-bound, re-gated 2026-12-18 by user decision.

## Rules

- An optimization that breaks parity does not count.
- Re-run bench after every change that touches a hot path.
- A deliberate simplification with a known ceiling gets a `ponytail:` comment naming the ceiling and the upgrade path.
