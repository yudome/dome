# Desktop shells in Rust

Build a bar, popups, a launcher, a dock, a background or a lock screen for Hyprland. You write plain Rust. There is no other language and no web view.

- One program runs on the desktop, in a window on any system, and with no screen at all for tests.
- It draws nothing while nothing changes.
- Colors, sizes and fonts live in a theme file. A wrong name does not build.
- Your data comes from any program that can write lines of JSON to a socket.

You need a current stable Rust, and Hyprland to use a shell for real. The simulator also runs without it.

## Start

Copy the `starter` folder and give it your name:

```sh
cp -r desktop/starter ~/my-shell
cd ~/my-shell
```

Its `Cargo.toml` points at the folders next to it. In a folder of your own, point at the repository instead:

```toml
[dependencies]
kit = { git = "https://github.com/yudome/dome" }
run = { git = "https://github.com/yudome/dome" }
source = { git = "https://github.com/yudome/dome" }
```

Then run it:

```sh
cargo run -- sim
cargo run
cargo test
```

`sim` opens a window with a wallpaper, some windows and made-up data. Plain `cargo run` starts it on Hyprland.

| Crate | What it gives you |
|---|---|
| `kit` | everything you see: parts, surfaces, theme |
| `source` | live data and commands |
| `run` | starts the program in one of its modes |

## Your first shell

```rust,no_run
use kit::{Bar, Box, Node, Press, Shell, Text, Ui, color, space};

struct Mine { presses: u32 }

const TOP: Bar<Mine> = Bar::new("bar", bar);

fn bar(s: &Mine, _: &mut Ui<Mine>) -> Node<Mine> {
    Box::row().pad(space::TINY).gap(space::SMALL).color(color::SURFACE)
        .child(Press::chip("Count", "Press me", false).on_press(|s: &mut Mine, _| s.presses += 1))
        .child(Text::new(format!("Pressed {} times", s.presses)))
        .into()
}

fn main() {
    run::start(Shell::new("mine", |_| Mine { presses: 0 }).bar(&TOP));
}
```

Four ideas carry everything:

1. **State.** One struct of yours, here `Mine`. The function given to `Shell::new` makes it.
2. **View.** A function that reads the state and returns a `Node`. It never changes the state. Every part turns into a `Node` with `.into()`.
3. **Handler.** What you give to `on_press` and its friends. It changes the state, and the view is drawn again by itself.
4. **Surface.** A place on the screen that shows a view, written as a `const`.

## Surfaces

| Surface | What it is |
|---|---|
| `Bar` | a strip along one side of every screen; windows make room for it |
| `Popup` | opens next to the item that was pressed, closes on a press outside or Escape |
| `Overlay` | opens anywhere on the screen: a launcher, a note, a dock, a background |
| `Lock` | covers every screen while the session is locked |

Screens that are plugged in or out, and their scales, are handled for you.

```rust,no_run
use kit::{At, Bar, Box, Layer, Lock, Node, Overlay, Popup, Press, Screen, Shell, Side, Text, Ui, color, size, space};

struct Mine;

const TOP: Bar<Mine> = Bar::new("top", bar);
const EDGE: Bar<Mine> = Bar::new("edge", empty).side(Side::Left).thick(size::ROW).over_windows();
const DAY: Popup<Mine> = Popup::new("day", empty).width(size::FIELD).at(At::End);
const APPS: Overlay<Mine> = Overlay::new("apps", empty).width(size::PANEL);
const NOTE: Overlay<Mine> = Overlay::new("note", empty).at(At::End, At::Start).quiet();
const BACK: Overlay<Mine> = Overlay::new("back", empty).full().layer(Layer::Background).quiet().from_start().on_every_screen();
const LOCK: Lock<Mine> = Lock::new("lock", empty);

fn empty(_: &Mine, _: &mut Ui<Mine>) -> Node<Mine> { Node::empty() }

fn bar(_: &Mine, ui: &mut Ui<Mine>) -> Node<Mine> {
    let Screen { name, .. } = ui.screen().clone();
    Box::row().gap(space::TINY).color(color::SURFACE)
        .child(Text::new(name))
        .child(Press::chip("Clock", "09:41", ui.is_open(&DAY)).opens(&DAY))
        .child(Press::chip("Apps", "Apps", ui.is_open(&APPS)).on_press(|_, act| act.toggle(&APPS)))
        .child(Press::chip("Lock", "Lock", false).on_press(|_, act| act.lock()))
        .into()
}

fn main() {
    run::start(Shell::new("mine", |_| Mine).bar(&TOP).bar(&EDGE).popup(&DAY).overlay(&APPS).overlay(&NOTE).overlay(&BACK).lock(&LOCK));
}
```

- Every surface must be given to the `Shell`. Names must differ.
- `Bar`: `.side(..)`, or `.side_by(|s| ..)` when it can change while running, `.thick(..)`, `.over_windows()` to take no room, `.layer(..)`.
- `Popup`: open it with `.opens(&POPUP)` on a `Press`. `.at(..)` lines it up with the start, middle or end of that item, `.gap(..)` moves it away from the bar, `.edges(start, end)` sets how near the sides of the screen it may come, `.still()` fades it without sliding, `.slides(Side::Right)` brings it in from that edge of the screen without fading. `.on_key(..)` hears every key while it is open, `.on_shift(..)` hears Shift go down and up, `.on_show(..)` hears it open and close. `.quiet()` takes no keys and stays when you press outside, `.beside(&OTHER)` puts it where another popup goes, and `.stands(..)` decides where it is: at its item (`Stand::Item`), in the middle or at the end of the bar (`Stand::Bar`, `Stand::End`) or free on the screen (`Stand::Screen(x, y)`). `.line(..)` sets how thick its border is. `.layer("name")` is the name the compositor sees, so one layer rule can switch off Hyprland's own fade for all popups. `Remote::after(time, f)` runs a change later.
- Submenus: give the popup `.spreads()` and call `ui.flap("key of the row", gap, inside)` while drawing. The flap opens beside that row and turns to the other side at the edge of the screen. When one popup serves many buttons, put `.anchors(&POPUP)` on the one it belongs to now and open it with `act.open(&POPUP)`.
- `Slider`: `.face(..)` draws your own slider, `.pick(..)` turns a place on it (and Shift) into a value, `.pointer_only()` leaves the keys to the popup, `.no_wheel(..)` ignores the wheel. `Press` has `.pointer_only()` too, and `.motion(..)` sets how its hover color comes and goes.
- `Text::moving(every, f)` asks `f` for new words on every beat, without drawing the rest again. `Text::rich(runs)` takes `Run`s that may be bold, italic or underlined. `ui.lines(text, style, width)` says how many lines a text needs.
- `Overlay`: `.at(across, down)` picks one of nine places, `.full()` covers the screen. `.quiet()` takes no keys and does not close on a press outside. `.from_start()` opens it when the shell starts. `.on_every_screen()` shows it on all screens, otherwise it opens on the one in use.
- `Overlay` hears keys, Shift and opening with the same `.on_key(..)`, `.on_shift(..)` and `.on_show(..)`. `.veil(color, motion)` darkens the screen behind it and closes it on a press there. `.on_stir(..)` hears any key, move or press, and `.stays()` gives Escape to its keys instead of closing it.
- `Overlay::seat(|s| Seat::Down(0.25))` lets a card stand anywhere: in the middle, a share down the screen, or `Seat::At(x, y)`. A press beside it closes it. Holding Super and dragging moves it, and `.on_move(..)` tells where to. `.on_super(..)` hears Super go down and up. `.draws_when(|s| number)` draws a heavy one again only when the number changes, not on every change of the state. `.known_as("launcher")` gives it another name for Hyprland's layer rules.
- `Input::on_leave(..)` runs when a field loses the keyboard. `ui.corner()` is where this surface sits on all screens together, and `Face::watches(x, y)` makes a face look at a point.
- Popups and overlays get a border, corners and a shadow. `.bare()` leaves them out.
- `.width(..)` fixes the width. The height always follows what is inside.

The second value a handler gets is `act`:

| Call | Does |
|---|---|
| `act.open(&S)` `act.close(&S)` `act.toggle(&S)` `act.close_all()` | popups and overlays |
| `act.lock()` `act.unlock()` | the lock screen |
| `act.copy("text")` | puts text on the clipboard |
| `act.focus("key")` | moves the keyboard to the part with that `.key(..)` |
| `act.quit()` | ends the shell |

### Lock screen

`Lock` only draws. Your handler decides when to call `act.unlock()`, so check the password before that. If the shell crashes, Hyprland keeps the session locked.

```rust
use kit::{Box, Input, LockNews, Node, Part, Secret, Shell, Ui, color, size};

#[derive(Default)]
struct Mine { word: Secret, note: String }

fn lock(s: &Mine, _: &mut Ui<Mine>) -> Node<Mine> {
    Box::layers().fill().color(color::BACKGROUND)
        .child(Input::secret("Password", &s.word, |s: &mut Mine| &mut s.word).focused().width(size::FIELD).on_submit(|s, act| {
            if s.word.read(is_right) { act.unlock() } else { s.note = "Wrong".into() }
            s.word.clear();
        }))
        .into()
}

fn is_right(word: &str) -> bool { word == "ask your own checker here" }

fn hear(shell: Shell<Mine>) -> Shell<Mine> {
    shell.on_lock(|s, news, _| match news {
        LockNews::Locked | LockNews::Unlocked => s.note.clear(),
        LockNews::Refused(why) => s.note = why,
        LockNews::Lost => s.note = "The lock was taken away".into(),
    })
}
```

A `Secret` never shows its text in a log and is wiped when cleared.

- `Lock::on_key(..)` hears every key before the parts do; answer `true` to keep it. `Lock::on_stir(..)` hears any key, move or press, so an idle lock can wake up.
- `Dots` draws the dots of a password: `.caret(..)`, `.picked(..)` when all is selected, `.readable(..)` to show the word, `.pops(..)` and `.motion(..)` for how they come and go.

## Parts

### Placing things

`Box` holds other parts: `Box::row()` side by side, `Box::column()` below each other, `Box::layers()` on top of each other.

```rust
use kit::{Box, Icon, Node, Part, Place, Text, color, icon, line, radius, size, space, text};

fn card() -> Node<()> {
    Box::column()
        .pad(space::MEDIUM).gap(space::SMALL)
        .color(color::RAISED).border(line::HAIR, color::RULE).radius(radius::MEDIUM)
        .width(size::FIELD)
        .child(Box::row().along(Place::Apart).child(Text::new("Title").style(text::HEADING)).child(Icon::new(icon::CHECK)))
        .children(["One", "Two"].map(Text::new))
        .into()
}
```

- `.gap` is the room between children, `.pad` `.pad_x` `.pad_y` `.pad_top` … the room around them.
- `.along(Place)` places children in the direction of the box, `.across(Place)` the other way. `Place` is `Start`, `Middle`, `End`, `Stretch` or `Apart` (first at the start, last at the end). `.center()` does both.
- `Box::around(before, middle, after)` keeps the middle in the middle, however wide the sides are.
- `.color` `.color_down(top, bottom)` `.border` `.radius` `.shadow` `.clip()` set the look.
- `.motion(motion::QUICK)` lets changes of color and size move instead of jump.

Every part, not only `Box`, also has:

| Call | Does |
|---|---|
| `.width` `.height` `.square` | a fixed size |
| `.fill()` `.fill_width()` `.fill_height()` | as large as the parent |
| `.width_share(0.5)` `.height_share(0.5)` | a share of the parent |
| `.grow()` `.shrink()` | take the room that is left, or give some up |
| `.least_width` `.most_width` `.least_height` `.most_height` | limits |
| `.hidden(true)` | takes the part out |
| `.alpha(alpha::GHOST)` | see-through |
| `.shift_x` `.shift_y` `.shift_up` | moves it without moving others |
| `.enter(Enter::FromRight, motion::SPRING)` | how it appears and leaves; without it a part is there at once |
| `.tip("text")` | a tip after a short rest of the pointer, or at once with the keys |
| `.key("name")` | a fixed name; give one to things in a list that can move or go |
| `.name("Name")` | what a screen reader says |

### Showing things

| Part | Use |
|---|---|
| `Text::new("..")` | `.style(text::TITLE)` `.color(..)` `.lines(2)` `.wrap()` `.across(Place::Middle)`; `.within(size::ICON)` makes it exactly that high with its capitals in the middle; `.motion(..)` fades its color; `.from_ink()` starts it at the first letter's own edge |
| `Icon::new(icon::SEARCH)` | `.size(..)` `.color(..)`; `Icon::glyph("..")` for a letter of the icon font; `.turned(true)` puts it upside down |
| `Image::new(&picture)` | `.cover()` fills and cuts, `.radius(..)`. Load once with `Picture::file(path, longest_side)` and keep it in the state |
| `Frame::new(part)` | the border, corners and shadow that popups have |
| `Scroll::down(part)` | `Scroll::across(part)`, `.stay_at_end()`, `.fade(space::LARGE)`, `.thumb()` shows a scroll bar while it moves, `.shows(row, size::ROW)` keeps that row in sight, `.on_scroll(..)` hears how far it is |
| `Drawer::new(open, part).shown()` | slides open to the height of what is inside and scrolls when that is more than `.most(size::PANEL)`; `None` when shut, so give it to `.children(..)` |
| `Passage::new(parts)` | long text in parts that can be picked with the mouse; `.on_pick(..)` gives the picked words |
| `Carousel::new(choice, tile)` | tilted tiles around the chosen one; a press or the wheel brings another to the middle |
| `Progress::new("Name", 0.4)` | `Progress::busy("Name")` when nobody knows how long |
| `Graph::new("Name", values)` | `.range(0.0, 1.0)` `.filled()` `.bars()` `.color(..)`; give it a `.height(..)` |

### Pressing and typing

```rust
use kit::{Box, Field, Input, Item, Menu, Node, Press, Slider, Switch, Tabs, Text};

struct Mine { volume: f32, wifi: bool, page: usize, name: Field }

fn controls(s: &Mine) -> Node<Mine> {
    Box::column()
        .child(Press::new("Mute", Box::row().child(Text::new("Mute")))
            .on_press(|s: &mut Mine, _| s.volume = 0.0)
            .on_wheel(|s, by, _| s.volume = (s.volume - by * 0.001).clamp(0.0, 1.0)))
        .child(Slider::new("Volume", s.volume).on_change(|s: &mut Mine, v, _| s.volume = v))
        .child(Switch::new("Wifi", s.wifi).on_change(|s: &mut Mine, on, _| s.wifi = on))
        .child(Tabs::new("Pages", s.page).tab("One").tab("Two").on_choose(|s: &mut Mine, i, _| s.page = i))
        .child(Input::new("Name", &s.name, |s: &mut Mine| &mut s.name).hint("Your name").on_submit(|s, _| s.name.clear()))
        .child(Menu::new("Actions")
            .item(Item::new("Copy").keys("Ctrl C").on_pick(|s: &mut Mine, act| act.copy(s.name.text())))
            .line()
            .item(Item::new("Delete").danger().on_pick(|s: &mut Mine, _| s.name.clear())))
        .into()
}
```

- The first value is a name. Screen readers say it and tests find the part by it.
- `Press` makes anything a button: `on_press`, `on_right`, `on_middle`, `on_hover`, `on_wheel` (every bit of movement), `on_notch` (whole wheel steps), `on_key`. `Press::chip(name, label, on)` is the ready-made one for bars.
- `Slider`: `.range(0.0, 100.0)`, `.step(5.0)`, `on_change` while it moves, `on_done` when it is let go.
- `Field::select_all()` selects everything in it.
- `Press::on_drag(..)` hears where the pointer is while it is held.
- `Press`, `Slider`, `Switch` and `Item` take `.off(true)`.
- `Input` shows a `Field` from your state: `.text()`, `.set("..")`, `.clear()`. `.focused()` gives it the keyboard when its surface opens.
- Everything works with Tab, the arrows and Enter without any work from you.

`Press::bare(name, inside)` draws nothing of its own. `.reach(space::TINY)` lets it be hit a little outside, `.on_double(..)` hears a double press.

`Input::on_stroke(..)` hears keys with Ctrl, Alt and Shift before the letters land, and `.ghost("..")` shows the rest of a word dimmed after the cursor. `Scroll::by_notch(size)` steps a size per wheel notch, `.near_end(3.0, ..)` tells when three screens or less are left, and `act.page(name, down, size)` pages it. `Text` can be `.cut_middle()`, made to `.fit(width, least)`, or `.shown_in("Font name")`.

### Long lists and search

`Choice` knows how many rows there are, which one is chosen and what the keys do. `List` and `Grid` draw it, and only build the rows you can see. `Search` types into a field while the arrows and Enter steer the list.

```rust
use kit::{Box, Choice, Field, List, Node, Part, Search, Text, size};

struct Mine { find: Field, at: usize, all: Vec<String> }

impl Mine {
    fn found(&self) -> Vec<String> { self.all.iter().filter(|a| a.contains(self.find.text())).cloned().collect() }
}

fn launcher(s: &Mine) -> Node<Mine> {
    let names = s.found();
    let rows = Choice::new("Apps", names.len(), s.at)
        .on_choose(|s: &mut Mine, i, _| s.at = i)
        .on_open(|s: &mut Mine, i, _| println!("start {}", s.found()[i]));
    Box::column()
        .child(Search::new("Find", &s.find, |s: &mut Mine| &mut s.find).focused().steers(&rows).on_change(|s, _| s.at = 0))
        .child(List::new(rows, move |_: &Mine, i| Text::new(names[i].clone()).into()).height(size::PANEL))
        .into()
}
```

- `on_choose` is told which row to mark, `on_open` which one was pressed or entered.
- A grid is `Grid::new(choice.columns(4), cell).cell(size::TILE, size::TILE)`.
- `.keyed_by(|s, i| ..)` gives rows a lasting name when the list can change its order.
- Give a list a height, or let it `.grow()`.

### Small helpers

- `Box::shake(turn, by, motion)` shakes once each time `turn` changes.
- `Text::tight()` makes the box exactly as high as the letters.
- `Picture::show(width, height, rgba)` puts new pixels in a picture that is already on screen, from any thread. `Picture::become_file(..)` does the same from a file.

### Pictures that move

`Shader` runs a shader from your theme. `Scene` builds on it for backgrounds: letters instead of pixels, one color, a glow.

```rust
use kit::{Cell, Cells, Letters, Node, Part, Scene, Shader, alpha, color, effect};

fn sky(letters: &Letters) -> Node<()> {
    Scene::moving(effect::DUSK, &[color::BACKGROUND, color::ACCENT])
        .ascii(letters, 60).tint(color::GOOD).bloom(alpha::GHOST, alpha::NONE)
        .fill().into()
}

fn still() -> Node<()> {
    Shader::new(effect::DUSK).color(color::BACKGROUND).color(color::ACCENT).fill().into()
}

fn drawn_by_you(letters: Letters) -> Node<()> {
    let cells = Cells::new(letters);
    cells.set(2, [0, 0, 0], &[Cell { letter: '#', ink: [255, 80, 0], back: None }, Cell { letter: '.', ink: [90, 90, 90], back: None }]);
    Scene::cells(&cells).fill().into()
}
```

- Make `Letters` once: `Letters::drawn(" .:-=+*#%@")`, darkest first, and keep it in the state.
- `.ascii(&letters, rows)` turns what is inside into letters. `.bloom(strength, above)` lets parts brighter than `above` glow.
- `Cells` is a screen of letters you fill yourself. Keep it in the state, clone it into a thread and call `.set(..)` there whenever you like.
- What moves costs power all the time. Stop it when nobody looks.

## Theme

A theme file changes the names it wants to and keeps the rest:

```toml
name = "mine"

[font]
sans = "Inter"

[color]
accent = "#ff8800"
rule = "text 20%"

[radius]
frame = 18

[new.color]
mail = "#5b8cff"

[new.size]
app = 48

[new.text]
clock = { size = 64, weight = 300 }

[new.icon]
bolt = "icons/bolt.svg"

[new.effect]
fog = "effects/fog.wgsl"
```

```rust,ignore
kit::theme!("theme.toml");

Text::new("09:41").style(text::CLOCK).color(color::MAIL)
Shell::new(..).theme(&THEMES[0])
```

- `kit::theme!` makes the modules `color`, `size`, `space`, `radius`, `line`, `alpha`, `text`, `motion`, `shadow`, `icon` and `effect`, with the names below and your own. Use these instead of the ones in `kit`.
- Changed names go under `[color]`, new ones under `[new.color]`. Any other name stops the build and tells you the closest one.
- A color is `#rrggbb`, another color's name, or either with a share: `"text 70%"`. In code, `color::TEXT.at(alpha::GHOST)`.
- `act.dress("[size]\nbar = 30")` changes theme values while the shell runs, for looks that come from settings.
- `Shell::text_edges(Edges::Colored)` draws letters with colored edges, sharper on most flat screens. `.plain_edges()` on a `Text` keeps that one gray.
- `size::ROW.times(6)` is six rows. There are no bare numbers for sizes.
- Several files, `kit::theme!("dark.toml", "light.toml")`, must have the same new names. Switch with `kit::theme::set(&THEMES[1])`.
- While you work, saving a theme or shader file shows the change at once.

| Kind | Names |
|---|---|
| color | `BACKGROUND` `SURFACE` `RAISED` `HOVER` `PRESSED` `RULE` `TEXT` `MUTED` `DIM` `CLEAR` `ACCENT` `ON_ACCENT` `DANGER` `WARNING` `GOOD` `FRAME_TOP` `FRAME_BOTTOM` `FRAME_EDGE` `FOCUS` `CARET` `SELECTION` `SHADE` |
| space | `NONE` `HAIR` `TINY` `SMALL` `MEDIUM` `LARGE` `HUGE` `PANEL` |
| size | `TRACK` `DOT` `KNOB` `ICON` `ICON_LARGE` `CONTROL` `BAR` `ROW` `TILE` `FIELD` `PANEL` `WINDOW` |
| radius | `NONE` `SMALL` `MEDIUM` `LARGE` `FRAME` `ROUND` |
| line | `HAIR` `THICK` `FRAME` |
| alpha | `DISABLED` `GHOST` `NONE` |
| text | `CAPTION` `BODY` `VALUE` `HEADING` `TITLE` `CODE` |
| motion | `NONE` `QUICK` `SMOOTH` `SPRING` |
| shadow | `CARD` `POPUP` |
| icon | `SEARCH` `CLOSE` `CHECK` `RIGHT` `DOWN` |
| effect | `DUSK` `BUSY` `LETTERS` `BLOOM` `TINT` |

A new `text` style takes `size`, `weight`, `font = "mono"` and `tabular = true`. A `motion` takes `ms` and either `bounce` or `curve = [x1, y1, x2, y2]`, a CSS curve. Colors fade only with a curve. A `shadow` takes `y`, `blur` and `color`.

### Your own shader

An effect is a WGSL file with one function:

```wgsl
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let wave = 0.5 + 0.5 * sin(u_rune.time + in.uv.x * 6.0);
    return rune_from_srgb(mix(u_rune.params[0], u_rune.params[1], wave));
}
```

`in.uv` runs from 0 to 1. `.color(..)` and `.values([..])` fill `u_rune.params` in the order you call them. Colors arrive as you wrote them in the theme; give your result to `rune_from_srgb`, which also handles transparency. `.picture(&p)` is read with `rune_tex0(in.uv)`. `Shader::over(effect, part)` runs over a part, read with `rune_sample(in.uv)`. `.moving()` makes `u_rune.time` run. `.eased([..], motion)` moves to new values, `.play(id, steps)` runs through several each time `id` changes, and `.beat(motion)` counts up once per beat and sleeps in between.

## Live data

Describe your data once. You get the types, made-up values for tests, and reading from a socket.

```rust,no_run
use kit::{Bar, Node, Shell, Text, Ui};
use source::{Fake, Link, Live, Source, json};

source::data! {
    pub parts Data { clock: Clock, sound: Sound }
    pub struct Clock { time: String }
    pub struct Sound { volume: f64 }
}

struct Mine { live: Live<Data>, link: Link }

const TOP: Bar<Mine> = Bar::new("bar", |s: &Mine, _: &mut Ui<Mine>| Text::new(s.live.data.clock.time.clone()).into());

fn louder(s: &mut Mine) { s.link.command("volume", json!(s.live.data.sound.volume + 0.1)) }

fn fake() -> Fake<Data> {
    Fake::new(Data { clock: Clock { time: "09:41".into() }, sound: Sound { volume: 0.5 } })
        .answer(|data, what, body| {
            if what != "volume" { return Err(format!("nothing answers {what}")) }
            data.sound.volume = body.as_f64().unwrap_or(0.0);
            Ok(json!(null))
        })
}

fn main() {
    run::start(Shell::new("mine", |remote| {
        let from = Source::pick(Source::<Data>::runtime_socket("mine.sock"), fake);
        Mine { live: Live::default(), link: run::feed(remote, from, |s: &mut Mine| &mut s.live) }
    }).bar(&TOP));
}
```

- `s.live.data` is the newest data, `s.live.up` says if the source is there, `s.live.trouble` what was wrong with the last message. A lost source is tried again by itself.
- `Source::pick` uses the socket on the desktop and the fake everywhere else. `Fake::sample()` fills every value by itself, `.every(time, ..)` changes them as time goes by.
- `s.link.command(target, body)` sends one command. `s.link.call(target, method, args, then)` waits for an answer.
- Keep the thinking in the source: sorting, filtering, saving. The shell draws and sends commands.

For something of your own, `remote.change` sets the state from any thread. Each call draws again, so only call it when something is new:

```rust,no_run
use kit::{Bar, Node, Shell, Text, Ui};
use std::{thread, time::Duration};

struct Mine { seconds: u32 }

const TOP: Bar<Mine> = Bar::new("bar", |s: &Mine, _: &mut Ui<Mine>| Text::new(format!("Up for {} s", s.seconds)).into());

fn main() {
    run::start(Shell::new("mine", |remote| {
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(1));
            remote.change(|s: &mut Mine, _| s.seconds += 1);
        });
        Mine { seconds: 0 }
    }).bar(&TOP));
}
```

`run::follow` is `run::feed` with one more function, called after every change, for state you work out from the data.

### What goes over the socket

One JSON object per line, both ways. `$XDG_RUNTIME_DIR/mine.sock` is what `runtime_socket("mine.sock")` opens. Your program listens there.

| Line | From | Means |
|---|---|---|
| `{"sync":true,"delta":true}` | shell | send me everything, then what changes |
| `{"rev":1,"clock":{"time":"09:41"},"sound":{"volume":0.5}}` | you | everything, at version 1 |
| `{"t":"delta","base":1,"rev":2,"clock":{"time":"09:42"}}` | you | only `clock` is new; `base` is the version before |
| `{"cmd":{"volume":0.6}}` | shell | a command |
| `{"call":{"target":"files","method":"list","args":{}}}` | shell | a question; answer in the order they came |
| `{"ok":true,"result":["a"]}` or `{"ok":false,"error":"why"}` | you | the answer to a question; `result` may be left out |

`examples/src/bin/tiny-daemon.rs` is a whole one in 50 lines.

## Run it

| Words | Does |
|---|---|
| none, or `desktop` | the real thing, on Hyprland |
| `sim` | a window with a pretend desktop |
| `shot FILE` | saves a picture |
| `measure` | draws while idle, time per frame, memory |

Add `--open NAME` to open a surface for the picture, `--size 1920x1200`, `--scale 1.25`, `--wallpaper FILE` or `--empty` for no pretend windows.

`my-shell call NAME` sends a word to the shell that is running. For a key, let Hyprland send it without starting a program: `hl.bind("SUPER + B", hl.dsp.event("my-shell NAME"))`. `Shell::on_call(|s, name, act| ..)` answers it with `Ok(())` or `Err(why)`.

## Test it

```rust
use kit::{Bar, Node, Press, Room, Shell, Ui};

#[derive(Default)]
struct Mine { presses: u32 }

const TOP: Bar<Mine> = Bar::new("bar", |_: &Mine, _: &mut Ui<Mine>| Press::chip("Count", "Count", false).on_press(|s: &mut Mine, _| s.presses += 1).into());

let mut s = run::headless(Shell::new("mine", |_| Mine::default()).bar(&TOP), Room::default(), 1.0);
s.press_name("button", "Count");
assert_eq!(s.state().presses, 1);
```

`press("key")`, `type_text("..")`, `key(Key::Enter)`, `move_to`, `wheel`, `open_named("surface")` and `change(|s| ..)` act. `state()`, `rect("key")`, `focused()`, `idle_draws(1.0)` and `shot()` look. A surface has the key `surface-NAME`. `wait(time, |s| ..)` waits for data.

## Check it

`cargo gate my-shell` in your folder looks at the code and at the running program. It stops you when

- a color, size or shader is written into the code instead of the theme
- two parts are nearly the same, and it names the one to use
- something draws while nothing changes, a frame is too slow, or it takes too much memory

`allowed.toml` holds the limits, and exceptions with their reason. `[limits]` is for a graphics card, `[software]` for a machine without one, where the processor draws:

```toml
allow = [{ rule = "copy", at = "src/main.rs#bar", why = "the two bars will grow apart" }]
```

The starter runs the checker from the folder beside it. In a folder of your own, install it with `cargo install --git https://github.com/yudome/dome check` and run `check my-shell`.

It also draws every surface at 1, 1.25, 1.5 and 2 times size and measures where the ink of each text and
icon really lands. If one sits a pixel off the middle of its box, the gate names the line
and stops (`rule = "askew"`). Center with `Box::center` and equal padding, never by pushing a part with
`shift_x`, `shift_y` or `shift_up`. The kit does the rest: letters are centered by their capital height,
icons and single symbols by their own ink, and all of it lands on whole pixels.

`cargo gate blame my-shell` lists every part by what it costs to draw, how often it draws again and how much memory it holds.

To use a shell every day, build it with `cargo build --profile ship --bin my-shell`. It takes minutes, and the program needs about 15 MB less memory.

## Examples

Run one from this folder with `cargo run -p examples --bin NAME -- sim`.

| Name | Shows |
|---|---|
| `panel` | a light bar with workspaces, sound, battery and a launcher |
| `dock` | a dock with running apps and notes that slide in |
| `night` | a background of letters, a bar on the left, graphs and a lock screen |
| `gallery` | every part in every state |
| `live` | data from a socket, with `tiny-daemon` |
