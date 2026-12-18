# Design system

TLDR: theme-driven, dense, glyph-driven. Every value is a token in `shell/services/Config.qml`, editable through `shell/config/*.toml`. Every visual is composed from `shell/ui`, `shell/appkit` and `shell/surfacekit`. No literals, no hand-built chrome, hints only through `Hint`. `xmake lint` enforces it.

## Principles

- Hints only through `Hint` (key + short label, text from `Config`, all hidden by `hints = false`); no counters.
- Color comes from the active theme: ink is `foreground`, chrome is `surfaceRaised`, `surfaceHover` and `rule`; no component carries its own palette. Feature colors are data only.
- One thing, one glyph, everywhere.
- Text never overlaps: bounded width, anchored to neighbours, elided.
- No "·" separators; spacing separates.
- Scrollbars on the container's right border, never smoothed.

## Layers

| Layer | Path | Owns |
|---|---|---|
| Tokens | `shell/services/Config.qml` | every color, size, duration and glyph |
| Generic primitives | `shell/ui/` | icons, text, controls, rows, overlays, data visuals, scroll mechanics |
| App composition | `shell/appkit/` | window frame, header, scaffold, sidebar, split, page, sections, app states, `Metrics`, `Motion`, `AppPalette` |
| Surface composition | `shell/surfacekit/` | every non-app surface: full-screen overlay window, popup page, header, rows, footer, process panel |
| Features | `shell/features/<name>/` | `Store.qml` state and daemon calls, product content, one-off visuals |

`ui` imports nothing from `appkit`, `surfacekit` or features. `appkit` and `surfacekit` import `ui`. Features import all three. Kits never call `Yudae`.

## Tokens

Source: `Config.qml`. Each token reads `settings.<name>` with a built-in default. `settings` is the daemon's live snapshot (`Yudae.settings`), else `settings.json` in `Paths.cacheDir` (`$XDG_CACHE_HOME/yudae`).

Files: one TOML per category in `shell/config/`: `appearance`, `display`, `general`, `icons`, `launcher`, `lupa`, `popups`, `power`, `wallpaper`, `widgets`.

### Color

| Token | Default | Role (`AppPalette`) | Use |
|---|---|---|---|
| `surface` | `#101010` | `surface` | window, page and sidebar background |
| `surfaceRaised` | `#1f1f1f` | `raised` | cards, sidebar selection, search box |
| `surfaceHover` | `#2f2f2f` | `hover` | row hover, control fill on cards |
| `rule` | `#2b2b2b` | `rule` | separators, borders |
| `selection` | `#ffffff` | | input selection highlight |
| `selectionText` | `#101010` | | text over a selection |
| `foreground` | `#ffffff` | `ink` | ink |
| `muted` | `#ffffff` | `inkMuted` | secondary ink, captions |
| `dim` | `#3f3f3f` | `inkDim` | tracks, idle scrollbar, disabled |
| `red` / `yellow` | `#e05252` / `#e0b24f` | `danger` / `warning` | destructive, pending |
| `surfaceTranslucent` | `#ff101010` | | bar background, alpha first |

Chrome colors exist once: every search box, card and calendar box is `surfaceRaised`, every hover and highlight `surfaceHover`, input selection uses `selection` with `selectionText`, every separator `rule`, every track `dim`. Feature colors are data only (`cpuBase`, `memoryFree`, `contribEmpty`, ...) and stay in their feature; the kits never read them. Every theme in `plugins/*/theme.toml` sets `surfaceRaised`, `surfaceHover` and `rule`, so apps follow the theme. `xmake lint` runs the `shell-checks` test, which rejects color literals in QML and any `Config.x` that does not exist.

### Type

`fontFamily` (GoogleSansCode), `fontSize` body, `appTitleSize` title, `appHeadingSize` section heading, `appCaptionSize` caption, `iconSize`. `valueSample` sizes numeric bar slots; `Label { role: "value" }` uses tabular figures so values never jitter.

### Space and shape

App geometry (`[app]` in `appearance.toml`): `appHeaderHeight` 56, `appRowHeight` 48, `appSidebarWidth` 220, `appSidebarWideWidth` 260, `appSidebarMin`/`appSidebarMax`, `appPadding` 32, `appPaddingCompact` 16, `appPaddingWide` 48, `appColumn` 900, `appGap` 16, `appSectionGap` 40, `appControlWidth` 272, `appChipHeight` 30, `appCompactWidth` 640, `appWideWidth` 1200, window presets `appSmall*` 720x480, `appMedium*` 960x640, `appLarge*` 1200x800, floor `appFloor*` 480x360, `appScrim`, `disabledOpacity`.

Shared: `spacing` 12, `gapsIn` 4, `gapsOut` 8, `rowHeight`, `rowInset`, `panelPadding` 12 (every bar popup), `popupBorderWidth` 1, `scrollbarWidth` 2, `scrollbarHoverWidth` 6, `scrollbarMinThumb` 12. Bar: `barInset`, `barPadding`, `barStatSpacing`.

### Motion

Every duration ends in `Ms`: `popupFadeMs` 140, `popupSlideMs` 400, `toggleMs` 160, `windowStepMs`, `scrollbarFadeMs` 200, `scrollbarIdleMs` 900, `confirmMs` 5000, `barFadeMs`, `barSlideMs`, `workspaceMorphMs`, `agentMorphMs`, `stepBarMs`. No local durations; the `shell-checks` test rejects radius and duration literals.

### Icons

Every glyph is `iconX` in `config/icons.toml`, mirrored as `Config.iconX`, plus the `icons` name map (`Config.glyph(name)`). Look up before adding; never a second glyph for the same thing. Settings uses `settings`. Glyphs are drawn through `Icon` (any slot) or `Glyph` (font glyph content), never a bare `Text`.

## Components

### `shell/ui`

| Area | Components | Notes |
|---|---|---|
| Icons | `Icon`, `IconBar`, `IconButton`, `Glyph`, `DynamicIcon` | `Icon` is the square slot: `name`, `glyph`, `source` image, or child content. `Glyph` centers glyph ink. `IconButton` owns hover, selected, disabled, reveal, tooltip, focus and keyboard. |
| Text | `Label`, `BarText`, `TextPill` | Roles `title`, `heading`, `body`, `caption`, `value`; `capOffset` centers by cap height. A feature may set a size token on a `Label`; raw `Text` with its own font is for data visuals only. `BarText` is bar-only. `Label` and `Glyph` expose `inkTop`, `inkBottom` and `inkBelow`; `InkLine` mirrors an ink edge of either into a zero-size sibling line that anchors can target (keep it in a plain container, not a positioner). `TextPill` is the rounded speech/name surface: `text`, `size` (`regular`/`small`), `wrapping`, `maxWidth`, `fill`, `ink` and `shadow`; its size is always at least the laid-out text so revealed text never clips. |
| Buttons | `Button`, `Chip` | Kinds `primary`, `secondary`, `ghost`, `danger`; `busy`; `confirm` arms in danger, a second activation runs. Takes an `AppAction`. |
| Inputs | `TextField`, `SearchField`, `Switch`, `PillSwitch`, `Select`, `ColorField`, `FocusRing`, `InlineEdit` | Selection lives in `InlineEdit`: mouse selection, Ctrl+A and the `selection`/`selectionText` colours are its defaults, inherited by the inputs built on it; `PillSwitch` is the segmented control; `Select` is a dropdown over `MenuList`; `InlineEdit` is the text backend. |
| Slider | `Slider`, `SliderTrack`, `GlyphScale`, `StepBar` | `Slider` owns value, stops, steps, drag, wheel, keys; renderers are visual only and get `value`, `normalized`, `dragging`, `hovered`, `orientation`, `stops`. |
| Rows | `ListRow`, `FormRow`, `Selector`, `StepList`, `IconRow`, `NotificationRow`, `RowCursor` | `ListRow`: leading, content, trailing slots. `FormRow`: label, note, pending dot, control slot. `IconRow` with `interactive` owns hover and click: `hover(index)`, `picked(index)`, `hovered`. `RowCursor` is the keyboard cursor of every row list: hidden until the first key, which always lands on the top row, then `move(step)` clamps (or `wrap`s); bind `count` and `live` (it resets when `live` goes false). Never keep a hand-rolled index. |
| Surfaces | `Card`, `Tooltip`, `Separator`, `Highlight`, `Drawer`, `HyprBorder`, `HyprShadow` | `Tooltip` is every popup; |
| Navigation | `NavItem`, `Tabs`, `Breadcrumb` | `Breadcrumb` separates with the `right` glyph. |
| Feedback | `Badge`, `ProgressBar`, `Braille`, `EmptyState`, `Hint` | Empty and error states are a glyph plus a short noun line, with an optional `Hint` under it. `Hint` is the only way to draw a shortcut or instruction; `shell-checks` rejects hint text anywhere else. |
| Overlays | `MenuRow`, `MenuList`, `ContextMenu` | Menu entries with `confirm: true` arm first. |
| Scroll | `Scrollbar` | Low level: right border, no track, fades in on scroll or hover, draggable. Features use `AppScroll`. |
| Data visuals | `CellGrid`, `DotGraph`, `SpeedGauge`, `PowerFlow`, `DayDial`, `Figures` | Stay in `ui` or their feature, never in a kit. |
| Motion | `Fade` | `Fade on opacity {}`: OutCubic fade, `duration` defaults to `popupFadeMs`. Use it instead of a hand-built opacity `Behavior`. |
| Singletons | `Input`, `Handoff` | key map, focus handoff |

### `shell/appkit`

| Component | Job |
|---|---|
| `AppWindow` | the xdg_toplevel; `preset` small, medium, large; floor 480x360 |
| `AppScaffold` | sidebar, header, content, footer slots; `sizeClass` compact, regular, wide; compact turns the sidebar into a drawer |
| `AppSplit` | the only resizable sidebar split; collapses in compact |
| `AppHeader` | back, title, trailing slot, `actions` as buttons; compact folds them into a menu |
| `AppSidebar`, `AppNav` | sidebar with optional title and search; `NavItem` list |
| `AppPage`, `AppSection` | scrolling page with max column and responsive padding; heading plus card |
| `AppFooter` | message, actions, `AppTask` progress |
| `AppScroll` | the only feature scrollbar: own flickable, or `view:` attached to a list |
| `StateView` | loading (`Braille`), empty, error with retry, ready |
| `AppAction`, `AppTask` | shared command and progress state |
| `Metrics`, `Motion`, `AppPalette` | read-only names for `Config` tokens |

### `shell/surfacekit`

Everything that is not an app window: bar popups, full-screen overlays (launcher, power menu, wallpaper picker), and whatever comes next (OSD, dialogs).

`Overlay` is the full-screen modal layer window: `shown`, `alwaysMapped`, `grabKeyboard`, `scrim`, `frame` (the card; clicks outside it emit `dismissed`, its fade keeps the window mapped), `configured`. Set `WlrLayershell.namespace` per surface. The anchored popup window is `ui/Tooltip`, opened through `BarStat`/`BarText`; scroll and states use `AppScroll` and `StateView`.

`PanelPage` (padding, content width, `closeRequested`), `PanelHeader` (title, value, trailing slot), `PanelBand` (section title on a raised surface, bleeds to the panel edges), `PanelRow`, `PanelFooter`, `ProcessPanel` (header, detail, viz).

### Lupa cursors

Agent pointers use Bibata Modern cursor images, not drawn shapes. Bibata is GPL-3.0 and this repo is MIT, so no Bibata asset is committed: `xmake lupa-cursors` (also run by `xmake install`) converts the installed `bibata-cursor-theme` package's 28px Xcursor files with `xmake/lupa_cursors.py` into `~/lupa-data/cursors/<Amber|Classic|Ice>/<shape>.png` (or `$LUPA_DATA/cursors/...`) at runtime. Shapes: `left_ptr`, `hand2`, `xterm`, `left_ptr_watch`, `grabbing`, `not-allowed`; all sit on a 48px canvas with the hotspot at `(16, 16)` and visible bounds of 24–28px (`lupaCursorSize`/`lupaCursorHotspot` in `lupa.toml`). `lupaCursorExtents` holds each shape's right/bottom visible extent from the hotspot so the name `TextPill` sits below-right of the cursor. Agent `color` picks the variant (Amber, Classic, Ice, cycling); the name pill uses the variant fill and contrasting ink through `TextPill.fill`/`ink` (dark ink on Amber/Ice, light ink on Classic black). `lupaCursorLabelWidth`, `lupaTrail*` (`lupaTrailBreak` cuts the trail on a cursor teleport) and `lupaInk*` size the name pill, trail and stroke; the name pill uses the same `LupaPointer.place()` edge placement as bubbles and confirm prompts, respecting the bar reserve and staying clear of the cursor and bubble. Snapshot `tools` plus the shell-local Type button render as square side surfaces the same height as the box that appear within the proximity margin and hide after the delay unless a tool is active; Type opens an editable `TextPill` at the reply anchor. Listening turning true opens the popout and closing it sends `listen` false. Confirm prompts render as a shadowed `TextPill` speech bubble beside the requesting agent's cursor using its shape extent to stay clear of the pointer and name pill (flipping left/above/below near edges, fixed when shown, falling back beside the box), with clickable yes/no buttons, Enter/Esc shortcuts and a draining circle countdown from `deadlineMs`. Idle shows all five pills settled low and reacting to mic `levels`; listening gives full-height response, and thinking swaps them for a ShaderEffect 3D projection of tilted great-circle rings spinning around a tilted axis with depth-shaded back halves. Active Draw turns the overlay into full-screen stroke input and sends one `ink` stroke on release. Strokes are Qt Quick Shapes: user strokes use the theme foreground, lupa strokes the agent's Bibata variant, and `fading` dims them through `lupaInkFadeMs`. Speech bubbles and the name pill use the same `LupaPointer` cursor-extent placement as confirm prompts, staying fully on screen, below the bar reserve and clear of the cursor and each other. The shell-local Memory side button opens a HyprBorder panel inside the lupa-box surface: header count with Paused badge and Learning switch, a scrolling list of `memory.items` as-is (kind `Badge`, wrapped text, QML relative age from `created`) with a per-row forget `IconButton`, Export with an inline note, Forget all with an inline confirm that is view state, and an empty state.

## Sizes

`Metrics.sizeClass(width)`: compact below `appCompactWidth`, wide above `appWideWidth`. Only layout changes with width, never text size. Apps are checked at 480, 720, 960 and 1280 in the gallery.

## Gallery

`quickshell -p shell/app-gallery.qml` opens `features/gallery`: every component and state, and a size class switch. Use it for screenshots and as the reference when adding a component.

## Adding a component

1. Search `shell/ui`, `shell/appkit` and `shell/surfacekit` first; reuse or extend.
2. One-off visuals stay in the feature. Second real use: move to the right kit, register it in its `qmldir`, delete the feature copy in the same change.
3. Tokens only: colors, sizes and durations from `Config`; a new token goes in its Config section and the matching TOML.
4. Logic-heavy primitives leave one check in `shell/xmake.lua`; `xmake lint` and `xmake test` run them.
5. Add it to the gallery. `xmake lint` and `xmake test shell-app/app` clean.
