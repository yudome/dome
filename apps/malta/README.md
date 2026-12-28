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
mt install --local ./gh_2.63.2_linux_amd64.rpm
mt install --local ./mypkg-1.0-1-x86_64.pkg.tar.zst

mt search obs studio        # repos, AUR and Flathub at once; tick to install
mt info neovim
mt list                     # what you installed, with where it came from
mt update                   # repos and Flatpak, then asks about the AUR
mt update --check           # what has updates (--with-aur includes the AUR)
mt update --with-aur        # repos, Flatpak and the AUR, no question
mt update --aur             # AUR only
mt update vim               # update just vim
mt uninstall discord        # remove and rm do the same
mt uninstall                # pick from everything you installed
mt tui                      # tabs: Updates, Installed, Search

mt repo sync                # Debian, Ubuntu and Fedora come built in; mt update syncs them too
mt install fedora/fortune-mod   # pick the repo when Arch has the same name
mt repo add ms https://packages.microsoft.com/ubuntu/24.04/prod noble main --key https://packages.microsoft.com/keys/microsoft.asc
mt install moby-engine      # from the added repo, with its whole dependency chain
mt repo list | sync | remove ms

mt temp install dev firefox    # temporary package env, created on first use
mt temp run dev firefox        # run with the caller's cwd, exact exit code
mt temp shell dev              # interactive shell in the env
mt temp run dev -- mt list     # what is installed inside the env
mt temp list                   # malta-managed temp environments and state
mt temp env dev                # paths, image and state of one environment
mt temp base                   # cached base image, source and recipe hash
mt temp base --refresh         # pull the source and rebuild the base for new envs
mt temp base --prune           # remove cached bases no environment uses
mt temp rm dev                 # remove container, home and metadata
```

### Temporary environments

`mt temp install NAME <pkg...>` creates a named rootless Podman container
when needed and runs malta inside it with private state, cache and config
directories. `mt temp run NAME <cmd...>` starts the container if stopped, runs
the command with the caller's working directory and exit code, and passes the
desktop session environment so Wayland and X11 apps, audio and D-Bus work
without a GUI flag. `mt temp shell NAME` is for interactive use only. `mt temp
list` shows malta-managed containers and their Podman state, `mt temp env NAME`
shows paths and image metadata, and `mt temp rm NAME` removes the container,
home and metadata. `mt temp base` shows the cached base image and its recipe
hash; `mt temp base --refresh` pulls the source image again and rebuilds the
base for new environments, leaving existing environments unchanged; `mt temp
base --prune` removes cached base images no environment uses. Idle
environments expire after 24 hours (`temp_ttl_hours` in settings or
`MALTA_TEMP_TTL_HOURS`; 0 disables expiry) and environments record the boot ID
so leftovers from a previous boot are cleared.

These containers are **not a sandbox**. Rootless Podman maps container root
to your user, so package installs cannot change host `/usr`, `/etc`, pacman
databases or systemd state. The container still sees your home at its original
path, host root at `/run/host`, `/sys`, `/tmp`, GPU/audio/FUSE device nodes, the host
network/PID/IPC namespaces and the shared host kernel, and runs privileged
inside the rootless user namespace. A custom container home does not hide the
original home. Package scripts can read and modify any file your user can
access. Temporary package isolation means package files and package-manager
state are isolated, not that running a package is safe from user-level
actions. Temp packages are not added to host `mt list` or host `origins.tsv`;
use `mt temp run NAME -- mt list` to inspect them. Host pacman cache files are
reused read-only where possible and new downloads stay in the environment's
private cache. Flatpak stays container-local: install the `flatpak` package
with `mt temp install NAME flatpak`, then install or run Flatpak apps inside
the same environment.

One-time host prerequisites, installed as root:
`podman`, `crun`, `shadow`, `fuse-overlayfs`, and a 65536-ID
`subuid`/`subgid` range for your user. `mt temp` never runs `sudo` on the host
and reports the exact missing prerequisite instead. The first use prepares and
caches a malta base image tagged `localhost/malta-temp-base:<recipe-hash>` from
`quay.io/toolbx/arch-toolbox:latest` (override the source with
`MALTA_TEMP_IMAGE`); the tag is the content hash of the base recipe (source,
packages, host user and IDs), so changing any of those builds a fresh cached
image automatically instead of reusing a stale one. The recipe adds the
container user, passwordless sudo, base-devel, git, Mesa, Vulkan and FUSE
drivers once, then every environment starts directly with `podman create`/`start`
without an init system or per-environment bootstrap. The resolved base image ID,
source and recipe hash are recorded in the environment metadata. Hosts with an
NVIDIA driver get host NVIDIA libraries, tools and configs linked into the
container automatically when `/dev/nvidiactl` exists. The container mounts the
running `mt` binary read-only and is not a nested-container host. Installed
desktop entries (including private env, AppImage and Flatpak exports) are
exported to `$XDG_DATA_HOME/applications/malta-temp-NAME-*.desktop` with `Exec=`
pointing at `mt temp run`, and their icons are extracted under
`$XDG_DATA_HOME/malta/icons`; both are removed with the environment. Containers
are not removed by logout; use `mt temp rm` or let the TTL clear them.

Container plumbing — Podman create/exec, session environment discovery, device
and NVIDIA mounts, and content-hashed prepared images — lives in
`src/core/container.zig` for reuse by other malta features.

In a terminal, `search` and `uninstall` open a full-screen menu: arrow keys or
j/k to move, space to tick, `a` for all, enter to go, q to cancel. `mt update`
syncs the repo lists, shows one final list of what will change, updates repos
and Flatpak, then asks once whether to rebuild AUR packages (`--with-aur`
answers yes up front; `--repo`, `--flatpak` and `--aur` pick sources, so `--aur`
alone is AUR only).
AUR builds, repo installs, removals and updates show a progress screen with a
bar and the live log. `mt tui` (also `mt menu`) has three tabs, switched with tab, 1-3 or
h/l: Updates (tick and update), Installed (tick and remove) and Search (repos,
AUR and Flathub, tick and install). `/` opens the search bar, which filters the
list in Updates and Installed. The layout fits the window and follows resizes. `-y`, `--dry-run`,
`search --plain`, `MALTA_NO_TUI=1` or a pipe give plain text instead.

You don't have to say where something lives: malta looks in the repos first,
then Flathub for app ids like `org.gimp.GIMP`, then the AUR. Name the source
when you want to: `aur/fastfetch`, `flatpak/org.gimp.GIMP`, `fedora/fastfetch`.
The `--repo`, `--aur` and `--flatpak` flags select those sources everywhere
(`--with-aur` adds the AUR to a regular update without asking). Global flags: `-y`
(don't ask), `--dry-run` (print the commands, change nothing), `-v`, `-q`.

## Where things go

| Source   | How it's installed                                                   | Removed with      |
|----------|----------------------------------------------------------------------|-------------------|
| repo     | `pacman -S --needed`                                                 | `pacman -Rns`     |
| AUR      | snapshot → review → `makepkg` → `pacman -U` (deps marked `--asdeps`) | `pacman -Rns`     |
| Flatpak  | malta itself for per-user Flathub apps, otherwise `flatpak install flathub …` (see below) | `flatpak uninstall` |
| .deb, .rpm | converted by malta → `pacman -U` (see below)                      | `pacman -Rns`     |
| apt or dnf repo | signed index checked, package downloaded and checked, converted → `pacman -U` | `pacman -Rns` |
| AppImage | copied to `~/.local/share/malta/appimages`, linked in `~/.local/bin`, desktop entry and icon extracted from the AppImage | malta deletes the files |
| .pkg.tar.* | `pacman -U`                                                        | `pacman -Rns`     |

Everything that goes through pacman stays a normal pacman package, so pacman,
paru and yay all keep working alongside malta. malta only remembers where
non-repo packages came from, in `~/.local/state/malta/origins.tsv`.

### .deb and .rpm files

malta converts both itself, in Zig, with no debtap, dpkg or rpm. It unpacks the
package, moves files to Arch's layout (`/bin` and `/usr/sbin` → `/usr/bin`,
`/lib`, `/lib64` and `/usr/lib/x86_64-linux-gnu` → `/usr/lib`), writes a
`.PKGINFO`, and hands the package to `pacman -U`. An .rpm's payload is checked
against the SHA-256 in its header while it unpacks.

Dependencies go through one translator, not a hand-written list. It keeps a
small memory-mapped database of keys, built from what you have installed and
from Arch's own package lists: shared libraries (`so:libssl.so.3`), library
package names (`libssl3`, `libssl3t64` and `libssl.so.3` all become
`sn:libssl3`), programs
(`bin:python3`), Python, Perl and pkg-config modules, and paths. A Debian
`Depends` line and an rpm `Requires` line are both turned into those keys, and
the first key that hits names the Arch package. When Arch has nothing, the
repos you added are asked next. Dependencies with no match are left out and
named in a warning. malta also reads the package's ELF files and adds every
shared library they need, since packages often leave some out. Install scripts
become pacman install scripts, run at the same moments dpkg or rpm would run
them; ones that need an interpreter Arch can't run are skipped with a warning.
Recommends and weak dependencies are not installed, like optional dependencies
on Arch.

### apt and dnf repos

`mt repo add` takes an apt repo (url, suite, components) or a dnf repo (url)
and its signing key, shows the key's fingerprint and asks before trusting it.
Every sync checks the OpenPGP signature on `InRelease` (or `Release` with
`Release.gpg`) or `repomd.xml.asc`, refuses an apt index past its
`Valid-Until`, and checks each package list against the SHA-256 or SHA-512 in
the signed index. A dnf repo without a signed index is allowed with a notice, and then
every package's own header signature is checked with the key before install.
Each download is checked against the signed size and SHA-256 or SHA-512 before
it is converted. The package lists become one translator database per repo,
newest version per name. A sync whose signed index hasn't changed keeps the
database as is, so re-syncing Ubuntu stonking main and universe (75,074
packages) takes under a second, most of it fetching `InRelease`.

Debian (stable main), Ubuntu and Fedora come built in, with their signing keys
in the binary (`src/repos/defaults/`), and `mt update` syncs them with the rest.
Debian follows `stable`; before each update malta asks Ubuntu and Fedora which
release is current and writes `~/.config/malta/latest.tsv`, which is loaded
over the built-ins (a same-named line in `~/.config/malta/repos` still wins).
So a new Ubuntu or Fedora release is picked up by `mt update`, without
rebuilding. Turn the built-ins off in `~/.config/malta/settings`:

```
default_repos = no
```

Repos can also be listed in `~/.config/malta/repos`, one per line, with a key
file next to it or anywhere (`key=` takes a path, relative to that folder):

```
ms      apt  https://packages.microsoft.com/ubuntu/24.04/prod  noble main  key=microsoft.asc
msrpm   dnf  https://packages.microsoft.com/fedora/42/prod                key=microsoft.asc
```

A name in the repos file replaces the built-in one (say `debian` pinned to
`bookworm`), and `mt repo add` keeps its own list in `~/.local/state/malta/`.
`mt repo list` says where each repo comes from. A dependency is looked up in
its own repo first, then in repos of the same format, so a Fedora package never
pulls a .deb.

`mt install` looks in the Arch repos first, then your added repos, then the
AUR, and `repo/name` picks one repo; `aur/name` and `flatpak/id` do the same for
those sources. `mt list --fedora` (or any repo name) shows only what came from
it, and `mt uninstall` names the real origin. A repo install plans the whole chain from
the index before anything downloads: each dependency goes to Arch when Arch
has it, otherwise to its own repo, and the plan is shown before you confirm.
The packages you asked for are installed explicitly and the rest as
dependencies, so `mt uninstall` removes the chain again. A dependency that
ships files your system already has (Fedora's `ncurses-libs` next to Arch's
`ncurses`, say) leaves those files out, so pacman sees no conflict and the
missing libraries still arrive. `mt search` shows
added repos too. The OpenPGP, cleartext, apt and dnf parsers were written from
the RFCs and file formats, not from GPL code.

## Why it's fast

- **Reads pacman's databases itself.** The sync databases are streamed
  through gzip/zstd and parsed in-process once, then kept as a small index in
  `~/.cache/malta/`, one repo per thread. The index is rebuilt only when a
  database file changes (after a sync), so the usual search, info, list and
  update check never touch the 37 MB of tar data pacman re-reads on every call.
- **Repo lists sync in parallel.** `mt update` syncs Debian, Ubuntu and Fedora
  together instead of one after another.
- **No startup work.** The index file carries its own hash table, so it is
  memory-mapped and used as is: nothing is parsed or copied, and a command reads
  only the pages it needs.
- **SIMD search** scans the whole index once for the rarest-looking term and
  checks only the lines that hit.
- **Native version comparison**, written for malta and checked against pacman's
  `vercmp` on thousands of pairs, so update checks don't spawn a process per package.
- **AUR and Flathub search are local too.** The AUR's daily metadata dump and
  Flathub's appstream data are turned into the same kind of index, so a search
  never waits on the network. The AUR index refreshes itself in the background
  at most once an hour, using `If-Modified-Since` so an unchanged dump is not
  downloaded again.
- **Repo installs skip pacman's database load.** malta already knows each
  package's file name, so it hands pacman the cached file or the mirror URL with
  `pacman -U` instead of `pacman -S`, and falls back to `-S` if that fails.
- **AUR installs skip the slow AUR server.** Versions come from the local AUR
  index and PKGBUILDs from Arch's official GitHub mirror of the AUR, checked
  against the index's version (malta falls back to the AUR itself when they
  differ). Dependencies are read from `.SRCINFO`, so a reinstall of something
  already built needs no network at all.
- **AUR builds overlap everything they can:** sources download while repo
  dependencies install and while makepkg starts up, makepkg runs once per
  package, packages are built uncompressed and without debug packages, and
  finished builds are reused. Builds use one job per physical core, not every
  SMT thread; `-y` also skips makepkg tests unless `MALTA_AUR_CHECK=1`.
- Static ~1.4 MB binary, buffered output, no runtime dependencies.

## Benchmarks

`zig build bench` builds malta and times it against pacman in an
`archlinux:latest` container, on a generated database the size of a real
install (core + extra: 14,780 packages, 12 MB extra.db; 1,400 installed).
On GitHub's 2-core runner, median of 15 runs, 2026-11-26, warm page cache;
peak RAM in brackets:

| Task                        | pacman | mt, first run after a sync | mt |
|-----------------------------|-------:|------:|------:|
| search `audio codec`        | 154 ms (46 MB) | 56 ms (18 MB) | **1.6 ms** (3.9 MB) |
| search `python`             | 152 ms (46 MB) | – | **2.3 ms** (5.6 MB) |
| info one package            | 132 ms (45 MB) | 56 ms (18 MB) | **0.4 ms** (1.5 MB) |
| list explicit (`-Qe`)       |  23 ms (16 MB) | 55 ms (18 MB) | **0.6 ms** (3.4 MB) |
| list all (`-Q`)             |  10 ms (15 MB) | – | **0.8 ms** (3.5 MB) |
| pending updates (`-Qu`)     | 139 ms (46 MB) | 62 ms (18 MB) | **0.9 ms** (3.3 MB) |

Each run also checks that pacman and malta give the same counts and the same
version order, appends a line to `bench/results.jsonl`, and fails if malta's
total time drops under 80% of `bench/baseline.json`, which the first run on
each machine writes. The `bench/` folder is gitignored. `--runs=N`, `--json`
and `--md` (a markdown table with wall time, peak RAM and CPU time) work after `--`, `MALTA_BENCH_DB` picks the database folder, and
`MALTA_BENCH_NO_SPEED_GATE=1` skips only the speed gate. `--only=<text>` runs
only cases whose group or command contains it (`--only=uninstall` for a quick
loop), and `--from=<file>` renders a saved result without running anything.

The "first run" column is the one-off cost of building the index after the
databases change. One shared module (`src/core/unpack.zig`) unpacks gzip, zstd,
xz and tar for everything in malta: the sync databases, the AUR dump, Flathub's
appstream data and .deb files. It maps the file into memory and reads the tar
entries in place. With three or more cores it also splits the gzip stream across
threads, keeping one core for reading the tar. On a real Arch extra.db (9 MB)
with 4 cores that takes the first run from about 56 ms to about 30 ms, for about
34 MB peak RAM instead of 12 MB. On one or two cores it stays at about 56 ms.
When malta runs the sync itself (`mt update`) it rebuilds the index there.
`zig build bench -- --net` adds real searches, installs and uninstalls against
the real repos, the AUR and Flathub, compared with pacman, paru, yay and
flatpak. It needs internet and a privileged container, so only the GitHub
benchmark runs it. AUR installs are timed twice: once with every download cache
emptied (download + install) and once with the files already downloaded
(install only). On GitHub's runner, 2026-11-26 (searches median of 5, installs
of 3):

| Task                          | others | mt |
|-------------------------------|-------:|---:|
| search the repos `firefox`    | pacman 171 ms | **10 ms** |
| search the AUR                | paru 1.62 s, yay 1.64 s | **12 ms** |
| search Flathub                | flatpak 837 ms (312 MB) | **10 ms** (8 MB) |
| search everything             | paru 1.79 s, yay 1.82 s | **12 ms** (repos, AUR and Flathub) |

| Install                       | tool | download + install | install only |
|-------------------------------|------|-------:|-------:|
| `tree` from the repos         | pacman | 406 ms | 315 ms |
|                               | paru / yay | 607 / 731 ms | 501 / 601 ms |
|                               | **mt** | **159 ms** | **75 ms** |
| `aurutils` from the AUR       | paru / yay | 9.55 / 9.23 s | 4.00 / 5.53 s |
|                               | **mt** | **2.71 s** | **500 ms** |
| Flatseal from Flathub         | flatpak | 1.43 s | 769 ms |
|                               | **mt** | **684 ms** | **693 ms** |

On this machine, malta's native Flathub path installs Flatseal in 695 ms
(88 ms with the app already downloaded), against flatpak's 1.38 s (480 ms).

An uninstall re-installs the package with the stock tool first, then times the
removal. On this machine (CachyOS, i7-7700K, median of 3):

| Uninstall                     | tool | wall |
|-------------------------------|------|-----:|
| `tree` from the repos         | pacman / paru | 61 / 89 ms |
|                               | **mt** | **63 ms** |
| Flatseal from Flathub         | flatpak | 291 ms |
|                               | **mt** | **22 ms** |

`tests/bench-local.sh` runs the same network benchmark without Docker on an
Arch host: it builds malta and boots an Arch rootfs in a rootless user
namespace under `bench/local` (the first run downloads the bootstrap and
packages), then writes `bench/local/last.md`. It needs `unshare`, `newuidmap`,
`bsdtar` and `curl`; nothing outside the namespace runs as root.
`ONLY=uninstall tests/bench-local.sh` is the targeted version, about two
minutes including setup.

Repo downloads go through `src/core/mirrors.zig`. It reads every mirror of a
repo from pacman.conf, starts with the fastest ones it measured last time plus
one it hasn't tried, and measures each mirror while the files download. A slow
or failing mirror's files move to the fastest one, and the speeds are saved
for next time, so ranking never costs time up front. Files over 32 MiB are
fetched as ranges from up to four mirrors and joined afterwards. Meanwhile,
packages whose dependencies are already downloaded go to `pacman -U` in
batches of eight, so extracting overlaps the rest of the download.

### Flathub installs in Zig

With `MALTA_FLATPAK_USER=1`, malta installs a Flathub app itself instead of
running flatpak: it reads the remote's signed summary, checks the OpenPGP
signature with the remote's own key (`src/core/pgp.zig`), pulls the app with
ostree's static deltas or loose objects and checks every object's checksum
(`src/core/ostree.zig`), then deploys and exports it the way flatpak does
(`src/core/fpdeploy.zig`). The result is the same files in the same places, so
`flatpak list`, `run`, `update` and `uninstall` treat it as their own. On
Flathub, every file malta writes for Flatseal is identical to flatpak's; only
the order of keys inside the `deploy` file differs. Uninstalling is native too:
malta removes the deployment, exports and ref, runs the same triggers as
install, and prunes the freed objects on the next `mt update`.
Apps with extensions, several branches or arches still go to flatpak. The remote
summary is cached for five minutes and commit metadata is read from the local
repository, so repeat installs skip the network; stale or missing data is
refetched. With no locale set, malta installs without locale files, matching
flatpak under the C locale, instead of falling back.

Anything unsigned or with a bad checksum stops the install. Anything malta
can't be sure it would do exactly like flatpak goes to flatpak instead: system
installs, apps whose runtime isn't installed yet or is out of date, extensions
that would be downloaded too, more than one language, and summary data malta
doesn't know. These readers are written from the published formats and from
what flatpak writes on disk, not from flatpak's LGPL source.

On a GitHub runner with Flatseal's runtime already installed, flatpak took
about 550 ms and malta about 430 ms, most of it download time. On a local repo
in `zig build e2e-flatpak`, a small app takes 91 ms with malta and 146 ms with
flatpak.

When one command also installs from the repos or the AUR, the Flathub install
runs at the same time as those instead of after them.

## Build and test

Needs Zig 0.17.

```sh
zig build -Drelease=true                         # zig-out/bin/mt and zig-out/bin/malta
zig build -Drelease=true -Dtarget=x86_64-linux-musl   # static binary
zig build test                                   # unit tests
zig build e2e                                    # 74 end-to-end checks in an Arch container
zig build e2e-debs                               # real .deb and .rpm files (ripgrep, bat, fd, gh, jcd, libmsquic)
zig build e2e-repos                              # signed, tampered and real apt and dnf repos
zig build e2e-flatpak                            # 49 checks comparing mt and flatpak installs
zig build try                                    # an Arch container to try the menus by hand
zig build bench                                  # benchmarks (add -- --net for real installs)
```

`zig build e2e` needs Docker but no internet: it uses a local pacman repo, a
mock AUR server, and a stand-in for flatpak, all in `tests/arch/harness.zig`.
`zig build e2e-flatpak` builds a signed local Flatpak repo, installs from it
with flatpak and with malta, and checks that both wrote the same bytes, that a
tampered summary or object is refused, and that the fallback cases go to
flatpak.
`zig build e2e-debs` downloads the real .debs, installs them, runs `rg`, `bat`
and `fd --version`, checks with `ldd` that no shared library is missing and that
bat's libraries became dependencies, then uninstalls them all.
`zig build e2e-repos` builds a signed apt repo with a three-package chain,
installs and removes it, and checks that 13 tampered repos and packages are
refused: a changed package list, InRelease, Release, repomd.xml or
primary.xml, a wrong key for either kind, an expired index, text added after
the signature, a changed list on re-sync, a swapped .deb, and an .rpm with a
changed header or payload. It reads a repo from `~/.config/malta/repos`,
turns the built-in repos off and on in the settings file, then installs real
chains from Microsoft's apt and rpm repos and the built-in Ubuntu, Debian and
Fedora, checks no chain mixes distros, runs the programs and
checks with `ldd` that no library is missing. It needs internet;
`MALTA_E2E_REPOS` picks the parts and `MALTA_E2E_DOCKER_ARGS` adds docker
flags such as a proxy.

GitHub Actions runs `.github/workflows/ci.yml` (unit tests and the end-to-end
suites) on every push, and `.github/workflows/bench.yml` on every push, every
Monday and by hand, with `--net`, posting both markdown tables to the run
summary and the log.

Settings are environment variables: `MALTA_AUR_URL`, `MALTA_FLATPAK_REMOTE`
(default `flathub`), `MALTA_FLATPAK_USER=1` (per-user installs),
`MALTA_NO_FLATPAK=1`, `MALTA_NO_TUI=1`, `MALTA_SUDO` (default `sudo`),
`MALTA_DBPATH`, `MALTA_PACMAN_CONF`, `MALTA_BUILD_JOBS`, `MALTA_AUR_CHECK=1`,
`NO_COLOR`.

## Credits

The menus and progress screen use
[libvaxis](https://github.com/rockorager/libvaxis) and
[uucode](https://github.com/jacobsandlund/uucode), both MIT, which Zig fetches
at build time and compiles in; they aren't copied into this repo.

MIT licensed, see [LICENSE](LICENSE).
