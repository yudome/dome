# Dome on NixOS

Two editions share one module set: **Dome** (human desktop) and **Dome Agent**
(headless by default, desktop optional). Every
feature appears in the generated catalog and can be switched on or off.

## Linux deployment

NixOS owns Linux packages, system and user units, polkit, PAM, greetd and home activation. The installer targets a fresh disk. Back up CachyOS and verify the guest before selecting a physical disk. A NixOS generation rollback cannot restore an erased disk.

The desktop bundle adds the shell, Dome app, launcher and icons to the headless daemon and Lupa package. Installed services run from the Nix store. `dome.checkout` selects the configuration and plugin tree. Development guests use shared build outputs when available and a packaged fallback otherwise.

Set `dome.features.speech.enable = true;` to provision speech and models. Existing editable settings stay intact. For a previously seeded installation, set `speechModel` to `/etc/dome/speech/parakeet-ultra-Q8_0.gguf` to select the packaged model.

When reusing a home folder, inspect old links in `~/.config/systemd/user` and binaries in `~/.local/bin`. Move aside any old Dome overrides before login so the system units and packages take effect.

## Configuration paths

- `nix/nixos.nix` exports `nixosModules.default`, `dome`, `agent`, `disk`,
  `kaby-lake-rtx3070`, the `nixosConfigurations` and image outputs.
- `nix/editions/{human,agent}.nix` only set defaults.
- `nix/modules/` are ordinary NixOS modules: core, desktop, performance,
  maintenance, development, virtualization, agent, guest, home (hjem), hardware,
  catalog and Malta.
- `nix/features/{default,gaming}.nix` hold the optional feature switches.
- A machine configuration imports `nixosModules.default`, one edition, optional
  hardware module and `nixosModules.disk`, then sets the same native NixOS
  options any NixOS user knows, for example:

```nix
{
  imports = [ dome.nixosModules.default dome.nixosModules.dome dome.nixosModules.disk ];

  dome.user = "alex";
  dome.disk.device = "/dev/disk/by-id/nvme-...";
  dome.features.gaming.enable = true;
  dome.features.gaming.steam.enable = true;
  dome.maintenance.preset = "minimal";
  networking.hostName = "alex-pc";
}
```

The machine configuration and hjem options remain readable and
editable without Malta. Native rebuild and rollback:

```sh
sudo nixos-rebuild switch --flake .#host
sudo nixos-rebuild boot --flake .#host
sudo nixos-rebuild switch --rollback
```

## Files in your home folder

[Hjem](https://hjem.feel-co.org/) links Dome's config into the home folder during
the normal NixOS switch, with short oneshot units and no daemon
(`nix/modules/home.nix`).

- `linked` paths (`hypr`, `ghostty`, `foot`, `zsh`...) are links to
  `dome.checkout`. A file or folder already there moves to `NAME.before-dome`.
- `seeded` paths (Dome settings, `kdeglobals`, GTK) are copied once if absent,
  then yours.
- To keep your own file: `hjem.users.<user>.xdg.config.files."foot".enable = false;`

## Malta and manual edits

Malta is an optional frontend (`dome.malta.enable = false` removes it; the
system still builds and maintains itself). It reads the same flake and writes
one small JSON manifest, `malta.json`, beside `flake.nix` (the system manifest)
and `~/.config/malta/manifest.json` (user packages). The NixOS/hjem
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

Agents change the machine in the same four steps as you do:

```sh
mt --stage --system install ripgrep   # or edit the machine's flake
mt plan                               # build it, show the changes, activate nothing
mt try PLAN                           # start it in a throwaway guest
mt apply PLAN                         # activate exactly that plan; asks for sudo
```

`mt apply PLAN` rebuilds as root and refuses if the system, its flake or the lock
changed since the plan. `mt --system rollback` goes back. `mt try` passes when the
guest starts with no failed unit; it says nothing about this machine's hardware or
a graphical login. Let the agent do the first three and run `mt apply` yourself.

### An account for agents

```nix
dome.agent.accounts = [ "helper" ];
```

| It can | It can't |
|---|---|
| Use its own home, checkouts and `mt temp` tools | Read your home folder |
| Start its own sandboxes and VMs (with `dome.virtualization.enable`) | Run commands in your VMs |
| `mt --stage --system`, `mt plan`, `mt try` | `mt apply` to the system, `sudo`, edit `/etc/nixos`, reboot |

Run an agent in it from your own terminal, without a password:

```sh
as-agent helper            # a shell
as-agent helper claude     # one command
```

The other way round is refused. An account that is an administrator or trusted
by Nix is refused too. To accept what it proposes, look at the change and run
your own `mt plan` and `mt apply`.

What each account gets, VMs included:

| | |
|---|---|
| Memory | `dome.agent.memory`, half by default; your programs go first for the processor |
| Disk | `dome.agent.disk`, 40G reserved in `/var/lib/dome/agents` for its home |
| Network | The internet and this machine's own `localhost`; not your local network |

Nix builds it starts run in the system's build service, outside these limits.
Removing an account leaves its disk file for you to delete. Only agents started
through `as-agent` are limited; one started in your own account is you.

`mt preview` builds the desired system into a qcow2 guest image (stock kernel,
software graphics, candidate `malta.json`) and starts it with
`yudae vm create <name> --from <folder>`. It does not prove hardware support or
performance; user-manifest packages are left out.
