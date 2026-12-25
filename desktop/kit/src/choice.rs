use crate::{Act, Key, act::Held};
use rune::Tx;
use std::{borrow::Cow, rc::Rc};

type Pick<S> = Rc<dyn Fn(&mut S, usize, &mut Act)>;
type Keys<S> = Rc<dyn Fn(&S, usize) -> String>;

const PAGE: usize = 8;

#[derive(Debug, PartialEq)]
enum Step { To(usize), Open(usize) }

pub struct Choice<S> { pub(crate) name: String, pub(crate) count: usize, pub(crate) chosen: Option<usize>, pub(crate) columns: usize, choose: Option<Pick<S>>, open: Option<Pick<S>>, keys: Option<Keys<S>> }

impl<S> Clone for Choice<S> {
    fn clone(&self) -> Self { Self { name: self.name.clone(), choose: self.choose.clone(), open: self.open.clone(), keys: self.keys.clone(), ..*self } }
}

impl<S: 'static> Choice<S> {
    pub fn new(name: impl Into<String>, count: usize, chosen: impl Into<Option<usize>>) -> Self {
        Self { name: name.into(), count, chosen: chosen.into().filter(|c| *c < count), columns: 1, choose: None, open: None, keys: None }
    }
    pub fn columns(mut self, n: usize) -> Self { self.columns = n.max(1); self }
    pub fn on_choose(mut self, f: impl Fn(&mut S, usize, &mut Act) + 'static) -> Self { self.choose = Some(Rc::new(f)); self }
    pub fn on_open(mut self, f: impl Fn(&mut S, usize, &mut Act) + 'static) -> Self { self.open = Some(Rc::new(f)); self }
    pub fn keyed_by(mut self, f: impl Fn(&S, usize) -> String + 'static) -> Self { self.keys = Some(Rc::new(f)); self }

    pub(crate) fn scope(&self) -> String { format!("choice-{}", self.name) }
    pub(crate) fn key_of(&self, s: &S, i: usize) -> Cow<'static, str> { self.keys.as_ref().map_or_else(|| format!("row-{i}"), |f| f(s, i)).into() }

    fn step(&self, key: &Key, typing: bool) -> Option<Step> {
        let last = self.count.checked_sub(1)?;
        let (row, wide) = (self.columns, self.columns > 1);
        let Some(at) = self.chosen else { return matches!(key, Key::Up | Key::Down).then_some(Step::To(0)) };
        let down = |by: usize| if at + by <= last { at + by } else if at / row < last / row { last } else { at };
        let up = |by: usize| if at >= by { at - by } else { at % row };
        Some(Step::To(match key {
            Key::Down => down(row),
            Key::Up => up(row),
            Key::PageDown => down(row * PAGE),
            Key::PageUp => up(row * PAGE),
            Key::Right if wide => (at + 1).min(last),
            Key::Left if wide => at.saturating_sub(1),
            Key::Home if !typing => 0,
            Key::End if !typing => last,
            Key::Enter if self.open.is_some() => return Some(Step::Open(at)),
            _ => return None,
        }))
    }

    pub(crate) fn steer(&self, held: &mut Held<S>, key: &Key, typing: bool, tx: &mut Tx) -> bool {
        match self.step(key, typing) {
            Some(Step::To(i)) => {
                if self.chosen != Some(i) { held.run(tx, |s, act| self.choose(s, i, act)) }
                tx.scroll_into_view_in(self.scope(), self.key_of(held.state.get(), i));
            }
            Some(Step::Open(i)) => held.run(tx, |s, act| self.open(s, i, act)),
            None => return false,
        }
        true
    }
    pub(crate) fn choose(&self, s: &mut S, i: usize, act: &mut Act) { if let Some(f) = &self.choose { f(s, i, act) } }
    pub(crate) fn open(&self, s: &mut S, i: usize, act: &mut Act) { if let Some(f) = &self.open { f(s, i, act) } }
    pub(crate) fn press(&self, s: &mut S, i: usize, act: &mut Act) { self.choose(s, i, act); self.open(s, i, act) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(count: usize, chosen: usize, columns: usize) -> Choice<()> { Choice::new("c", count, chosen).columns(columns).on_open(|_, _, _| {}) }

    #[test]
    fn keys_walk_a_list_and_stop_at_its_ends() {
        let to = |c: Choice<()>, k: Key| c.step(&k, false);
        assert_eq!(to(at(20, 3, 1), Key::Down), Some(Step::To(4)));
        assert_eq!(to(at(20, 19, 1), Key::Down), Some(Step::To(19)));
        assert_eq!(to(at(20, 0, 1), Key::Up), Some(Step::To(0)));
        assert_eq!(to(at(20, 15, 1), Key::PageDown), Some(Step::To(19)));
        assert_eq!(to(at(20, 5, 1), Key::PageUp), Some(Step::To(0)));
        assert_eq!(to(at(20, 5, 1), Key::End), Some(Step::To(19)));
        assert_eq!(to(at(20, 5, 1), Key::Enter), Some(Step::Open(5)));
        assert_eq!(to(at(20, 5, 1), Key::Right), None);
        assert_eq!(at(20, 5, 1).step(&Key::Home, true), None);
        assert_eq!(to(Choice::new("c", 3, None), Key::Down), Some(Step::To(0)));
        assert_eq!(to(Choice::new("c", 0, 0), Key::Down), None);
    }

    #[test]
    fn keys_walk_a_grid_and_keep_the_column() {
        let to = |chosen, k: Key| at(10, chosen, 4).step(&k, false);
        assert_eq!(to(1, Key::Down), Some(Step::To(5)));
        assert_eq!(to(7, Key::Down), Some(Step::To(9)));
        assert_eq!(to(9, Key::Down), Some(Step::To(9)));
        assert_eq!(to(6, Key::Up), Some(Step::To(2)));
        assert_eq!(to(2, Key::Up), Some(Step::To(2)));
        assert_eq!(to(3, Key::Right), Some(Step::To(4)));
        assert_eq!(to(9, Key::PageUp), Some(Step::To(1)));
    }
}
