# Building with Buck2 and Nix

Nix is the public entry point. Install Nix with flakes enabled, clone the repository, and run `nix run .#build`. Nix supplies Buck2, NativeLink, Rust 1.101.0, Zig 0.17.1 and every native build dependency from `flake.lock`; nothing is installed from the host package manager for a build. Buck2 is the only build engine.

NixOS x86_64 is the full desktop, daemon, VM and image development target. macOS arm64 builds and tests the app, shell and agent targets. Host integration points stay on the host: the kernel and KVM, GPU drivers and Vulkan/EGL ICDs, the systemd user manager, PAM/session configuration, and the Apple SDK/Xcode tools. A checkout that still has Bazel output in `target/` is detected by the launcher, which prints the command that removes it.

## Commands

The default app dispatches the named commands and forwards other words to Buck2. On Linux, use the [NixOS modules](nixos.md) for packages, services and Hjem configuration. The install command is available on macOS only.

```sh
nix run .#build [NAME...]        daemon, shell and lupa when no name is given
nix run .#build -- --release     the optimized profile, stripped
nix run .#build -- --changed     only what differs from main, uncommitted work included
nix run .#build -- --jobs 4      four local jobs
nix run .#build -- --low-memory  one local job
nix run .#build -- --priority low   behind (or, with high, before) the other workspaces
nix run .#build -- --standalone     without the shared service
nix run .#test [NAME...]         every test; --affected works like --changed
nix run .#install -- [PIECE]     macOS only, dome-app and lupa by default, oculus separately
nix run .#run -- NAME [ARGS]     a tool (vm, plugin, icons, blame, dead-code, desktop-gate) or a built program
nix run .#lint    nix run .#bench    nix run .#doctor
nix run .#watch [NAME...]        build again after every change
nix run .#profile [NAME...]      build, then the slowest path and a trace in buck-out/profile.json
nix run .#status    nix run .#workers    nix run .#resources
nix run .#cache -- stats | verify | gc | clean
nix run .#clean [-- --workspace]
nix run .#daemon -- status | stop | restart
nix run .#release -- [--minor|--major|--version X.Y.Z] [--name TEXT] [--notes TEXT] [--draft]
nix run .#notes -- VERSION [--auto]
nix run .#buck2 -- ARGS          plain Buck2; so does nix run . -- uquery ...
nix run .#help
```

The run-script names also have named apps: `vm`, `plugin`, `icons`, `blame`, `dead-code`, `desktop-gate`, `lint`, `bench`, `doctor`. Passing `--` forwards the remaining arguments unchanged, for example `nix run .#build -- --release daemon` or `nix run .#test -- //daemon:daemon-tests -- --nocapture`.

Built programs are linked under `target/bin/<package>/<name>`, where services, VM scenarios and scripts look for them. When the machine has its own glibc, at least as new as the one Nix builds with, the programs there are copies that start through the system loader and take glibc, PAM, EGL and Vulkan from the system: Nix's PAM cannot check a password outside NixOS, and its loader does not find the graphics driver.

`--jobs` and `--low-memory` run this build's actions outside the shared service: finished results are still reused, except most Rust compiles, which have other inputs there, and identical work running elsewhere is not joined. Without them the shared budget already limits everything.

## Packages

`nix build` runs Buck2 in release mode with a per-package source tree. When a target gains a dependency outside that tree, update its file set in `nix/packages.nix`. Unrelated edits such as changes to this guide leave the package derivations unchanged. Each build uses the pinned Nix source archives and copies only the declared artifacts to `$out`. The sandbox stays enabled and the build uses neither the shared daemon nor NativeLink.

```sh
nix build                       # Linux: dome bundle; macOS: Dome.app
nix build .#daemon              # Linux: bin/yudaemond
nix build .#headless            # Linux daemon and Lupa without the GUI
nix build .#shell               # bin/dome-shell
nix build .#lupa                # bin/agentd, lupa, dome-speech, dome-remote
nix build .#oculus              # Linux: bin/oculus
nix build .#malta               # Linux: bin/mt
nix build .#dome-app            # Linux: bin/dome-app; macOS: Applications/Dome.app
nix build .#launcher            # the packaged dispatcher runtime
```

Interactive `nix run` builds against the live checkout and shares its Buck2/NativeLink state; `nix build` is hermetic and independent. Both call the same `BUCK` rules. The packaged binaries link against Nix store libraries with their runtime library path set; they are Nix packages, not standalone tarballs for machines without the store. Release tarballs and the macOS zip keep their existing layout.

## How it works

Nix evaluates the flake once and produces the launcher environment: absolute store paths for compilers, binutils, Rust, Zig, Wayland scanner and protocols, headers and libraries, plus the tool PATH. The dispatcher (`nix/launcher.nix`) finds the active checkout from the current directory (or `DOME_WORKSPACE`/`BUILD_WORKSPACE_DIRECTORY`), never from a store path, and works on that checkout. The dispatcher is one shell program: `nix/launcher.nix` puts the parts in `tools/launcher/` together with `writeShellApplication`, which runs shellcheck over them, and writes every fixed value into it (tool paths, the `[dome]` buckconfig section, the NativeLink config, the command table). The rest of `tools/*.sh` runs from the checkout and calls the same dispatcher; nothing calls Nix recursively.

Every invocation writes `.buckconfig.local` with explicit absolute paths for the C/C++ toolchain, Rust, Zig, Python, shell, Wayland, and native include/library directories, plus a cache identity derived from the resolved toolchain and native dependency store paths (on macOS, the host clang and SDK version). Buck2's bundled prelude hardcodes `/usr/bin/env` in generated wrapper scripts, which Nix's build sandbox does not have. The flake therefore pins the matching prelude source, rewrites those paths to the Nix store and applies `build/prelude.patch` in one derivation (`nix/prelude.nix`); the dispatcher copies the result into the gitignored `prelude/` cell once per checkout. The patch stops a Rust compile on the Linux service from taking dependency sources as inputs; builds outside the service (a Mac, the checks, `--jobs`, `--low-memory`) still declare them. After a Buck2 update that changes that line, `nix run` stops because the patch does not apply; make the patch again from the matching prelude and update `nix/prelude.nix`. Build actions do not rely on `/usr/include` or an inherited `PKG_CONFIG_PATH`; the launcher makes NixOS GPU drivers available through `/run/opengl-driver/lib`.

One NativeLink process per user holds the results of every action and runs the missing ones. All workspaces send their actions to it, so a finished action is reused, an action already running is joined, and there is one budget of CPUs and memory for all of them. `nix/nativelink.nix` describes it: its config, unit properties, slice and default limits. It starts with the first build, listens on `127.0.0.1` with a certificate only this user can read, and stops after ten idle minutes. One Buck2 daemon serves all workspaces and stops after ten idle minutes too. It lives in `~/.cache/dome/buck2/anchor`, so removing a worktree does not hurt the others.

On Linux with systemd all of it, compilers included, runs in `dome-build.slice`: 60 % of the RAM, 4 GB of swap, low CPU and disk weight. Without systemd there is no hard limit, only the action budget and `nice`.

On macOS actions run in Buck2 itself, because NativeLink spends too much CPU on small files there, and the service only keeps results. Results are shared between worktrees, except those of a worktree that was built before and has uncommitted changes: saving them would slow every edit by 0.7 s. Because the compiler reads our sources in place there, `build/action.rs` refuses a result when a source changed after the build started, and the launcher builds again. Identical work running at the same time is not joined, and there is no common budget or hard memory limit.

An action declares what it needs: 1 CPU and 700 MB, `large` 2 CPUs and 2.5 GB (Zig, the big links), `whole` 4 CPUs and 5 GB. The sum is kept under 45 % of the RAM, so at most three Zig objects compile at once.

Native debug builds use the same Buck2 configuration for normal dependencies, proc macros and Cargo build scripts. Each lock file still resolves its own crates and features. Release targets keep their optimized configuration. On Linux x86-64, debug builds use Zig’s native backend for the compiler runtime too.

Cached crates and files are checked with `sha256sum` before use. A missing or damaged one is downloaded again by `build/fetch.sh`, which also unpacks it and checks out git sources.

The dispatcher starts the service as the transient unit `dome-build-service-PORT`. A NixOS module can declare the same service from `nativelinkService` in `nix/launcher.nix` (`serviceConfig` and `slice`); the dispatcher then finds it running and uses it. It belongs to one user and is never shared with a guest: a guest starts its own.

`build/action.rs` runs every Rust compile and Cargo build script and links each crate's dependencies into one folder, in place of the prelude's Python scripts. Anything unusual goes to the original script. It is one file without dependencies, compiled by plain `rustc` before the first crate.

If the service cannot start or dies, the launcher says so and builds alone: no shared results, no joining, no common budget. Actions that failed because a tool broke, not the code, are tried once more.

Settings, all optional, in `~/.config/dome/build.conf`:

```ini
[build]
cpus = 8
memory_percent = 45
disk_gb = 40
idle_minutes = 10
slice_memory_high = 58%
slice_memory_max = 60%
slice_swap_max = 4G
slice_cpu_weight = 20
slice_io_weight = 20
```

Everything writable lives in `~/.cache/dome/buck2`: `service` (results), `downloads`, `zig`, `rustc` (incremental state of our own crates, debug only), `keys`. The Nix store holds toolchains and native dependencies, not writable caches. Sources are downloaded once into `downloads` and reused across worktrees; `nix build` uses a Nix-pinned copy instead.  The service removes the least used results above its size; the rest is cleaned when the service stops, or by `nix run .#cache -- gc`. Cache commands never run Nix garbage collection or remove anything outside `~/.cache/dome/buck2`.

## Development shell

```sh
nix develop
```

The shell has the same pinned toolchain, headers and libraries as `nix run`, and the dispatcher as `dome` (`dome build daemon`). Use it when an editor or debugger needs the tools. `gh` and `reindeer` are in the development shell; `gh` is also in the launcher environment for releases.

## Releases

`nix run .#release` starts `.github/workflows/release.yml` on `main` and prints the run link. The workflow takes `main` as it is on GitHub, works out the next patch version from the latest tag (the first is `0.1.0`; `--minor`, `--major` or `--version X.Y.Z` choose another), builds and tests Linux and macOS with that version stamped into the programs and `Info.plist`, and only then creates the tag and release. Contents are a Linux archive of the daemon, shell and Lupa, `Dome.app` zipped, and `SHA256SUMS`. The app is signed ad hoc, so other computers warn before opening it.

`nix run .#notes -- VERSION` edits the description in `$EDITOR` and saves it with `gh`; `nix run .#notes -- VERSION --auto` writes GitHub's generated notes again.

## Changing the build

- Rust dependencies: the whole repo is one Cargo workspace at the root; change `Cargo.toml` and `Cargo.lock`, run `python3 tools/buckify.py` (needs `reindeer`) and keep `third-party/rust/` with the change.
- A tool: a shell script in `tools/` that starts with `. "${BASH_SOURCE[0]%/*}/lib.sh"`. `tools/launcher_test.sh` holds the tests of the dispatcher.
- Third-party archives: `nix/sources.nix` reads the `BUCK` fetch rules directly, so `nix build` stays offline-pinned.
- A target: `BUCK` next to the code. The rules are in `build/`: `rust.bzl`, `zig.bzl`, `fetch.bzl`, `test.bzl`.
- System libraries are set per Zig program: `deps` and `linker_flags` of `zig_binary`.
- After changing Nix dependencies or system headers nothing is needed: the resolved store identity is part of every key.

## Caches of Nix packages

`nix/cachix.nix` holds the name and the public key of the Cachix cache of Dome. Both are null, because the cache does not exist yet. Nix packages come from `cache.nixos.org` until then. NativeLink results and Cachix packages are separate: neither fills the other.

To turn it on, create the cache, put its name and public key in that file, and set the `CACHIX_AUTH_TOKEN` secret and the repository variable `CACHIX_PUSH` to `true`. Every CI job then reads from it, after checking that Cachix gives the same key. Only the `publish` job of `check.yml` writes to it, on `main`, after the tests. The build and test jobs always compile with Buck2, whatever the cache holds.

The `nixos` job evaluates the flake and builds the checks named `eval-`, `refuse-` and `editions`. The `boot` job starts the agent edition in a VM, on `main` only, because it needs KVM and a whole build.

## Measuring cold builds

On Linux, run `nix develop -c python3 tools/build_bench.py --old BASELINE_CHECKOUT --new . --only cold --reps 5 --out cold.jsonl`. The two alternate; `--old` can be left out. The benchmark copies the sources into `~/dome-bench/compare/old` and `new` and clears that benchmark’s results and incremental state before each build. It keeps downloaded sources and toolchains. Prefetch them with one trial before comparing results. The full build covers the daemon, shell and Lupa. The small build covers the daemon and agent client. Use `--table --out cold.jsonl` to summarize the samples.

## Shell and Python

Nix, Buck rules and shell do the work of the build. Python stays in Nix's closure because the prelude of Buck2 is written in it.

| Was | Now |
|---|---|
| `launcher/settings.py`, `setup.py` | `nix/launcher.nix` for fixed values, `launcher/setup.sh` for settings, the prelude copy and `.buckconfig.local` |
| `launcher/service.py`, `keeper.sh` | `nix/nativelink.nix` for config and limits, `launcher/service.sh` for keys, start, idle stop |
| `launcher/main.py` | `launcher/main.sh` |
| `launcher/affected.py`, `report.py`, `cache.py`, `release.py` | the same names in shell, with `jq` |
| `launcher_test.py` | `launcher_test.sh` |
| `install.py`, `lint.py`, `doctor.py`, `plugin.py`, `blame.py`, `bench.py`, `icons.py` | the same names in shell |
| `dead_code.py`, `desktop_check.py` | `dead-code.sh`, `desktop-gate.sh` |
| `check_plugins.py`, `hypr_check.py`, `desktop_gate_test.py`, `icons_test.py`, `oculus_ui_test.py` | the same names in shell |
| `vm.py` | the dispatcher runs `vm/images` |
| `common.py` | `lib.sh`, `launcher/common.sh` |
| `build/fetch.py` and the shell in `fetch.bzl` | `build/fetch.sh` |

First-party Python that is left in `tools/` and `build/`:

| File | Why it stays | How it can go |
|---|---|---|
| `build/fast_filter.py`, `shims/asyncio.py` | They stand in for scripts of the prelude, run once per Rust action and hand unusual calls to the original. They are inputs of every Rust action, so a port throws away every stored result. | One Zig program built by Nix, once the prelude lets a toolchain name these tools without a longer patch |
| `build/rustc.py` | Keeps incremental state for our own crates, on both systems. It is an input of the same actions. | Together with the three above |
| `tools/build_helpers_test.py` | Compares those helpers with the prelude's own scripts | With them |
| `tools/buckify.py` | Turns the root workspace lock into the shared crate rules under `third-party/rust/` when a Rust dependency changes. Nobody needs it to build. | `builtins.fromTOML` in Nix, or a `reindeer` that reads workspaces |
| `tools/build_bench.py` | Benchmark with threads, cgroup sampling and medians. Nobody needs it to build. | Delete it when the comparisons are no longer wanted |
| `tools/lupa_cursors.py` | Reads Xcursor files and writes PNG, which needs zlib | Nix package of the converted cursors, or the image code of the shell |

## When something is wrong

| You see | Do |
|---|---|
| `building alone` | read `~/.cache/dome/buck2/service/log` |
| a result you do not trust | `nix run .#cache -- verify`, then `nix run .#clean` and build again |
| slow builds | `nix run .#status`, `nix run .#profile` |
| the disk is full | `nix run .#cache -- gc`, lower `disk_gb`, or `nix run .#cache -- clean` when nothing builds |
| `not in a Dome checkout` | run from inside the checkout or set `DOME_WORKSPACE=/path/to/checkout` |
| missing `nix` | install Nix with flakes enabled as described in `README.md` |

## What was checked

Built and tested on Linux through Nix: daemon, shell, Lupa, Oculus, Malta, tests, lint, cache verify, `nix build` packages. App and agent targets are supported on macOS arm64 through the same flake. Test host integration on the target machine or VM. Timing-sensitive tests such as `oculus_ui_test` and the shell lock cooldown test can fail under heavy machine load; they pass when run alone.

## Results

The numbers of the shell dispatcher are under "Shell dispatcher".

Measured on Linux on 2026-12-29 with the Buck2 migration: 4 cores, 8 threads, 16 GB RAM, five alternating runs each, medians of Bazel and Buck2. Result caches were empty for a cold build; downloads were kept. "Full" is the daemon, the shell and Lupa. "Small" is the daemon and the agent client.

| Work | Agents | Bazel | Buck2 | Change |
|---|---:|---:|---:|---:|
| full cold build | 1 | 258.8 s | 186.9 s | -28 % |
| small cold build | 1 | 81.6 s | 13.9 s | -83 % |
| same small cold build at once | 2 | 113.8 s | 14.5 s | -87 % |
| new worktree, warm cache | 1 | 19.6 s | 3.1 s | -84 % |
| nothing changed | 1 | 0.55 s | 0.10 s | -82 % |
| edit a shared Zig file | 1 | 14.5 s | 4.2 s | -71 % |
| edit the shell | 1 | 6.4 s | 2.5 s | -61 % |
| peak RAM, full cold build | 1 | 7.2 GB | 3.5 GB | -51 % |
| peak RAM, small cold build | 2 | 9.7 GB | 2.5 GB | -74 % |
| CPU time, full cold build | 1 | 1,711 s | 1,032 s | -40 % |

The raw rows are in `~/dome-bench/raw/final-2026-12-29.jsonl` on that computer.

On a Mac the Dome app takes about as long from cold with either (97 to 101 s and 94 to 99 s, two or three runs), a new worktree 2.2 to 2.5 s against 6.8 s, and an app edit 1.6 s against 2.9 s. The first edit in a new worktree takes 11 to 12 s, because that is when the compiled libraries are fetched.

### Shell dispatcher

The shell dispatcher against the Python one, on the same Linux computer on 2026-12-30 while other builds ran (load 14 to 24). Small build, three alternating rounds each, median and range. The gain is only in the no-op; cold and warm are within the noise.

| Work | Python | Shell | Runs each |
|---|---:|---:|---:|
| small cold build | 19.4 s (19.1 to 20.2) | 19.1 s (16.8 to 19.2) | 3 |
| cleaned checkout, warm cache | 1.00 s (0.79 to 1.56) | 0.84 s (0.77 to 1.28) | 3 |
| nothing changed | 0.13 s (0.12 to 0.18) | 0.09 s (0.09 to 0.15) | 15 |

On a Mac the no-op is slower: 0.093 s (0.092 to 0.103) with Python, 0.107 s (0.103 to 0.116) with the shell, 11 runs each. Both dispatchers get the same cache keys: a build made with one was 165 of 165 cache hits with the other.

### Later gains

Two changes came after that table: the prelude patch, and `build/rustc_action.py`, a smaller version of the prelude's Python wrapper around rustc that hands anything unusual to the original. Measured against the commit before them on the same computer, three alternating cold builds each, medians: full 189.5 s to 175.4 s, CPU time 1,020 s to 942 s, small 14.3 s to 12.1 s. Peak RAM did not change measurably.

`build/action.rs` then replaced that Python wrapper, and the Mac unpacks crates with `tar` like Linux. Measured on a Mac (M3 Pro) on 2026-12-30, cold and without the shared service, alternating, medians: Lupa 71.1 s to 61.0 s (three each), the Dome app 86.0 s to 78.1 s (two each). A helper process needs 2 MB instead of 17 MB. Running build scripts through it as well took their steps from 19.1 s to 13.0 s in one build of the app. Linux was not measured.

### Tried and dropped

Cranelift, the faster code generator of nightly Rust, was tried for debug builds on 2026-12-29 with the nightly of 2026-11-20. It builds everything, but gains nothing: 192 to 207 s for a full cold build against 198 s, about 1,085 s of CPU against 1,050 s, and edits of the shell and the kit are no faster. Nightly without Cranelift needs about 1,195 s of CPU, which eats what Cranelift saves.

Starting dependents before a crate is finished (pipelining) made the cold build slower, 184 s to 234 s, and took 6.0 GB instead of 3.3 GB. Bundling the build files did too, 167 s to 202 s.

`-Zthreads=4` on the five largest Rune crates, debug only, saves about 16 s for 0.7 GB more RAM. It is not used, because it needs `RUSTC_BOOTSTRAP=1`, an unstable switch, on the stable compiler.

Replacing `aws-lc-rs` with `ring` in Lupa would save its slowest build step, 12.6 s of about 220 s, but `ring` has no post-quantum key exchange, which the connections to the model providers use now. Leaving out Rune's PDF preview and KDE blur changed neither the build time nor the size of the app. Its spelling crate builds in 0.3 s and also provides the text replacements of macOS.

### Known limits

- 4, 6 and 8 agents at once were never measured against Bazel.
- An edit of `main.zig` is slower, because Bazel kept a Zig compiler with its state in memory.
- `oculus_ui_test` plays video in real time and can fail while the computer is overloaded; run it alone then.
- The checks of pull requests skip `//desktop/check:gate_test`, whose frame times need a real computer.

### Going back

Revert the commit "build: make Buck2 the only builder" and add the `version` module to `daemon/BUILD.bazel`: the Bazel build of the daemon was already broken without it.
