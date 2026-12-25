use crate::{Act, Color, Node, Style, act::Held, color, part::{Slot, col, part}, text};
use rune::{SelectedText, SelectionStyle, Tx};
use std::rc::Rc;

type Picked<S> = Rc<dyn Fn(&mut S, String, &mut Act)>;

pub struct Passage<S> { slot: Slot, parts: Vec<(String, String)>, style: Style, color: Color, picked: Option<Picked<S>> }
part!(Passage<S>);

impl<S: 'static> Passage<S> {
    #[track_caller]
    pub fn new(parts: impl IntoIterator<Item = (String, String)>) -> Self { Self { slot: Slot::new("Passage"), parts: parts.into_iter().collect(), style: text::BODY, color: color::TEXT, picked: None } }
    pub fn style(mut self, s: Style) -> Self { self.style = s; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }
    pub fn on_pick(mut self, f: impl Fn(&mut S, String, &mut Act) + 'static) -> Self { self.picked = Some(Rc::new(f)); self }
}

fn key(part: usize) -> String { format!("part {part}") }

fn join<'a>(picked: impl Iterator<Item = (Option<&'a str>, &'a str)>, tails: &[String]) -> String {
    let all: Vec<_> = picked.collect();
    all.iter().enumerate().fold(String::new(), |mut out, (i, (at, text))| {
        out.push_str(text);
        let part = at.and_then(|k| k.strip_prefix("part ")?.parse::<usize>().ok());
        if i + 1 < all.len() && let Some(tail) = part.and_then(|p| tails.get(p)) { out.push_str(tail) }
        out
    })
}

fn joined(texts: &[SelectedText], tails: &[String]) -> String { join(texts.iter().map(|t| (t.key.as_deref(), t.text.as_str())), tails) }

impl<S: 'static> From<Passage<S>> for Node<S> {
    fn from(p: Passage<S>) -> Self {
        let font = p.style.font();
        let (bodies, tails): (Vec<_>, Vec<_>) = p.parts.into_iter().unzip();
        let tails = Rc::new(tails);
        let look = SelectionStyle::new(color::SELECTION.paint()).ink(color::SELECTED.paint());
        let copied = tails.clone();
        let mut e = col().items_stretch().w_full().max_w_full().selection_group(true).preserve_focus_on_press(true).selection_style(look).selection_copy(move |all| Some(joined(all.texts(), &copied)));
        if let Some(f) = p.picked { e = e.on_selection_change(move |h: &mut Held<S>, change, tx: &mut Tx| { let text = change.selection().map_or_else(String::new, |all| joined(all.texts(), &tails)); h.run(tx, |s, act| f(s, text, act)) }) }
        Node::new(p.slot.put(e).children(bodies.into_iter().enumerate().map(|(i, body)| rune::text(body).font(font).color(p.color.paint()).wrap().selection_style(look).selectable(true).cursor(rune::Cursor::Default).preserve_focus_on_press(true).w_full().key(key(i)))))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parts_join_with_their_own_tails() {
        let tails = ["".to_string(), "\n".to_string(), "\n".to_string()];
        assert_eq!(super::join([(Some("part 0"), "ab"), (Some("part 1"), "cd"), (Some("part 2"), "e")].into_iter(), &tails), "abcd\ne");
    }
}
