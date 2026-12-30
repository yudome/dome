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
- Guest image changes go in `vm/mkosi/` (packages, pins, `mkosi.extra/`, postinst), then `nix run .#run -- vm -- images`; the image includes `mt`, `podman`, `crun`, `shadow` and `fuse-overlayfs`, and the user has `subuid`/`subgid` ranges. Agents install extra packages per VM with `mt temp install <name> <pkg...>` and run them with `mt temp run <name> <cmd...>` (use `mt temp list`, `mt temp env NAME`, `mt temp rm NAME`); the host pacman cache is reused read-only and temp packages never touch the guest or host package databases.
