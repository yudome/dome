---
name: yudaemond
description: Use when editing the Zig daemon, adding a provider, changing IPC, snapshots, commands or daemon performance.
---

Read `docs/daemon.md` from the repo root first.

- One provider per feature; register the target in the provider and keep the snapshot contract.
- Reuse `daemon/src/lib/` and `daemon/src/services/`; do not add a dependency for something the standard library covers.
- Add or update the parser/protocol test next to the code.
- Run `nix run .#test -- //daemon:daemon-tests` and `nix run .#build -- daemon` before reporting.
