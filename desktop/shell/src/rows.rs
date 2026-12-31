use crate::{Dome, color, data::Row, launcher::{choose, hover, kill, pick, roll, shows}, look, pages, size, space, text};
use kit::{Box, Color, Icon, Image, Node, Part, Place, Press, Text};

pub fn hex(ink: &str, other: Color) -> Color { look::rgb(ink).map_or(other, Color::sample) }

pub fn nothing(s: &Dome) -> Node<Dome> {
    let rows = if s.launch.now.page.is_empty() && s.launch.now.mode != "clipboard" { 1 } else { shows(s) };
    Box::row().fill_width().center().height(size::LAUNCH_ROW.times(rows as u16)).pad_x(space::LAUNCH_PAD).child(Text::new(s.live.data.settings.launcher_empty.as_str()).style(text::LAUNCH).color(color::MUTED)).into()
}

pub fn list(s: &Dome) -> Node<Dome> {
    let l = &s.launch;
    if l.now.results.is_empty() { return nothing(s) }
    let full = !l.now.page.is_empty() || l.now.mode == "clipboard";
    let rows = l.now.results.iter().enumerate().skip(l.first).take(shows(s)).map(|(i, r)| {
        let on = i == l.at;
        let inside = match l.now.page.as_str() { "appearance/colors" => pages::colors(s, r), "appearance/fonts" => pages::font(s, r), _ => row(s, r, i, on) };
        let inside = inside.fill_width().height(size::LAUNCH_ROW).color(if on { color::HOVER } else { color::CLEAR });
        touch(r, i, inside)
    });
    Box::column().fill_width().height(size::LAUNCH_ROW.times(if full { shows(s) } else { l.now.results.len().min(shows(s)) } as u16)).children(rows).into()
}

fn touch(r: &Row, i: usize, inside: Box<Dome>) -> Press<Dome> {
    let page = r.stays;
    Press::bare(r.name.as_str(), inside).key(format!("row {i}")).pointer_only().on_notch(roll).on_point(move |s: &mut Dome, at, act| if !page { hover(s, i, at, act) }).on_press(move |s: &mut Dome, act| {
        if s.launch.at == i && s.launch.now.results.get(i).is_some_and(|r| r.kind == "proc") { return kill(s, i) }
        choose(s, i, act);
        pick(s, i, act);
    })
}

fn sign(s: &Dome, r: &Row) -> Node<Dome> {
    if r.kind == "kaomoji" { return Box::row().width(size::LAUNCH_FACE).height(size::LAUNCH_SLOT).child(Text::new(r.glyph.as_str()).style(text::LAUNCH_SIGN).fit(size::LAUNCH_FACE, size::LAUNCH_LEAST)).into() }
    let sign: Node<Dome> = match s.picture(&r.picture) {
        Some(p) => Image::new(&p).square(size::LAUNCH_ICON).into(),
        None if r.kind == "app" => Box::row().square(size::LAUNCH_ICON).color(color::SURFACE).into(),
        None => Icon::glyph(r.glyph.as_str()).size(size::LAUNCH_ICON).into(),
    };
    Box::row().center().square(size::LAUNCH_SLOT).child(sign).into()
}

fn row(s: &Dome, r: &Row, i: usize, on: bool) -> Box<Dome> {
    let set = &s.live.data.settings;
    let name = Text::new(r.name.as_str()).style(text::LAUNCH);
    let words = (if r.kind == "file" { Box::column().gap(space::LAUNCH_LINE) } else { Box::column() }).grow().child(name)
        .children((r.kind == "file").then(|| Text::new(r.detail.as_str()).style(text::LAUNCH_SMALL).cut_middle().color(if on { color::TEXT } else { color::LAUNCH_HINT })))
        .children((s.launch.now.mode == "emoji" && set.hints).then(|| Text::new(set.launcher_copy_hint.as_str()).style(text::LAUNCH_SMALL).color(color::MUTED)));
    let slot = i - s.launch.first + 1;
    let hint: Node<Dome> = if on { Icon::glyph(set.icon_return.as_str()).size(size::LAUNCH_ENTER).color(color::MUTED).into() } else if slot <= 9 { Text::new(format!("Alt{slot}")).style(text::LAUNCH_HINT).color(color::MUTED).across(Place::Middle).into() } else { Box::row().into() };
    let share = matches!(r.kind.as_str(), "proc" | "feature").then(|| Text::new(r.detail.as_str()).style(text::LAUNCH).color(if on { color::TEXT } else { color::MUTED }));
    Box::row().pad_left(space::LAUNCH_PAD).pad_right(space::LAUNCH_FAR).gap(space::LAUNCH_TEXT).child(sign(s, r)).child(words).child(share.map_or_else(|| Box::row().into(), Node::from))
        .child(Box::row().center().width(size::LAUNCH_ALT).children(set.hints.then_some(hint)))
}

pub fn apps(s: &Dome) -> Node<Dome> {
    let (l, set) = (&s.launch, &s.live.data.settings);
    let (wide, high) = (set.launcher_grid_columns.max(1), set.launcher_grid_rows.max(1));
    let all = Box::column().fill_width().height(size::APP_CELL_HIGH.times(high as u16));
    if l.now.results.is_empty() { return all.along(Place::Middle).child(nothing(s)).into() }
    let shown: Vec<(usize, &Row)> = l.now.results.iter().enumerate().skip(l.first).take(wide * high).collect();
    all.children(shown.chunks(wide).map(|line| Box::row().height(size::APP_CELL_HIGH).children(line.iter().map(|(i, r)| {
        let face: Node<Dome> = match s.photo(&r.picture) { Some(p) => Image::new(&p).square(size::APP_ICON).into(), None => Icon::glyph(r.glyph.as_str()).size(size::APP_SIGN).into() };
        let name = Text::new(r.name.as_str()).style(text::APP).lines(2).across(Place::Middle).width(size::APP_LABEL);
        let tile = Box::column().across(Place::Middle).width(size::APP_CELL).height(size::APP_CELL_HIGH).pad_top(space::APP_TOP).gap(space::LAUNCH_GAP).color(if *i == l.at { color::HOVER } else { color::CLEAR });
        touch(r, *i, tile.child(Box::row().center().square(size::APP_ICON).child(face)).child(name))
    })))).into()
}
