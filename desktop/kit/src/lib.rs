#![doc = r#"
```
kit::theme!("tests/brand.toml", "tests/brand-blue.toml");
fn main() { let _ = (color::BRAND, color::ACCENT, icon::BOLT); }
```
```compile_fail
kit::theme!("tests/wrong-name.toml");
fn main() {}
```
```compile_fail
kit::theme!("tests/wrong-value.toml");
fn main() {}
```
```compile_fail
kit::theme!("tests/brand.toml", "tests/missing-name.toml");
fn main() {}
```
```compile_fail
kit::theme!("tests/brand.toml");
fn main() { let _ = color::BRNAD; }
```
```compile_fail
let _ = kit::Box::<()>::row().gap(12.0);
```
"#]
extern crate self as kit;

mod act;
pub mod blame;
mod board;
mod boxes;
mod carousel;
mod choice;
mod desk;
mod dots;
mod face;
mod field;
mod film;
mod frame;
mod glide;
mod graph;
mod level;
mod list;
mod symbol;
mod part;
mod passage;
mod picture;
mod press;
mod scene;
mod scroll;
mod search;
mod shader;
mod sim;
mod slider;
mod place;
mod reload;
mod stage;
mod surface;
mod switch;
mod tabs;
mod tip;
mod video;
mod walk;
mod words;
pub mod theme;

pub use act::{Act, Key, Ui};
pub use desk::start;
pub use board::Board;
pub use boxes::{Box, Place};
pub use carousel::Carousel;
pub use choice::Choice;
pub use dots::Dots;
pub use face::{Face, FaceMotion, Mood, Skin};
pub use frame::Frame;
pub use film::{Film, Still};
pub use graph::Graph;
pub use level::Askew;
pub use list::{Grid, List};
pub use field::{Field, Input, Secret};
pub use symbol::Icon;
pub use kit_macro::theme;
pub use part::{Enter, Node, Part};
pub use passage::Passage;
pub use picture::{Image, Picture};
pub use press::{Press, Pull};
pub use scene::{Cell, Cells, Letters, Scene};
pub use scroll::{Drawer, Scroll};
pub use search::Search;
pub use slider::{Progress, Slider};
pub use switch::Switch;
pub use tabs::{Item, Menu, Tabs};
pub use shader::Shader;
pub use sim::{Room, simulate};
pub use stage::{Shot, Stage};
pub use surface::{Stand, At, Calls, Edges, Bar, Layer, Lock, LockNews, Overlay, Popup, Remote, Screen, Screens, Seat, Shell, Side, Stroke, Surface};
pub use video::{Clip, Video};
pub use walk::Walk;
pub use words::{Run, Text};
pub use theme::{Alpha, Color, Effect, Glyph, Line, Motion, Radius, Shadow, Size, Source, Space, Style};
pub use tokens::*;

mod tokens {
    kit_macro::base!("theme.toml");
}
