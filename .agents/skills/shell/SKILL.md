---
name: Shell
description: Use when editing the desktop shell or its kit in desktop/, bar widgets, popups, the launcher, Lupa, the lock, the theme or the design system.
---

- The shell is `desktop/shell` (Rust, package `dome-shell`), built from the parts in `desktop/kit`. Read `desktop/README.md` for the parts and `docs/design-system.md` for the look.
- Build with `nix run .#build -- dome`; it lands in `target/bin/desktop/shell/dome-shell`. Run it only in your own VM or sandbox.
- `nix run .#sim -- dome` opens it in a window; `nix run .#sim -- dome shot FILE --open NAME` draws one surface to a picture without a screen.
- Its log is the output of the process; in the VM `vm/shell restart` writes it to `/tmp/dome-shell.log`.
- One file per feature in `desktop/shell/src`. Data types are in `data.rs`, tokens in `theme.toml`, and `look.rs` fills the theme from the settings.
- Only `desktop/kit` uses Rune. A missing part goes into the kit first; a workaround in the shell means the kit needs a fix.
- No numbers for size, space, color or time in the shell: name a token. A new one goes in `theme.toml` and in the template in `look.rs`.
- Everything is centered by its ink on whole pixels. `nix run .#run -- desktop-gate` measures it at 1, 1.25, 1.5 and 2 and fails when something is a pixel off.
- Hints go through the `hints` setting. No counters on screen, no "·" separators, use spacing.
- Icons: look up `iconX` in `settings/icons.toml` first and reuse it everywhere; add one only if none exists. One glyph per thing.
- Text never overlaps: bounded width, cut with an ellipsis.
- A key sends `shell("NAME")` from `config/hypr/lib/shell.lua`; `main.rs` answers the name. Tools use `dome-shell call NAME`.
- Nothing may draw while nothing changes: a new surface gets an `idle_draws` test like the one in `wall.rs`.
