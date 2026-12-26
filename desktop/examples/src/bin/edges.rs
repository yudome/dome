use kit::{Bar, Box, Node, Overlay, Part, Place, Popup, Press, Shell, Side, Text, Ui, color, radius, size, space, text};

const BOTTOM: Bar<()> = Bar::new("demo-bottom", bottom).side(Side::Bottom);
const LEFT: Bar<()> = Bar::new("demo-side", left).side(Side::Left).thick(size::CONTROL);
const RIGHT: Bar<()> = Bar::new("demo-far", right).side(Side::Right).thick(size::CONTROL);
const ABOVE: Popup<()> = Popup::new("demo-above", |_, _| Text::new("Above the bar").into()).width(size::FIELD);
const BESIDE: Popup<()> = Popup::new("demo-beside", |_, _| Text::new("Beside the bar").into()).width(size::FIELD);
const BEFORE: Popup<()> = Popup::new("demo-before", |_, _| Text::new("Before the bar").into()).width(size::FIELD);
const FULL: Overlay<()> = Overlay::new("demo-full", full).full();

fn chip(name: &str) -> Press<()> {
    Press::new(name, Box::row().pad(space::SMALL).center().radius(radius::SMALL).color(color::RAISED).child(Text::new(name)))
}

fn bottom(_: &(), _: &mut Ui<()>) -> Node<()> {
    Box::row().fill().color(color::SURFACE).along(Place::Apart).across(Place::Middle).child(chip("Full").on_press(|_, act| act.toggle(&FULL))).child(chip("Up").opens(&ABOVE)).into()
}

fn left(_: &(), _: &mut Ui<()>) -> Node<()> {
    Box::column().fill().color(color::SURFACE).across(Place::Middle).child(chip("In").opens(&BESIDE)).into()
}

fn right(_: &(), _: &mut Ui<()>) -> Node<()> {
    Box::column().fill().color(color::SURFACE).along(Place::End).across(Place::Middle).child(chip("Out").opens(&BEFORE)).into()
}

fn full(_: &(), _: &mut Ui<()>) -> Node<()> {
    Box::layers().fill().color(color::BACKGROUND).child(Text::new("Everything").style(text::TITLE)).into()
}

fn main() {
    run::start(Shell::new("edges", |_| ()).bar(&BOTTOM).bar(&LEFT).bar(&RIGHT).popup(&ABOVE).popup(&BESIDE).popup(&BEFORE).overlay(&FULL));
}
