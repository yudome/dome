# Dome

Dome builds with Buck2 through Nix. Install Nix with flakes enabled, clone the repository, then run:

```sh
nix run .#build
nix run .#test
```

No Pacman, APT, or Homebrew build dependencies are needed. Nix supplies Buck2, NativeLink, Rust, Zig, Python and the native headers and libraries from `flake.lock`. The host only provides declared integration points such as the kernel, GPU drivers, systemd/PAM, KVM and the Apple SDK.

## Nix

Native NixOS editions and modules live in `nix/`. The launcher has a Features page that reads the catalog through the daemon, lets you toggle switches, and applies them with polkit authorization. Configuration paths, maintenance and rollback commands are in [docs/nixos.md](docs/nixos.md) and [docs/maintenance.md](docs/maintenance.md).

Install Nix with flakes and `nix-command` enabled, for example with Determinate Nix:

```sh
curl --proto '=https' --tlsv1.2 -sSf -L https://install.determinate.systems/nix | sh -s -- install
```

or the upstream installer:

```sh
sh <(curl -L https://nixos.org/nix/install) --daemon
```

Each command has a named app. `nix run . -- ...` uses the same dispatcher as `nix run .#build -- ...` and forwards unknown commands to Buck2.

```sh
nix run .#build -- daemon --release
nix run .#test -- --affected
nix run .#lint
nix run .#run -- vm -- list
nix run .#cache -- gc
nix run .#buck2 -- uquery //...
nix run .#help
```

`nix develop` opens a shell with the same pinned tools and environment for debugging and editors. `nix build` produces isolated packages (`daemon`, `shell`, `lupa`, `oculus`, `malta`, `dome-app`, `dome` on Linux; `shell`, `lupa`, `dome-app` on macOS); the default package is the Linux bundle or the macOS app bundle. Those packages run Buck2 in a private writable directory inside the Nix sandbox, with pinned source archives, and do not use the shared interactive daemon or NativeLink service.

Interactive builds run on the live checkout, including uncommitted and new files, and keep the shared Buck2 daemon and NativeLink action cache in `~/.cache/dome/buck2`. See [docs/build.md](docs/build.md) for commands, cache behavior, multi-worktree builds and troubleshooting. Remote execution is not supported.
