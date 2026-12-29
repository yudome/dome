# Building with Buck2

`./dome` builds with Buck2. `bazel` still works and stays the default for now, see [Results](#results). Both read the same sources and lock files. Use one worktree per builder: Bazel keeps its output in `target/`, which Buck2 cannot watch, so `./dome` stops in a checkout Bazel has used.

## What it needs

`buck2` 2026-12-15 and `nativelink` 1.10.3 on `PATH`. Rust, Zig, crates and archives are downloaded once per user and checked against the hashes in `tools/launcher/pins.py`, `third-party/` and the `BUCK` files. Nothing else is set up by hand: a new Git worktree or jj workspace builds at once, offline too after the first build.

NativeLink is under the Functional Source License 1.1: free to use here, not free to sell as a competing service.

## Commands

~~~sh
./dome build [NAME...]        daemon, shell and lupa when no name is given
./dome build --release        the optimized profile, stripped
./dome build --changed        only what differs from main, uncommitted work included
./dome build --jobs 4         four local jobs
./dome build --low-memory     one local job
./dome build --priority low   behind (or, with high, before) the other workspaces
./dome build --standalone     without the shared service
./dome test [NAME...]         every test; --affected works like --changed
./dome install [PIECE]        daemon, shell, lupa, dome-app, malta, oculus, fsd, seat, greeter, lupa-speech, lupa-cursors
./dome run NAME [ARGS]        a tool (vm, link, plugin, icons, blame, dead-code, desktop-gate) or a built program
./dome sim dome    ./dome lint    ./dome bench    ./dome doctor
./dome watch [NAME...]        build again after every change
./dome profile [NAME...]      build, then the slowest path and a trace in buck-out/profile.json
./dome status    ./dome workers    ./dome resources
./dome cache stats | verify | gc | clean
./dome clean                  this workspace only
./dome daemon status | stop | restart
./dome release [--minor|--major|--version X.Y.Z] [--name TEXT] [--notes TEXT] [--draft]
./dome notes VERSION [--auto]
./dome buck2 ARGS             plain Buck2; so does any other word: ./dome uquery ...
~~~

Built programs are linked under `target/bin/<package>/<name>`, the same paths Bazel uses, so services, VM scenarios and scripts need no change.

`--jobs` and `--low-memory` run this build's actions outside the shared service: finished results are still reused, but identical work running elsewhere is not joined. Without them the shared budget already limits everything.

## How it works

One NativeLink process per user holds the results of every action and runs the missing ones. All workspaces send their actions to it, so a finished action is reused, an action already running is joined, and there is one budget of CPUs and memory for all of them. It starts with the first build, listens on `127.0.0.1` with a certificate only this user can read, and stops after ten idle minutes. One Buck2 daemon serves all workspaces and stops after ten idle minutes too. It lives in `~/.cache/dome/buck2/anchor`, so removing a worktree does not hurt the others.

On Linux with systemd all of it, compilers included, runs in `dome-build.slice`: 60 % of the RAM, 4 GB of swap, low CPU and disk weight. Without systemd there is no hard limit, only the action budget and `nice`.

On macOS actions run in Buck2 itself, because NativeLink spends too much CPU on small files there, and the service only keeps results. Results are shared between worktrees, except those of a worktree that was built before and has uncommitted changes: saving them would slow every edit by 0.7 s. Because the compiler reads our sources in place there, `build/rustc.py` refuses a result when a source changed after the build started, and `./dome` builds again. Identical work running at the same time is not joined, and there is no common budget or hard memory limit.

An action declares what it needs: 1 CPU and 700 MB, `large` 2 CPUs and 2.5 GB (Zig, the big links), `whole` 4 CPUs and 5 GB. The sum is kept under 45 % of the RAM, so at most three Zig objects compile at once.

Native debug builds use the same Buck2 configuration for normal dependencies, proc macros and Cargo build scripts. Each lock file still resolves its own crates and features. Release targets keep their optimized configuration. On Linux x86-64, debug builds use Zig’s native backend for the compiler runtime too.

On Linux, cached crates and files are checked with `sha256sum` before use. A missing or damaged download goes through the same Python downloader as the first build. The system `tar` extracts crates.

If the service cannot start or dies, `./dome` says so and builds alone: no shared results, no joining, no common budget. Actions that failed because a tool broke, not the code, are tried once more.

Settings, all optional, in `~/.config/dome/build.conf`:

~~~ini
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
~~~

Everything lives in `~/.cache/dome/buck2`: `service` (results), `downloads`, `toolchains`, `zig`, `rustc` (incremental state of our own crates, debug only), `keys`. The service removes the least used results above its size; the rest is cleaned when the service stops, or by `./dome cache gc`.

## Releases

`./dome release` starts `.github/workflows/release.yml` on `main` and prints the run link. The workflow takes `main` as it is on GitHub, works out the next patch version from the latest tag (the first is `0.1.0`; `--minor`, `--major` or `--version X.Y.Z` choose another), builds and tests Linux and macOS with that version stamped into the programs and `Info.plist`, and only then creates the tag and release. Contents are a Linux archive of the daemon, shell and Lupa, `Dome.app` zipped, and `SHA256SUMS`. The app is signed ad hoc, so other computers warn before opening it.

`./dome notes VERSION` edits the description in `$EDITOR` and saves it with `gh`; `./dome notes VERSION --auto` writes GitHub's generated notes again.

## Changing the build

- Rust dependencies: change `Cargo.toml` and the lock file, then run `python3 tools/buckify.py` (needs `reindeer`) and keep `third-party/` with the change.
- A target: `BUCK` next to the code. The rules are in `build/`: `rust.bzl`, `zig.bzl`, `fetch.bzl`, `test.bzl`.
- System libraries are set per Zig program: `deps` and `linker_flags` of `zig_binary`.
- After changing system headers or libraries nothing is needed: their fingerprint is part of every key.

## Measuring cold builds

On Linux, run `python3 tools/build_bench.py --buck2 . --only cold --reps 5 --out cold.jsonl` from a dedicated Buck2 checkout. The benchmark copies the sources into `~/dome-bench/compare/buck2` and clears that benchmark’s results and incremental state before each build. It keeps downloaded sources and toolchains. Prefetch them with one trial before comparing results. The full build covers the daemon, shell and Lupa. The small build covers the daemon and agent client. Use `--table --out cold.jsonl` to summarize the samples.

## When something is wrong

| You see | Do |
|---|---|
| `building alone` | read `~/.cache/dome/buck2/service/log` |
| a result you do not trust | `./dome cache verify`, then `./dome clean` and build again |
| slow builds | `./dome status`, `./dome profile` |
| the disk is full | `./dome cache gc`, lower `disk_gb`, or `./dome cache clean` when nothing builds |

## Bazel and Buck2 side by side

Checked on Linux unless a row says otherwise.

| Bazel | Buck2 | Checked by |
|---|---|---|
| `bazel build daemon\|dome\|lupa\|malta\|oculus\|dome-app` | `./dome build` with the same name; `shell` is `dome` | all built; `bazel build daemon` itself fails today, `//:daemon` works |
| `daemon-c`, `daemon-headless`, `daemon-sim`, `build-index`, `theme-cover`, `daemon-tests`, `malta-tests`, `oculus-tests` | same names | all built |
| `--config=release` | `--release` | the release daemon runs and answers; two clean builds are identical |
| `bazel test //...`, single tests | `./dome test`, `./dome test //daemon:daemon-tests` | all 52 pass |
| `bazel install PIECE` | `./dome install PIECE` | daemon, shell, lupa, dome-app, malta and oculus into a private `PREFIX`; fsd, seat, greeter need root and were not run |
| `bazel run lint`, `dead-code`, `icons`, `doctor` | `./dome lint`, `./dome run ...` | exit code 0 |
| `bazel run plugin`, `link`, `blame`, `bench`, `desktop-gate`, `vm` | `./dome run ...` | same scripts; only their build call differs; not run, they change the live session or need it |
| `bazel sim dome` | `./dome sim dome` | drew the calendar to a picture |
| `target/bin/...` | same paths | services, VM scenarios, `vm/shell` and the daemon read them unchanged |
| macOS app and agent | `./dome build dome-app`, `./dome test //app/... //agent/...` | on a Mac: the signature is valid, all 26 tests pass; the window itself was not opened |

What differs: with Buck2, a debug shell started outside the repo root does not reload `theme.toml` while running, because results shared between worktrees cannot hold a worktree's path.

### Scripts

| Script | Decision |
|---|---|
| `install`, `sim`, `bench`, `blame`, `plugin`, `lint`, `desktop_check` | kept; side effects stay explicit, they ask `common.py` for a build |
| `doctor` | kept; looks for the builder in use |
| `check_plugins`, `hypr_check`, `icons_test`, `oculus_ui_test`, `desktop_gate_test` | kept; run as cached-input tests |
| `dead_code`, `icons`, `link`, `lupa_cursors`, `vm` | kept; under a second each or wrappers around system tools |
| `tools/bazel`, `repos.bzl`, `system.bzl`, `zig_build.bzl`, `rules_rs.patch` | only for Bazel; removed with it |
| cache check | new, in Zig (`cache_verify.zig`): 49,174 files in 9.5 s |

## Results

Measured on Linux on 2026-12-29: 4 cores, 8 threads, 16 GB RAM, five alternating runs each, medians. Result caches were empty for a cold build; downloads were kept. "Full" is the daemon, the shell and Lupa. "Small" is the daemon and the agent client.

| Work | Agents | Bazel | Buck2 | Change |
|---|---:|---:|---:|---:|
| full cold build | 1 | 258.8 s | 186.9 s | -28 % |
| small cold build | 1 | 81.6 s | 13.9 s | -83 % |
| same small cold build at once | 2 | 113.8 s | 14.5 s | -87 % |
| new worktree, warm cache | 1 | 19.6 s | 3.1 s | -84 % |
| nothing changed | 1 | 0.55 s | 0.10 s | -82 % |
| edit a shared Zig file | 1 | 14.5 s | 4.2 s | -71 % |
| edit the daemon's `main.zig` | 1 | 1.7 s | 4.0 s | +140 % |
| edit the shell | 1 | 6.4 s | 2.5 s | -61 % |
| edit the kit | 1 | 7.2 s | 4.5 s | -38 % |
| edit the agent client | 1 | 0.62 s | 0.65 s | +4 % |
| edit a C file | 1 | 0.91 s | 1.07 s | +18 % |
| edit a C header | 1 | 1.8 s | 0.41 s | -77 % |
| edit a generated file's source | 1 | 0.40 s | 0.51 s | +28 % |
| first build after a restart | 1 | 20.0 s | 10.0 s | -50 % |
| peak RAM, full cold build | 1 | 7.2 GB | 3.5 GB | -51 % |
| peak RAM, small cold build | 2 | 9.7 GB | 2.5 GB | -74 % |
| RAM while idle | 1 | 2.2 GB | 1.0 GB | -55 % |
| CPU time, full cold build | 1 | 1,711 s | 1,032 s | -40 % |

The memory veto of the scheduler was off by mistake during these runs; it is on now.

Repeat them with `python3 tools/build_bench.py --bazel BAZEL_CHECKOUT --buck2 BUCK2_CHECKOUT`, then `--table`. The raw rows are in `~/dome-bench/raw/final-2026-12-29.jsonl` on that computer.

On a Mac the Dome app takes about as long from cold with either (97 to 101 s and 94 to 99 s, two or three runs), a new worktree 2.2 to 2.5 s against 6.8 s, and an app edit 1.6 s against 2.9 s. The first edit in a new worktree takes 11 to 12 s, because that is when the compiled libraries are fetched.

### Still open

- 4, 6 and 8 agents at once are not measured against Bazel yet.
- An edit of `main.zig` is slower, because Bazel keeps a Zig compiler with its state in memory.
- `oculus_ui_test` plays video in real time and can fail while the computer is overloaded; run it alone then.
- `link`, `blame`, `bench`, `plugin`, `desktop-gate`, `vm` and the installs that need root were not run through `./dome`.
- The checks of pull requests still run with Bazel.

### Decision

Keep both. Bazel stays the default until the open runs with several agents are done, then the checks move to `./dome` and the Bazel files go in a commit of their own.

### Going back

Nothing needs undoing to use Bazel: build with `bazel` in a worktree Buck2 has not used. To stop everything of Buck2 run `./dome daemon stop`; `./dome cache clean` removes its results and `~/.cache/dome/buck2` holds the rest. When the Bazel files are removed later, revert that one commit to get them back.
