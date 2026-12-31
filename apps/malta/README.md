# malta

One friendly command for packages, apps and addons on Dome. `mt` (or `malta`)
keeps what you want in a small JSON manifest and lets Nix build it. It is not a
package manager of its own: packages come from the nixpkgs your machine pins,
apps from Flathub.

```sh
mt search image editor      # nixpkgs and Flathub together; tick to install
mt info ripgrep
mt install ripgrep          # a nixpkgs package, for your user, no root
mt install org.gimp.GIMP    # a Flathub app, for the system, asks for sudo
mt install --system htop    # a nixpkgs package for the whole machine
mt uninstall ripgrep        # remove and rm do the same; no name = pick from a list
mt list                     # what malta installed, where, and what is pending
mt tui                      # tabs: Installed, Search

mt update                   # rebuild your packages on the current nixpkgs
mt update --system          # move the machine's flake to the newest inputs, build, switch
mt update --system --check  # only look

mt addon list               # optional parts of Dome
mt addon add gaming

mt config                   # the manifests and where they are
mt plan                     # build the system, show every change, activate nothing
mt try PLAN                 # start it in a throwaway guest
mt apply PLAN               # activate exactly that plan, or refuse if anything changed
mt apply                    # apply a manifest you edited by hand (--system for the machine)
mt generations              # earlier versions, --system for the machine
mt rollback                 # go back one generation, --system for the machine
```

Options: `-y` (don't ask), `--polkit` (pkexec for the system step), `--stage` (write the desired manifest without building; apply later with `mt apply`), `--dry-run` (show the change, do nothing), `--json`
(lists, search, info, config, generations), `-v`, `-q`. `search --nix` and
`--flatpak` pick one source. `nixpkgs/NAME` and `flathub/ID` name it when a name
could be both. A pipe, `--plain`, `-y` or `MALTA_NO_TUI=1` give plain text.

## The manifest

```json
{
  "version": 1,
  "packages": ["ripgrep", "nerd-fonts.meslo-lg"],
  "flatpaks": ["org.gimp.GIMP"],
  "features": {"features.gaming": true, "features.gaming.steam": true}
}
```

`features` keys, types, choices, `requires` and `blocked` come from
`/etc/dome/malta/catalog.json`, written by the Dome NixOS module. It is the only
feature registry; Malta keeps no list of its own. A feature that needs another
turns it on too, and turning off a feature another enabled feature needs is
refused. `mt addon` maps to the `features.gaming` subtree.

| Scope | Manifest | Applied by |
|---|---|---|
| user: packages | `~/.config/malta/manifest.json` | `nix build` into the profile `~/.local/state/malta/profile` |
| system: apps, addons, `--system` packages | `malta.json` in the machine's flake (`/etc/nixos`) | `nixos-rebuild` |

Names are checked as data and never become Nix code. A manifest with an unknown
key or a newer version is refused and left as it is.

Every change takes a lock, builds a candidate first, and only then replaces the
manifest and switches. A build that fails or is killed changes nothing; a switch
that fails puts the manifest back. If the power goes between the two steps,
`mt list` shows the change as pending and `mt apply` finishes it.

The system scope runs one root step, `sudo mt system-apply`. It takes a typed
request on stdin (apply this manifest, update, or roll back), checks it again,
and accepts no command, path or flag. It builds a copy of the flake without
`.git`, so an untracked `malta.json` works, and so do changes you haven't
committed. A flake with inputs relative to its own folder (`path:../x`) doesn't.
Track `malta.json` if you also run `nixos-rebuild` yourself.

A plan is one saved request in `~/.local/state/malta/plan`, named by its SHA-256;
the built system is kept from garbage collection until you apply it or make
another plan. The root step rebuilds and compares store paths, so any change to
the flake, its lock or the active system makes the plan stale.

Rollback takes the manifest back with the profile, and on the system scope
`flake.lock` too, when that generation carries one. Flathub apps aren't in Nix generations: rolling back
changes which apps are wanted, not their version or their data. Unfree packages
in the user scope need `NIXPKGS_ALLOW_UNFREE=1`.

## Features and preview

`mt preview` builds the desired system as a disposable guest image with software
graphics and starts it with `yudae vm create <name> --from <image>`. It checks
the candidate configuration, not real hardware or your user packages, and
leaves the guest running until `yudae vm destroy <name>`.

`mt feature list --json` gives `key`, `title`, `description`, `type`, `values`,
`default`, `value` (active), `wanted` (desired), `pending`, `requires`,
`restart`, `blocked` and `overridden`. Features are system-wide: they edit the
machine manifest. A manual Nix setting in the machine configuration wins over
the manifest and shows as `overridden` instead of being overwritten.

## Temporary environments

```sh
mt temp install dev nodejs   # made on first use
mt temp run dev node app.js  # same folder, exact exit code
mt temp shell dev
mt temp list | env dev | rm dev
```

Each one is a manifest and a Nix profile under `~/.local/state/malta/temp/NAME`.
It goes away after 24 hours without use (`MALTA_TEMP_TTL_HOURS`, 0 turns that
off) and at the next boot.

This is **not a sandbox**. It only puts programs on `PATH`; they run as you and
can read and change all your files. Run code you don't trust in a Dome VM
(`yudae vm create`).

## Search

`mt search` covers nixpkgs packages, Flathub apps, Dome features and NixOS
options (`--nix`, `--flatpak`, `--features`, `--options` pick one). Package rows
carry license and `unfree`/`broken`/`insecure` flags; unfree packages explain
`dome.unfree`. The package list is evaluated once per nixpkgs by
`/etc/dome/malta/index.nix` and cached in `~/.cache/malta`; the NixOS option list
is built once by `/etc/dome/malta/options.nix` and cached the same way; Flathub
comes from `flatpak search` once a day. The version in `mt list` is the one in
the current nixpkgs.

## Code

`src/core/manifest.zig` (format and checks), `core/catalog.zig` (the generated catalog), `apply.zig` (user scope),
`system.zig` (root step), `index.zig` (search), `src/cli` (commands), `src/tui`.
Malta reads `env.nix`, `nixpkgs`, `flake` and `active.json` from
`/etc/dome/malta`, which the Dome NixOS module writes. `MALTA_ETC` and
`MALTA_SYSTEM_PROFILE` move those paths for tests; the root step ignores them.

```sh
nix run .#build -- //apps/malta:mt
nix run .#test -- //apps/malta/...   # unit tests, then tests/harness.zig
apps/malta/tests/bench.sh path/to/mt # search and list times
```

`tests/harness.zig` runs the real `mt` against a fake `nix`, `nixos-rebuild`,
`flatpak` and `sudo`. It needs a normal user, not root.
