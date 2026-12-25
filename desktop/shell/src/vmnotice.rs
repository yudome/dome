use crate::{Dome, agent, color, data::Note, effect, motion, panel, radius, size, space, text};
use kit::{Act, Board, Box, Node, Overlay, Part, Press, Shader, Text, Ui};
use source::json;
use std::time::Duration;

pub const VM: Overlay<Dome> = Overlay::new("vm-notice", notice).full().motion(motion::NONE).quiet();

#[derive(Default)]
pub struct Drop { note: Option<Note>, turn: u64, leaving: bool }

pub fn show(s: &mut Dome, note: Note, act: &mut Act) {
    if s.vm.note.is_none() || s.vm.leaving { s.vm.turn += 1 }
    (s.vm.leaving, s.vm.note) = (false, Some(note.clone()));
    act.open(&VM);
    if note.urgent { return }
    let stays = if note.timeout > 0 { note.timeout } else { s.live.data.settings.notify_timeout };
    s.far.after(Duration::from_millis(stays), move |s, _| if s.vm.note.as_ref() == Some(&note) { leave(s, false) });
}

fn leave(s: &mut Dome, dismiss: bool) {
    let Some(note) = s.vm.note.as_ref().filter(|_| !s.vm.leaving) else { return };
    if dismiss { s.link.command("notifications", json!({ "dismiss": note.id })) }
    s.vm.leaving = true;
    s.vm.turn += 1;
    let turn = s.vm.turn;
    s.far.after(Duration::from_millis(s.live.data.settings.liquid_out_ms), move |s, act| if s.vm.turn == turn { s.vm.note = None; act.close(&VM) });
}

fn notice(s: &Dome, ui: &mut Ui<Dome>) -> Node<Dome> {
    let Some(note) = &s.vm.note else { return Node::empty() };
    let set = &s.live.data.settings;
    let name = match note.app_name.as_str() { "claude" => "Claude", "opencode" => "OpenCode", "codex" => "Codex", other => other };
    let pad = 2.0 * (set.notify_padding + set.gaps_out);
    let most = (set.notify_width - pad).max(set.liquid_icon_box);
    let wide = ui.room(name, text::LABEL, most).0.max(ui.room(&note.body, text::CAPTION, most).0).clamp(set.liquid_icon_box, most) + pad;
    let across = set.liquid_icon_box - 2.0 * set.gaps_in;
    let sign = Box::row().center().square(size::LIQUID).radius(radius::LIQUID).color(color::RAISED).children(agent::logo(s, ui, &note.app_name, size::LIQUID_SIGN, across));
    let line = |tall, words: Text| Box::row().center().height(tall).child(words);
    let words = Box::column().grow().pad_x(space::LIQUID).pad_y(space::LOCK_GAP).gap(space::LOCK_GAP).child(Box::row().center().child(sign)).child(line(size::LABEL, panel::label(name))).child(line(size::CAPTION, Text::new(note.body.as_str()).style(text::CAPTION).color(color::MUTED)));
    let inside = Box::row().fill().child(Box::row().width(size::LIQUID_SLOPE)).child(words);
    let (turn, to, way) = if !ui.here() { (0, 0.0, motion::NONE) } else if s.vm.leaving { (s.vm.turn, 0.0, motion::LIQUID_OUT) } else { (s.vm.turn, 1.0, motion::LIQUID_IN) };
    let drop = Shader::over::<Dome>(effect::LIQUID, inside).color(color::GLASS).values([set.liquid_slope, 0.0, 0.0, 0.0]).play(turn, vec![([to, 0.0, 0.0, 0.0], way)]).key("liquid").fill();
    let (long, tall) = (set.liquid_slope + wide, set.liquid_icon_box + 4.0 * set.gaps_in + size::LABEL.px() + size::CAPTION.px());
    let edge = if set.bar_floating { set.gaps_out } else { 0.0 };
    let press = Press::bare(name, Box::row().fill().child(drop)).pointer_only().fill().key("vm notice").on_press(|s: &mut Dome, _| leave(s, true));
    Board::new().over([ui.screen().width - edge - long, size::BAR.px(), long, tall], press).fill().into()
}
