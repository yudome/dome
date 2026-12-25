use crate::{Box, Node, Part, Text, act::Spot, color, line, radius, size, space, text};
use rune::{El, Tx, el};
use std::{cell::RefCell, time::Duration};

pub(crate) const REST: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tip { pub(crate) key: String, pub(crate) text: String, pub(crate) beside: bool }

#[derive(Clone, Debug)]
pub(crate) struct Owner { spot: Spot, beside: bool }

thread_local! {
    static OWNER: RefCell<Option<Owner>> = const { RefCell::new(None) };
    static NEWS: RefCell<Vec<(Spot, Tip, bool)>> = const { RefCell::new(vec![]) };
}

pub(crate) fn owner() -> Option<Owner> { OWNER.with(|o| o.borrow().clone()) }
pub(crate) fn own(owner: Option<Owner>) { OWNER.with(|o| *o.borrow_mut() = owner) }
pub(crate) fn drawing(spot: &Spot, beside: bool) { own(Some(Owner { spot: spot.clone(), beside })) }

pub(crate) fn news(spot: &Spot, now: &mut Option<Tip>) -> bool {
    let before = now.clone();
    NEWS.with(|n| n.borrow_mut().retain(|(at, tip, on)| {
        if at != spot { return true }
        if *on { *now = Some(tip.clone()) } else if now.as_ref() == Some(tip) { *now = None }
        false
    }));
    *now != before
}

pub(crate) fn watch(e: El, key: &str, text: String) -> El {
    let Some(Owner { spot, beside }) = owner() else { return e };
    let tip = Tip { key: format!("tip-{key}"), text: text.clone(), beside };
    let mark = tip.key.clone();
    let tell = move |on: bool, tx: &mut Tx| {
        NEWS.with(|n| n.borrow_mut().push((spot.clone(), tip.clone(), on)));
        tx.wake_after(Duration::ZERO);
    };
    let by_keys = tell.clone();
    e.description(text)
        .on_focus_change_any(move |on, tx| if !on || tx.focus_visible() { by_keys(on, tx) })
        .child(el().key(mark).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_hover_change_any(tell).hover_delays(REST, Duration::ZERO))
}

pub(crate) fn bubble<S>(text: &str) -> Node<S> {
    Box::row().pad_x(space::SMALL).pad_y(space::TINY).color(color::RAISED).border(line::HAIR, color::RULE).radius(radius::SMALL)
        .child(Text::new(text).style(text::CAPTION).wrap().most_width(size::FIELD)).into()
}
