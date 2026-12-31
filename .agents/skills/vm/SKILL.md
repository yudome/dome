---
name: VM
description: Use when working with the QEMU VM control plane, guest scenarios, yudae VM verbs, or recording a VM.
---

- Drive the VM through `yudae vm` (verbs in `docs/agent-tooling.md`). Do not write throwaway scripts for VM actions: `vm record` covers flashes and motion, `vm pull` any file size, `--sandbox --dev` a daemon build, and a failing scenario names its step.
- Run `yudae vm doctor` before blaming a VM. It prints the verdict and the exact fix for each failed check.
- Guests draw on the host GPU through virtio-gpu (OpenGL and Vulkan). Do not downgrade the host NVIDIA driver; report it to the user.
- For a shell or Hyprland change, prefer `backend=sandbox` (`vm create <name> --sandbox`): the same verbs on a hidden nested Hyprland on the host, up in about 2s. Lock, greeter, session, real input and systemd still need a VM. See `docs/agent-tooling.md` Sandbox.
- Every agent uses its own VM. `yudae vm create` with no name names it after the session; pass that name to every `yudae vm` verb. Never start, reuse, stop or destroy another agent's VM, including `ui`.
- If the daemon lacks an action, never write a throwaway script: ask whether to add it to yudaemond; if yes, implement, test and document the verb, then use it.
- Test guest UI with `yudae vm start/exec/screenshot` or a scenario; start a guest app with `yudae open <vm> <app>`.
- Read `docs/agent-tooling.md` and `docs/daemon.md` before changing VM behavior.
- Pick the mode first: a Nix shell only adds tools and is not a sandbox; `--sandbox` is for UI work on a checkout you trust; code you do not trust, and anything that needs the network, runs in a VM.
- VM network policy is `--net open|off|domain,domain,...`; restricted mode uses dnsmasq+nftables inside the pasta namespace, never inside the guest. Explicit host access is `--share host[:ro|:rw][=/guest]` (validated, read-only by default, `--no-repo` leaves out the live checkout).
- A sandbox mounts the checkout read-only and only the home folders listed in `layers` in `daemon/src/providers/vms/sandbox.zig`. Never add one that holds a secret.
- Guest image changes go in `nix/modules/guest.nix` or the edition's modules, then `vm/images build [edition]`; existing VMs keep their old base until you create them again. Agents install extra packages per VM with `mt temp install <name> <pkg...>` and run them with `mt temp run <name> <cmd...>` (use `mt temp list`, `mt temp env NAME`, `mt temp rm NAME`); temp packages never touch the guest or host system.
