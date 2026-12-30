# Design system

TLDR: theme-driven, dense, glyph-driven. Every value is a token, filled from `settings/*.toml`. Every visual is composed from the parts of `desktop/kit`. No literals, no hand-built chrome. `nix run .#lint` enforces it.

## Principles

- Hints are a key and a short label from the settings, all hidden by `hints = false`; no counters.
- Color comes from the active theme: ink is `foreground`, chrome is `surfaceRaised`, `surfaceHover` and `rule`; no component carries its own palette. Feature colors are data only.
- One thing, one glyph, everywhere.
- Text never overlaps: bounded width, anchored to neighbours, elided.
- No "·" separators; spacing separates.
- Scrollbars on the container's right border, never smoothed.

## Layers

| Layer | Path | Owns |
|---|---|---|
| Settings | `settings/*.toml` | what the user can change: colors, sizes, times, words, glyphs |
| Tokens | `desktop/shell/theme.toml`, `src/look.rs` | the names the shell draws with; `look.rs` computes them from the settings |
| Parts | `desktop/kit` | boxes, text, icons, presses, sliders, lists, frames, popups, surfaces; listed in `desktop/README.md` |
| Features | `desktop/shell/src/<name>.rs` | what one feature shows |

The kit knows nothing of the daemon or of dome.

## Tokens

The daemon publishes the settings live; a change retints the running shell. A setting that is missing takes its built-in value from `src/fake.json`. The lock and greeter read the copy the daemon keeps in `$XDG_CACHE_HOME/yudae`.

### Color

| Setting | Default | Use |
|---|---|---|
| `surface` | `#101010` | window, page and sidebar background |
| `surfaceRaised` | `#1f1f1f` | cards, sidebar selection, search box |
| `surfaceHover` | `#2f2f2f` | row hover, control fill on cards |
| `rule` | `#2b2b2b` | separators, borders |
| `selection` | `#ffffff` | input selection highlight |
| `selectionText` | `#101010` | text over a selection |
| `foreground` | `#ffffff` | ink |
| `muted` | `#ffffff` | secondary ink, captions |
| `dim` | `#3f3f3f` | tracks, idle scrollbar, disabled |
| `red` / `yellow` | `#e05252` / `#e0b24f` | destructive, pending |
| `surfaceTranslucent` | `#ff101010` | bar background, alpha first |

Chrome colors exist once: every search box, card and calendar box is `surfaceRaised`, every hover and highlight `surfaceHover`, input selection uses `selection` with `selectionText`, every separator `rule`, every track `dim`. Feature colors are data only (`cpuBase`, `memoryFree`, `contribEmpty`, ...) and stay in their feature. Every theme in `plugins/*/theme.toml` sets `surfaceRaised`, `surfaceHover` and `rule`, so apps follow the theme. `nix run .#lint` rejects a color, size, space or time written as a number in the shell.

### Type

`fontFamily` (GoogleSansCode), `fontSize` body, `appTitleSize` title, `appHeadingSize` section heading, `appCaptionSize` caption, `iconSize`. `valueSample` sizes numeric bar slots, so values never jitter.

### Space and shape

`spacing` 12, `gapsIn` 4, `gapsOut` 8, `rowHeight`, `rowInset`, `panelPadding` 12 (every bar popup), `popupBorderWidth` 1, `scrollbarWidth` 2, `scrollbarHoverWidth` 6, `scrollbarMinThumb` 12. Bar: `barInset`, `barPadding`, `barStatSpacing`.

Everything is centered by its ink and lands on whole pixels. `cargo gate` measures it at scale 1, 1.25, 1.5 and 2.

### Motion

Every duration ends in `Ms`: `popupFadeMs` 140, `popupSlideMs` 400, `toggleMs` 160, `scrollbarFadeMs` 200, `scrollbarIdleMs` 900, `confirmMs` 5000, `barFadeMs`, `barSlideMs`, `workspaceMorphMs`, `stepBarMs`. Nothing draws while nothing changes.

### Icons

Every glyph is `iconX` in `settings/icons.toml`. Look up before adding; never a second glyph for the same thing.

## Lupa

`desktop/shell/src/lupa.rs` draws the face at the top of the screen with one pill under it. The pill is the input when Lupa is ready and one line of what it is doing otherwise. Lupa moves to a free corner when a target, a bubble or its own pointer would be under it. Super and a drag move it, and `lupaMove` keeps the spot (`remember`) or starts at the top each time (`forget`).

- Every message and question is a bubble: a pill, or a rounded card when the text and its buttons do not fit one line. A bubble sits beside its target, on the side `agentd` chose; without a target it hangs under the pill of Lupa. No tails.
- A mark outlines a target: flat, no glow, nothing on top of it, click-through.
- There is no panel. The chat, memory, history, usage and models are in the terminal UI (`lupa`), which the pill opens through `apps.launch`.
- A question takes the keyboard but focuses no button: Escape is no, and Enter never says yes by accident.
- Colours come from `lupa.look`, never from the theme: `say` and `ink` for bubbles, `pill` and `dark` for the pill, `mark` for outlines and strokes.

### Its cursor

The shell draws `input.pointer` with a name pill and a short trail, click-through. The images are Bibata Modern. Bibata is GPL-3.0 and this repo is MIT, so none is committed: `nix run .#install -- lupa-cursors` converts the installed `bibata-cursor-theme` with `tools/lupa_cursors.py` into `$XDG_DATA_HOME/yudae/lupa-cursors/<Amber|Classic|Ice>/<shape>.png`, on a 48px canvas with the hotspot at `(16, 16)`.

## Someone else's hands

While another computer is connected, `sign.rs` names it at the top of every monitor, over the desktop, the lock and the login screen, with one button, **Disconnect**. It has no close button and no motion. A hidden screen is `color.cover` with the same words in `color.cover-ink` and nothing else; no other part uses these two.

## Gallery

`cargo run -p examples --bin gallery -- sim` in `desktop/` shows every part in every state. Use it as the reference when adding a part.

## Adding a part

1. Search `desktop/kit` first; reuse or extend.
2. One-off visuals stay in the feature. Second real use: move it to the kit and delete the feature copy in the same change.
3. Tokens only. A new one goes in `theme.toml` and the template in `look.rs`; a value the user may change gets a setting.
4. Logic leaves one test next to it.
5. Add it to the gallery. `nix run .#lint` and `nix run .#test -- //desktop/...` clean.
