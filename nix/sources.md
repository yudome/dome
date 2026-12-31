# NixOS sources

What the NixOS migration borrows, from where, and under which licence. Nothing
here is a flake input of someone else's configuration; purpose-built upstream
Nix modules stay pinned inputs in `flake.nix` (`home-manager`, `disko`,
`nix-flatpak`, `nix-index-database`, `nix-gaming`, `nixos-hardware`,
`nix-cachyos-kernel`).

## Pinned upstream inputs

| Input | Used for |
|---|---|
| `nixpkgs` (`08188e72276848880a783b2a36619fe3766f3173`) | Packages, options, NixOS modules, image builders |
| `nix-cachyos-kernel` | CachyOS LTO kernels and their signed cache key |
| `home-manager` | User config links and seeded settings (`nix/modules/home.nix`) |
| `disko` | Installer disk layout (`nix/images/disk.nix`) |
| `nix-flatpak` | Declarative Flathub apps from the manifest (`nix/modules/malta.nix`) |
| `nix-index-database` | `comma` command-not-found |
| `nix-gaming` | PipeWire low-latency module for the gaming addon |
| `nixos-hardware` | Intel CPU and PC-SSD profiles for the `pc` machine |

## Adapted source implementations

| Reference | Revision | Licence | Original | Local | What changed | Tests |
|---|---|---|---|---|---|---|
| https://github.com/olafkfreund/nixarchy | `9a9405366c355fb8350705b4b4b9393c179dbf79` | MIT | `modules/pkg-index.nix` | `apps/malta/src/core/index.zig` | Index generated once per pinned nixpkgs with `nix search --json` and cached as TSV keyed by the nixpkgs store path; no Nix evaluation per keypress; rows carry name, version and description | `nix run .#test -- //apps/malta/...`, `apps/malta/tests/bench.sh` |
| same | same | MIT | `data/apps.nix`, `modules/apps.nix`, `tests/apply-staging.nix`, `tests/apply-imports.nix` | `apps/malta/src/core/{manifest,apply,system,files}.zig`, `nix/malta/{env,resolve}.nix` | Typed JSON manifest instead of repeated Nix text edits or Git staging; packages resolved by attribute path with validation; lock, build-first, atomic rename and restore on failure | `tests/harness.zig`, `eval-manifest`, `refuse-manifest-*` |
| same | same | MIT | `modules/preview.nix`, `pkgs/omarchy/nix-bin/nixarchy-preview` | not copied; `nix/templates/`, `vm/images` | Idea only: template guests are NixOS modules and `vm/images` accepts an absolute image folder; a `mt preview` command that boots a candidate system is not implemented yet | `eval-*-guest` |
| same | same | MIT | `installer/install.sh`, `installer/disk-config.nix`, `installer/vm-preflight.sh` | `tools/dome-install.sh`, `nix/images/{installer,disk}.nix` | Two editions only; explicit `/dev/disk/by-id|path` whole-disk check, mounted-disk refusal, typed name check, Disko GPT/ESP/btrfs layout, no Nixarchy service or branding | `eval-installer`, flake evaluation |
| same | same | MIT | `modules/microvm/{guest,work-mounts,dev-twin}.nix`, `data/microvm-templates.nix` | `nix/templates/{shell,coding,project,testdesk}.nix`, `nix/images/micro.nix`, `nix/modules/guest.nix` | Real NixOS modules composed into bootable kexec/direct-kernel guests with shared store image; per-instance runtime state stays outside the store | `eval-*-guest`, guest boot |
| https://github.com/braiins/llm-jail | `49e4c926f6c8e599541b2719abf5af2ade5e93f0` | MIT | `guests/common.nix`, `lib/mkRunner.nix`, `guests/{codex,claude,opencode,pi,shell}.nix` | `nix/templates/`, `nix/features/default.nix` | Harness packages selected from pinned nixpkgs; minimal tmpfs/read-only guest store; Dome daemon remains the single VM control plane; no host store or daemon socket shared | `eval-shell-guest`, `eval-coding-guest`, `eval-project-guest` |
| same | same | MIT | `guests/common.nix` network filter, mount masking | `vm/net`, `daemon/src/providers/vms/access.zig` | Per-VM `--net open|off|domains` enforced in the pasta namespace outside the guest; `--share host[:ro|:rw][=/guest]` mounts with per-share virtiofsd sidecars and `--no-repo` leaves out the live checkout share | `access.zig`/`qemu.zig` tests, guest boot checks |
| https://github.com/illustris/cogbox | `6f1ed42439129f5874a1730785def92df9b13028` | MIT | `docs/network-filtering.md`, `docs/authproxy.md`, `cogbox-enforce.sh`, `cogbox-launch.sh` | `vm/net`, `daemon/src/providers/vms/access.zig`, `daemon/src/providers/vms/qemu.zig` | Small per-guest network policy: offline (no NIC), open (internet, no host/LAN/private ranges), or domain allowlist with dnsmasq and an nftables set; no MITM proxy or credential interception | `access.zig` tests, guest boot |
| https://github.com/numtide/llm-agents.nix | `b59b2c202e20c5a00e6f9a742882567349491fec` | MIT | `packages/{codex,opencode,claude-code}/package.nix`, `overlays/shared-nixpkgs.nix` | `nix/features/default.nix` | Packages come from the pinned nixpkgs; no copied derivations and no separate download/update scripts; independent opt-in switches | `eval-agent`, catalog checks |
| https://github.com/OmerFarukOruc/nixos-config | `9e566ae9860e7b6a70c136e4cf631a9bb4d110dc` | MIT | `nixosModules/kernel.nix`, `machines/selectors.nix`, `nixosModules/lavd-scheduler.nix`, `nixosModules/gaming.nix` | `nix/modules/performance.nix`, `nix/hardware/kaby-lake-rtx3070.nix`, `nix/features/gaming.nix` | CachyOS kernel overlay selected per hardware level with stock fallback; scheduler choice is measured and no FIFO/realtime policy copied; gaming parts are independent switches off by default | `eval-pc`, `eval-gaming`, `editions` |
| https://github.com/keenanweaver/nix-config | `34b778bc86daf87eecdcc06e23ccb4d4a4c0cbd4` | MIT | `modules/profiles/gaming/{scx,ntsync,controllers,cachyos,proton}.nix`, `modules/system/disko.nix` | `nix/modules/performance.nix`, `nix/features/gaming.nix`, `nix/images/disk.nix` | Reviewed settings only; split-lock mitigation, TCP timeout and zram choices not copied; declarative Proton packages, NTSYNC module, udev controller rules; generic GPT/btrfs layout without any host identifiers | `eval-gaming`, `editions` |

## Studied, not copied

These had no root licence at the inspected revision, so only their ideas were
used and no code was taken:

- https://github.com/FintanH/fintos (`3bf1003e2e05a5582c927fa17dbb1a173e784403`): parameterized guests, scoped skills, host-local model service.
- https://github.com/vaporif/nix (`2ddda3b55164bd5dea2cc801b17df739fb0a55da`): explicit Bubblewrap mounts and private runtime directories; Dome's existing sandbox was narrowed instead.

## Licence texts

MIT notices for the adapted works are in `third-party/NIXOS-NOTICES.md`.
