# Dome on NixOS

Two editions share one module set: **Dome** (human desktop) and **Dome Agent**
(headless by default, desktop optional). There is no hidden advanced mode or
power-user-only feature list; every compatible feature appears in the generated
catalog and can be switched on or off.

## Configuration paths

- `nix/nixos.nix` exports `nixosModules.default`, `dome`, `agent`, `disk`,
  `kaby-lake-rtx3070`, the `nixosConfigurations` and image outputs.
- `nix/editions/{human,agent}.nix` only set defaults.
- `nix/modules/` are ordinary NixOS modules: core, desktop, performance,
  maintenance, development, virtualization, agent, guest, home-manager, hardware,
  catalog and Malta.
- `nix/features/{default,gaming}.nix` hold the optional feature switches.
- A machine configuration imports `nixosModules.default`, one edition, optional
  hardware module and `nixosModules.disk`, then sets the same native NixOS
  options any NixOS user knows, for example:

```nix
{
  imports = [ dome.nixosModules.dome dome.nixosModules.disk ];

  dome.user = "alex";
  dome.disk.device = "/dev/disk/by-id/nvme-...";
  dome.features.gaming.enable = true;
  dome.features.gaming.steam.enable = true;
  dome.maintenance.preset = "minimal";
  networking.hostName = "alex-pc";
}
```

The machine configuration and Home Manager options remain readable and
editable without Malta. Native rebuild and rollback:

```sh
sudo nixos-rebuild switch --flake .#host
sudo nixos-rebuild boot --flake .#host
sudo nixos-rebuild switch --rollback
```

## Malta and manual edits

Malta is an optional frontend (`dome.malta.enable = false` removes it; the
system still builds and maintains itself). It reads the same flake and writes
one small JSON manifest, `malta.json`, beside `flake.nix` (the system manifest)
and `~/.config/malta/manifest.json` (user packages). The NixOS/Home Manager
configuration is authoritative; Malta never rewrites `.nix` files.

Precedence, highest first:

1. Explicit Nix settings in the machine or user configuration.
2. Malta's manifest features and packages.
3. Edition and module defaults (`lib.mkDefault`).

If a manual option conflicts with the manifest, the manual setting wins and the
catalog marks the feature `overridden`; `mt feature list` shows it instead of
overwriting the edit. Packages are additive (Nix `environment.systemPackages`),
so manual packages and Malta packages coexist. `mt diff`, `mt apply`,
`mt generations` and `mt rollback` operate only on the Malta manifest and Nix
profiles; rollback restores the manifest and `flake.lock` saved with that
generation. `mt --stage` writes desired state only; `mt apply` builds it. Other
manually edited files in the flake are never touched.

The catalog at `/etc/dome/malta/catalog.json` is generated from the evaluated
module options (title, description, type, values, default, active value,
requirements, restart need, blocked reason and override state). `mt search`
covers nixpkgs packages (with license and unfree/broken/insecure flags),
Flathub apps, Dome features and NixOS options from the pinned nixpkgs; the
local `/etc/dome/malta/index.nix` and `options.nix` are generated from that
same pin and cached per nixpkgs.

## Images

`vm/images build dome|agent|shell|coding|project|testdesk` builds a NixOS guest
image from the same flake (`dome-image`, `agent-image`, template images); the
installer ISO is `.#installer-image`. `vm/images overlay <vm> <folder>` and
`yudae vm create <vm> --from <folder>` boot a candidate image folder. See
`docs/vm.md` for VM and sandbox boundaries, and `docs/maintenance.md` for
retention, cleanup and storage.

`mt preview` builds the desired system into a qcow2 guest image (stock kernel,
software graphics, candidate `malta.json`) and starts it with
`yudae vm create <name> --from <folder>`. It does not prove hardware support;
user-manifest packages are left out of the system image.

## Limits

VM network policy is `--net open|off|domain,...` and explicit `--share host[:ro|:rw][=/guest]`
mounts are documented in `docs/vm.md`. `mt preview` builds and boots a candidate
system, but does not prove bare-metal graphics or performance.
