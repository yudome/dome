# Maintenance and storage

Automatic maintenance is a NixOS module (`nix/modules/maintenance.nix`) enabled
by default in both editions and independent of Malta. It uses native NixOS
options and the pinned `nh` 4.5.2 helper.

## Options

| Option | Default | Notes |
|---|---|---|
| `dome.maintenance.preset` | `balanced` | `minimal` (3 generations / 3 days / daily), `balanced` (5 / 14 / weekly), `development` (10 / 30 / weekly) |
| `dome.maintenance.keepGenerations` / `keepDays` | 5 / 14 | passed to `nh clean all --keep N --keep-since Nd` |
| `programs.nh.clean.dates` | `weekly` | systemd calendar expression; the timer has a 30 minute random delay |
| `nix.settings.auto-optimise-store` | `true` | native `nix.settings.auto-optimise-store`; no second optimiser timer |
| `nix.settings.min-free` / `nix.settings.max-free` | 5 GiB / 20 GiB | bytes for native `nix.settings.min-free/max-free`; must fit the filesystem and `max-free > min-free` |
| `boot.loader.{systemd-boot,grub}.configurationLimit` | 10 | systemd-boot or GRUB boot menu limit when that loader is enabled; it only trims menu entries, it does not delete generations |
| `services.journald.settings.Journal.SystemMaxUse` / `systemd.coredump.settings.Coredump.MaxUse` | 1G / 1G | native journald `SystemMaxUse` and systemd-coredump `MaxUse` |
| `dome.maintenance.buildCacheGb` | 40 | `DOME_BUILD_DISK_GB`, the existing Buck2/NativeLink local cache budget |
| `dome.maintenance.vmIdleHours` | 24 | `YUDAE_VM_IDLE_DESTROY_MS`, fresh disposable VMs expire after this idle time; persistent VMs are not touched |
| `dome.maintenance.installTools` | `true` | installs `nvd` (generation diffs) and `ncdu` (disk inspection) |

A preset only changes the defaults; any single option set in the machine
configuration wins. `dome.maintenance.enable = false` removes the nh timer, the
Flatpak unused-runtime timer and the thresholds, so nothing collects garbage
until you run a command below.
`nh` cleans generations (system and the profiles it finds, including user
profiles under `/nix/var/nix/profiles/per-user`) and asks Nix to garbage
collect; only the active generation and Nix GC roots such as VM image bases are
protected from deletion.

`/etc/dome/maintenance.json` contains the effective policy for inspection.
The `nh-clean` systemd timer, `nix-store --gc --print-dead`, and
`systemctl list-timers` show status and results. A failed cleanup leaves the
timer failed in `systemctl --failed`.

## Native commands without Malta

These work on the pinned Nix and nh 4.5.2:

```sh
nh clean all --help                              # flags on this version
nh clean all --keep 5 --keep-since 14d --dry     # preview, changes nothing
sudo nh clean all --keep 5 --keep-since 14d --ask
nix-store --gc --print-dead                      # what is dead right now; read-only
nix-store --gc --print-roots                     # why paths are kept
sudo nix-store --optimise                        # deduplicate the store
journalctl --disk-usage
systemctl list-timers 'nh-clean*' 'dome-flatpak*'
systemctl status nh-clean.service
nvd diff /run/current-system /nix/var/nix/profiles/system-1-link
ncdu /nix/store
df -h / /nix
```

Removing generations shortens the boot and rollback history and may make the
next build download packages again. `nix-store --gc --print-dead` is a snapshot
of current dead paths, not a prediction after removing generations. Do not use
`nix-collect-garbage -d` as a routine command: it removes all old generations.
Btrfs compression and weekly `fstrim` are configured in
`nix/modules/performance.nix` and `nix/images/disk.nix`, separately from this
module.

## Malta view (optional)

`mt storage [--json]` shows the policy, `df`, the system generations,
`journalctl --disk-usage`, VM folders, the build cache limit, Flatpak apps and
the last and next `nh-clean`; it never changes files. `mt clean --dry-run` runs `nh clean all --dry` with the
policy values; `mt clean` asks once then runs the same `nh clean all` with
sudo when needed. `mt clean --cache` and `--vms` only explain the cache budget
and VM ownership instead of deleting shared or live state. `mt optimize`
confirms and runs `sudo nix-store --optimise`.

## Other storage owners

- NativeLink/Buck2 cache: the existing build cache under
  `~/.cache/dome/buck2` is bounded by `DOME_BUILD_DISK_GB` (default 40 GB), and
  `nix run .#cache -- gc` and `nix run .#cache -- clean` keep active work.
- VM images and snapshots: `yudae vm list` and the daemon's own lifecycle own
  disk overlays, GC roots (`base` beside each disk) and idle expiry; the
  maintenance module only sets the idle policy for disposable VMs.
- Flatpak: when `dome.features.flatpak.enable` is on, a scheduled native
  `flatpak uninstall --unused -y` timer removes unused runtimes; declared apps
  and app data stay.
- Journals and core dumps: native journald and systemd-coredump limits above.
- Temporary files: only explicitly managed paths (Dome temp dirs under
  `~/.local/state/malta/temp`, VM run directories). No home-wide cleanup.
