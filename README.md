# malta

One fast, friendly command for installing software on Arch Linux, whatever it
comes from: the pacman repos, the AUR, Flathub, or a file you downloaded.

```sh
malta install firefox            # from the repos
malta install paru-bin           # from the AUR (shows the PKGBUILD first)
malta install org.gimp.GIMP      # from Flathub
malta install --local ./LM_Studio-0.3.5-x86_64.AppImage
malta install --local ./discord-0.0.70.deb        # turned into a pacman package
malta install --local ./mypkg-1.0-1-x86_64.pkg.tar.zst

malta search obs studio          # repos, AUR and Flathub at once; tick to install
malta info neovim
malta list                       # what you installed, with where it came from
malta update                     # pick what to update, then pacman -Syu, AUR rebuilds, flatpak update
malta update --check             # just show what would change
malta remove discord
malta remove                     # pick from everything you installed
```

In a terminal, `search`, `update` and `remove` open a full-screen menu: arrow
keys or j/k to move, space to tick, `a` for all, enter to go, q to cancel. AUR
builds show a progress screen with a bar and the build log. `-y`, `--dry-run`,
`search --plain`, `MALTA_NO_TUI=1` or a pipe give plain text instead.

You don't have to say where something lives: malta looks in the repos first,
then Flathub for app ids like `org.gimp.GIMP`, then the AUR. Force a source
with `--repo`, `--aur` or `--flatpak`. Global flags: `-y` (don't ask),
`--dry-run` (print the commands, change nothing), `-v`, `-q`.

## Where things go

| Source   | How it's installed                                                   | Removed with      |
|----------|----------------------------------------------------------------------|-------------------|
| repo     | `pacman -S --needed`                                                 | `pacman -Rns`     |
| AUR      | snapshot → review → `makepkg` → `pacman -U` (deps marked `--asdeps`) | `pacman -Rns`     |
| Flatpak  | `flatpak install flathub …`                                          | `flatpak uninstall` |
| .deb     | converted by malta → `pacman -U` (see below)                        | `pacman -Rns`     |
| AppImage | copied to `~/.local/share/malta/appimages`, linked in `~/.local/bin`, desktop entry and icon extracted from the AppImage | malta deletes the files |
| .pkg.tar.* | `pacman -U`                                                        | `pacman -Rns`     |

Everything that goes through pacman stays a normal pacman package, so pacman,
paru and yay all keep working alongside malta. malta only remembers where
non-repo packages came from, in `~/.local/state/malta/origins.tsv`.

### .deb files

malta converts a .deb itself, in Zig, with no debtap. It unpacks the .deb,
moves files to Arch's layout (`/bin` and `/usr/sbin` → `/usr/bin`, `/lib` and
`/lib64` → `/usr/lib`), writes a `.PKGINFO`, and hands the package to
`pacman -U`. Each Debian dependency is matched to an Arch package: a short
table for the usual renames (`libc6` → `glibc`, `libgtk-3-0` → `gtk3`, …),
then the repos and installed packages. Dependencies with no match are left out
and named in a warning. The .deb's install scripts (which, for example, put
Electron apps like Obsidian on your PATH) become pacman install scripts, run at
the same moments dpkg would run them.

## Why it's fast

- **Reads pacman's databases itself.** The sync databases are decompressed
  (gzip/zstd) and parsed in-process once, then kept as a small index in
  `~/.cache/malta/`. The index is rebuilt only when a database file changes
  (after a sync), so the usual search, info, list and update check never touch
  the 37 MB of tar data pacman re-reads on every call.
- **Native version comparison**, written for malta and checked against pacman's
  `vercmp` on thousands of pairs, so update checks don't spawn a process per package.
- **AUR:** one RPC request per dependency level (up to 100 packages each),
  all snapshots downloaded in one parallel `curl`, and finished builds reused.
- **Search runs AUR and Flathub queries in the background** while it scans
  the local index.
- Static ~1.4 MB binary, buffered output, no runtime dependencies.

## Benchmarks

`zig build bench` builds malta and times it against pacman in an
`archlinux:latest` container, on a generated database the size of a real
install (core + extra: 14,780 packages, 12 MB extra.db; 1,400 installed).
Median of 15 runs, 2026-11-25, warm page cache:

| Task                        | pacman | malta, first run after a sync | malta |
|-----------------------------|-------:|------:|------:|
| search `audio codec`        | 242 ms | 181 ms | **11.2 ms** |
| search `python`             | 246 ms | – | **11.5 ms** |
| info one package            | 237 ms | 181 ms | **6.8 ms** |
| list explicit (`-Qe`)       |  25 ms | 183 ms | **8.2 ms** |
| list all (`-Q`)             |  17 ms | – | **8.6 ms** |
| pending updates (`-Qu`)     | 233 ms | 189 ms | **6.9 ms** |

Each run also checks that pacman and malta give the same counts and the same
version order, appends a line to `bench/results.jsonl`, and fails if malta's
total time drops under 80% of `bench/baseline.json`, which the first run on
each machine writes. The `bench/` folder is gitignored. `--runs=N` and `--json`
work after `--`, `MALTA_BENCH_DB` picks the database folder, and
`MALTA_BENCH_NO_SPEED_GATE=1` skips only the speed gate.

The "first run" column is the one-off cost of building the index after the
databases change, which is about the time it takes just to gunzip extra.db.
When malta runs the sync itself (`malta update`) it rebuilds the index there.
AUR and Flathub results depend on the network, so they're not in the table.
To compare with paru or yay on your own machine:

```sh
hyperfine -w3 'malta search --repo python' 'pacman -Ss python' 'paru -Ss python' 'yay -Ss python'
```

## Build and test

Needs Zig 0.17.

```sh
zig build -Drelease=true                         # zig-out/bin/malta
zig build -Drelease=true -Dtarget=x86_64-linux-musl   # static binary
zig build test                                   # unit tests
zig build e2e                                    # 68 end-to-end checks in an Arch container
zig build e2e-debs                               # real .deb files from GitHub (ripgrep, bat, fd, Obsidian)
zig build try                                    # an Arch container to try the menus by hand
zig build bench                                  # benchmarks
```

The end-to-end tests need Docker but no internet: they use a local pacman
repo, a mock AUR server, and a stand-in for flatpak, all in
`tests/arch/harness.zig`. GitHub Actions (`.github/workflows/ci.yml`) runs the
unit tests, both end-to-end suites and the benchmark on every push, with the
benchmark table in the run summary.

Settings are environment variables: `MALTA_AUR_URL`, `MALTA_FLATPAK_REMOTE`
(default `flathub`), `MALTA_FLATPAK_USER=1` (per-user installs),
`MALTA_NO_FLATPAK=1`, `MALTA_NO_TUI=1`, `MALTA_SUDO` (default `sudo`),
`MALTA_DBPATH`, `MALTA_PACMAN_CONF`, `NO_COLOR`.

## Credits

The menus and progress screen use
[libvaxis](https://github.com/rockorager/libvaxis) and
[uucode](https://github.com/jacobsandlund/uucode), both MIT, which Zig fetches
at build time and compiles in; they aren't copied into this repo.

MIT licensed, see [LICENSE](LICENSE).
