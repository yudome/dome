---
name: VM
description: Use when working with the QEMU VM control plane, guest scenarios, the VM viewer app, yudae VM verbs, or recording a VM.
---

- Drive the VM through `yudae vm` (verbs in `docs/agent-tooling.md`). Do not write throwaway scripts for VM actions: `vm record` covers flashes and motion, `vm pull` any file size, `--sandbox --dev` a daemon build, and a failing scenario names its step.
- Run `yudae vm doctor` before blaming a VM. It prints the NVIDIA/GL verdict and the exact fix for each failed check.
- `backend=auto` uses Conduit on an NVIDIA host, otherwise GL. `vm create --gl` forces the GL path. Do not downgrade the host NVIDIA driver; report it to the user.
- For a Quickshell or Hyprland change, prefer `backend=sandbox` (`vm create <name> --sandbox`): the same verbs on a hidden nested Hyprland on the host, up in about 2s. Lock, greeter, session, real input and systemd still need a VM. See `docs/agent-tooling.md` Sandbox.
- Every agent uses its own VM. `yudae vm create` with no name names it after the session; pass that name to every `yudae vm` verb. Never start, reuse, stop or destroy another agent's VM, including `ui`.
- If the daemon lacks an action, never write a throwaway script: ask whether to add it to yudaemond; if yes, implement, test and document the verb, then use it.
- The viewer app runs on the host. Test guest UI with `yudae vm start/exec/screenshot` or a scenario; watch it with `yudae open <vm> <app>`.
- Read `docs/agent-tooling.md` and `docs/daemon.md` before changing VM behavior.
- Guest image changes go in `vm/mkosi/` (packages, pins, `mkosi.extra/`, postinst), then `xmake vm images`. Agents install extra packages per VM with `sudo pacman -S`; the host pacman cache is shared read-only.
