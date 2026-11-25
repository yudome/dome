# malta

One fast, friendly command for installing software on Arch Linux, whatever it
comes from: the pacman repos, the AUR, Flathub, or a file you downloaded.
The command is `mt`; `malta` works too.

```sh
mt install firefox          # from the repos
mt install paru-bin         # from the AUR (shows the PKGBUILD first)
mt install org.gimp.GIMP    # from Flathub
mt install --local ./LM_Studio-0.3.5-x86_64.AppImage
mt install --local ./discord-0.0.70.deb      # turned into a pacman package
mt install --local ./mypkg-1.0-1-x86_64.pkg.tar.zst

mt search obs studio        # repos, AUR and Flathub at once; tick to install
mt info neovim
mt list                     # what you installed, with where it came from
mt update                   # pick what to update, then pacman -Syu, AUR rebuilds, flatpak update
mt update --check           # just show what would change
mt uninstall discord        # remove and rm do the same
mt uninstall                # pick from everything you installed
```

In a terminal, `search`, `update` and `uninstall` open a full-screen menu: arrow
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
and named in a warning. malta also reads the package's ELF files and adds every
shared library they need that an Arch package provides, since .debs often leave
some out. The .deb's install scripts (which, for example, put an app on your
PATH) become pacman install scripts, run at the same moments dpkg would run them.

## Why it's fast

- **Reads pacman's databases itself.** The sync databases are streamed
  through gzip/zstd and parsed in-process once, then kept as a small index in
  `~/.cache/malta/`, one repo per thread. The index is rebuilt only when a
  database file changes (after a sync), so the usual search, info, list and
  update check never touch the 37 MB of tar data pacman re-reads on every call.
- **No startup work.** The index file carries its own hash table, so it is
  memory-mapped and used as is: nothing is parsed or copied, and a command reads
  only the pages it needs.
- **SIMD search** scans the whole index once for the rarest-looking term and
  checks only the lines that hit.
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
Median of 9 runs, 2026-11-25, warm page cache; peak RAM in brackets:

| Task                        | pacman | mt, first run after a sync | mt |
|-----------------------------|-------:|------:|------:|
| search `audio codec`        | 301 ms (45 MB) | 196 ms (6.2 MB) | **2.2 ms** (3.1 MB) |
| search `python`             | 299 ms (45 MB) | – | **3.2 ms** (4.8 MB) |
| info one package            | 278 ms (44 MB) | 193 ms (5.8 MB) | **0.4 ms** (1.4 MB) |
| list explicit (`-Qe`)       |  31 ms (14 MB) | 192 ms (5.8 MB) | **1.3 ms** (2.7 MB) |
| list all (`-Q`)             |  18 ms (14 MB) | – | **1.2 ms** (2.8 MB) |
| pending updates (`-Qu`)     | 278 ms (45 MB) | 189 ms (5.8 MB) | **1.0 ms** (2.5 MB) |

Each run also checks that pacman and malta give the same counts and the same
version order, appends a line to `bench/results.jsonl`, and fails if malta's
total time drops under 80% of `bench/baseline.json`, which the first run on
each machine writes. The `bench/` folder is gitignored. `--runs=N`, `--json`
and `--md` (a markdown table with wall time, peak RAM and CPU time) work after `--`, `MALTA_BENCH_DB` picks the database folder, and
`MALTA_BENCH_NO_SPEED_GATE=1` skips only the speed gate.

The "first run" column is the one-off cost of building the index after the
databases change, which is about the time it takes just to gunzip extra.db.
When malta runs the sync itself (`mt update`) it rebuilds the index there.
`zig build bench -- --net` adds real searches and installs against the real
repos, the AUR and Flathub, compared with pacman, paru, yay and flatpak. It needs
internet and a privileged container, so only the GitHub benchmark runs it. AUR
installs start from an empty build cache every time. On GitHub's runner,
2026-11-25 (searches median of 5, installs of 3):

| Task                          | others | mt |
|-------------------------------|-------:|---:|
| search the repos `firefox`    | pacman 206 ms | **13 ms** |
| search the AUR                | paru 1.70 s, yay 1.54 s | **1.50 s** |
| search Flathub                | flatpak 977 ms | 991 ms |
| search everything             | paru 1.81 s, yay 1.72 s | **1.59 s** (repos, AUR and Flathub) |
| install `tree` from the repos | pacman 393 ms, paru 641 ms, yay 727 ms | **388 ms** |
| install `aurutils` from the AUR | paru 9.0 s, yay 8.6 s | **6.6 s** |
| install Flatseal from Flathub | flatpak 474 ms | **447 ms** |

AUR searches are mostly waiting on the AUR. Flathub searches and installs are
flatpak's own work, so mt matches it there.

## Build and test

Needs Zig 0.17.

```sh
zig build -Drelease=true                         # zig-out/bin/mt and zig-out/bin/malta
zig build -Drelease=true -Dtarget=x86_64-linux-musl   # static binary
zig build test                                   # unit tests
zig build e2e                                    # 69 end-to-end checks in an Arch container
zig build e2e-debs                               # real .deb files from GitHub (ripgrep, bat, fd)
zig build try                                    # an Arch container to try the menus by hand
zig build bench                                  # benchmarks (add -- --net for real installs)
```

`zig build e2e` needs Docker but no internet: it uses a local pacman repo, a
mock AUR server, and a stand-in for flatpak, all in `tests/arch/harness.zig`.
`zig build e2e-debs` downloads the real .debs, installs them, runs `rg`, `bat`
and `fd --version`, checks with `ldd` that no shared library is missing and that
bat's libraries became dependencies, then uninstalls them all.

GitHub Actions runs `.github/workflows/ci.yml` (unit tests and both end-to-end
suites) on every push, and `.github/workflows/bench.yml` on every push, every
Monday and by hand, with `--net`, posting both markdown tables to the run
summary and the log.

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
