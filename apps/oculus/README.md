# Oculus

`xmake` builds a Debug binary into `build/bin` (about 2s, and a no-op when no file under `src/` or `assets/` changed by content), `xmake f --release=y` makes plain `xmake` build ReleaseSafe into `build/release`, `xmake install` always uses the ReleaseSafe build, `xmake test` runs the zig tests, `xmake run oculus <file>` runs, `xmake setup` lists and installs system packages, `xmake install` installs.

Zig code targets 0.17; follow `.agents/skills/zig-craft/SKILL.md`. C headers are translated once into `build/gen/c.zig` from `src/c.h` and imported as `@import("c")`.

## Testing without the desktop

`oculus --drive <script|->` runs headless: the window stays hidden, frames render to an offscreen FBO, nothing touches the real cursor, Now Playing, the resume cache, Finder or the file dialog. Use it to check UI work before asking for a hand test.

`xmake test` builds, generates test media into `build/testmedia` (ffmpeg CLI) and runs every `tests/ui/*.txt` scenario; shots land in `build/shots`. Run one scenario: `MEDIA=build/testmedia SHOTS=build/shots build/bin/oculus --drive tests/ui/video.txt`.

Script commands, one per line, `$VAR` expands from the environment, `#` starts a comment line:

- `open <path>`, `drop <path>`: load a file like the CLI or a drag onto the window
- `move x y`, `click x y`, `dbl x y`, `down x y`, `up x y`, `drag x1 y1 x2 y2`, `leave`: mouse in window points
- any `x y` pair can be a named target: `@play @rewind @forward @volume_icon @volume_bar:0.3 @scrub:0.5 @subs @more @body @title @center @item:N` (N = popover item index)
- `key <name>`: SDL key names with `cmd+`, `ctrl+`, `shift+` (`space`, `left`, `esc`, `[`, `f`, `cmd+w`)
- `resize w h`, `wait ms`, `mark` (zero the `draws`/`events` counters)
- `expect k=v k>v k<v k~v ...` and `waitfor ... <timeout ms>`: keys `shape kind file title w h aspect time duration paused eof volume muted speed loop sid subs pill pop hover drag fullscreen cursor_hidden has_file thumb draws events`
- `state` prints all keys, `shot <file.png>` saves the frame, `cache <path>` turns on the resume cache at that path, `nowplaying` registers Now Playing/MPRIS and prints what the system got, `quit`

Output is one line per step: `ok ...`, `FAIL ...`, `shot ...`, `state ...`, plus `dialog`, `reveal <path>`, `spawn <path>` where the real app would open a dialog, Finder or a new window. Exit code is non-zero on any failure, including the app quitting before the script ends.
