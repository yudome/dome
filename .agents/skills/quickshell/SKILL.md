---
name: Quickshell
description: Use when editing QML, shell surfaces, apps, services, live reload, quickshell logs or the shell design system.
---

- Run the shell from the repo: `quickshell -p shell/shell.qml`; never edit installed copies.
- Check `/run/user/1000/quickshell/by-id/<newest>/log.qslog` with `grep -a` on errors.
- Use the shell tokens in `shell/services/Config.qml`; keep the existing type and palette.
- Reusable UI belongs in `shell/ui/` (primitives), `shell/appkit/` (app chrome) or `shell/surfacekit/` (every non-app surface: overlays, popup chrome), registered in that folder's `qmldir`. See `docs/design-system.md`.
- Apps compose `AppWindow` + `AppScaffold`; state and daemon calls go in `features/<name>/Store.qml`. Check new UI in `shell/app-gallery.qml`.
- qmllint misses wrong property names on custom types; run `xmake test shell-app/app` (headless cage) and look in your VM.
- Never draw a hint or shortcut as bare `Text`/`Label`: use `shell/ui/Hint.qml` (text from `Config`, hidden by `hints = false`). No counters on screen.
- Every color comes from `Config`, sizes from `Metrics`, motion from `Motion`; `xmake lint` rejects color literals. No local literals.
- Icons: look up `iconX` in `shell/services/Config.qml` / `shell/config/icons.toml` first and reuse it everywhere; add one only if none exists. One glyph per thing, shared by every surface (VM app, machines, launcher entry).
- Font glyphs go through `shell/ui/Glyph.qml`, never a bare `Text` in a circle, badge, switch or slot. `Glyph` is font-glyph content only; arbitrary content uses the icon slot.
- Text never overlaps: bounded width, anchored to neighbours, elided; never sized by fractions of the parent. No "·" separators, use spacing.
- Scrollbars sit on the container's right border (`Scrollbar.qml` default).
- Never hand-build a frame, header, sidebar, button, row, icon or scrollbar the kit has. Missing piece: add it to the kit first; promote a one-off to the kit on its second real use and delete the old one in the same change.
- Keyboard selection in any row list goes through `ui/RowCursor` (bind `count`, `live`; `selected: index === cursor.index`). Never a hand-rolled index: the first key must land on the top row.
