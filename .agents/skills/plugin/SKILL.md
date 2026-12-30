---
name: Plugin
description: Use when adding, changing or debugging a plugin under plugins/, its manifest, build, load list, theme or hypr.lua.
---

Read `docs/plugins.md` from the repo root first.

- One folder per plugin, source only; `make OUT=<dir>` writes exactly the `provides` paths.
- Copy `templates/_template-hypr/`, `_template-theme/`, `_template-shell/`, `_template-app/`, `_template-zsh/` or `_template-daemon/` into `plugins/<id>`; rename every `_template-*` name.
- Never put a `.so`, `.bin`, `.o` or ELF file in `plugins/`; the suite rejects it.
- Config for a plugin lives in its folder, not in `config/hypr/config/*.lua`.
- Run `nix run .#test -- //tools:plugin_check` after every change.
- Prove real loading in a VM scenario, not on the host.
