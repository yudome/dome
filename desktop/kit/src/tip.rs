use crate::{Box, Node, Part, Text, act::Spot, color, line, radius, size, space, text};
use rune::{El, Tx};
use crate::part::el;
use std::{cell::RefCell, time::{Duration, Instant}};

const SETTLED: Duration = Duration::from_millis(300);
pub(crate) const REST: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq)]
enum Now { Shown, Left, Pressed }

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tip { pub(crate) key: String, pub(crate) text: String, pub(crate) beside: bool }

#[derive(Clone, Debug)]
pub(crate) struct Owner { spot: Spot, beside: bool }

thread_local! {
    static OWNER: RefCell<Option<Owner>> = const { RefCell::new(None) };
    static NEWS: RefCell<Vec<(Spot, Tip, Now)>> = const { RefCell::new(vec![]) };
    static PRESSED: RefCell<Option<(Spot, String, Instant)>> = const { RefCell::new(None) };
}

pub(crate) fn owner() -> Option<Owner> { OWNER.with(|o| o.borrow().clone()) }
pub(crate) fn spot() -> Option<Spot> { OWNER.with(|o| o.borrow().as_ref().map(|o| o.spot.clone())) }
pub(crate) fn own(owner: Option<Owner>) { OWNER.with(|o| *o.borrow_mut() = owner) }
pub(crate) fn drawing(spot: &Spot, beside: bool) { own(Some(Owner { spot: spot.clone(), beside })) }

pub(crate) fn news(spot: &Spot, now: &mut Option<Tip>) -> bool {
    let before = now.clone();
    NEWS.with(|n| n.borrow_mut().retain(|(at, tip, what)| {
        if at != spot { return true }
        if *what == Now::Shown && !muted(at, tip) { *now = Some(tip.clone()) } else if *what != Now::Shown && now.as_ref() == Some(tip) { *now = None }
        false
    }));
    *now != before
}

fn muted(spot: &Spot, tip: &Tip) -> bool {
    PRESSED.with(|p| {
        let same = p.borrow().as_ref().is_some_and(|(at, key, _)| at == spot && *key == tip.key);
        if !same { *p.borrow_mut() = None }
        same
    })
}

fn tell(spot: &Spot, tip: &Tip, what: Now, at: Instant) {
    PRESSED.with(|p| {
        let mut p = p.borrow_mut();
        match what {
            Now::Pressed => *p = Some((spot.clone(), tip.key.clone(), at)),
            Now::Left if p.as_ref().is_some_and(|(on, key, since)| on == spot && *key == tip.key && at.duration_since(*since) > SETTLED) => *p = None,
            _ => {}
        }
    });
    NEWS.with(|n| n.borrow_mut().push((spot.clone(), tip.clone(), what)));
}

pub(crate) fn watch(e: El, key: &str, text: String) -> El {
    let Some(Owner { spot, beside }) = owner() else { return e };
    let tip = Tip { key: format!("tip-{key}"), text: text.clone(), beside };
    let mark = tip.key.clone();
    let say = move |what: Now, tx: &mut Tx| {
        tell(&spot, &tip, what, Instant::now());
        tx.wake_after(Duration::ZERO);
    };
    let (by_keys, by_press) = (say.clone(), say.clone());
    let went = |on: bool| if on { Now::Shown } else { Now::Left };
    e.description(text)
        .on_focus_change_any(move |on, tx| if !on || tx.focus_visible() {
            if on { PRESSED.with(|p| *p.borrow_mut() = None) }
            by_keys(went(on), tx)
        })
        .on_pressing_change_any(move |on, tx| if on { by_press(Now::Pressed, tx) })
        .child(el().key(mark).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_hover_change_any(move |on, tx| say(went(on), tx)).hover_delays(REST, Duration::ZERO))
}

pub(crate) fn bubble<S>(text: &str) -> Node<S> {
    Box::row().pad_x(space::SMALL).pad_y(space::TINY).color(color::RAISED).border(line::HAIR, color::RULE).radius(radius::SMALL)
        .child(Text::new(text).style(text::CAPTION).wrap().most_width(size::FIELD)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Screen;

    #[test]
    fn a_pressed_item_keeps_quiet_until_the_pointer_really_leaves() {
        let spot = Spot { name: "bar", screen: Screen { name: "a".into(), x: 0.0, y: 0.0, width: 100.0, height: 100.0, scale: 1.0 } };
        let tip = |key: &str| Tip { key: key.into(), text: key.into(), beside: false };
        let (from, a, b) = (Instant::now(), tip("a"), tip("b"));
        let mut now = None;
        let mut say = |t: &Tip, what, ms| { tell(&spot, t, what, from + Duration::from_millis(ms)); news(&spot, &mut now); now.clone() };
        assert_eq!(say(&a, Now::Shown, 0), Some(a.clone()));
        assert_eq!(say(&a, Now::Pressed, 100), None);
        assert_eq!(say(&a, Now::Left, 150), None);
        assert_eq!(say(&a, Now::Shown, 700), None);
        assert_eq!(say(&a, Now::Left, 2000), None);
        assert_eq!(say(&a, Now::Shown, 3000), Some(a.clone()));
        assert_eq!(say(&a, Now::Pressed, 3100), None);
        assert_eq!(say(&b, Now::Shown, 3700), Some(b.clone()));
    }
}
