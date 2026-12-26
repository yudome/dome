use crate::blame::Mark;
use rune::El;
use std::{cell::RefCell, collections::{HashMap, HashSet}};

#[derive(Clone, Debug, PartialEq)]
pub struct Askew { pub part: String, pub what: String }

#[derive(Clone, Copy, Default)]
pub(crate) struct Frame { pub painted: bool, pub along: bool, pub across: bool, pub column: bool, pub layers: bool }

#[derive(Clone)]
struct Seen { part: String, leaf: bool, solid: bool, frame: Frame }

#[derive(Default)]
struct Book { all: HashMap<String, Seen>, count: usize, ghost: Option<String> }

thread_local! { static BOOK: RefCell<Option<Book>> = const { RefCell::new(None) }; }

pub(crate) fn start() { BOOK.with(|b| *b.borrow_mut() = Some(Book::default())) }
pub(crate) fn stop() { BOOK.with(|b| *b.borrow_mut() = None) }
pub(crate) fn begin() { BOOK.with(|b| if let Some(b) = b.borrow_mut().as_mut() { b.count = 0; b.all.clear() }) }
pub(crate) fn ghost(key: Option<String>) { BOOK.with(|b| if let Some(b) = b.borrow_mut().as_mut() { b.ghost = key }) }

pub(crate) fn sample(text: String) -> String {
    let on = BOOK.with(|b| b.borrow().is_some());
    if on && text.contains(char::is_alphanumeric) { text.chars().map(|c| if c.is_whitespace() { c } else { 'H' }).collect() } else { text }
}

pub(crate) fn placed(mark: Option<Mark>, own: Option<&str>, frame: Option<Frame>, e: El) -> El {
    BOOK.with(|b| {
        let mut b = b.borrow_mut();
        let (Some(b), Some(mark)) = (b.as_mut(), mark) else { return e };
        b.count += 1;
        let inner = e.key_ref().and_then(|k| b.all.get(k)).cloned();
        let key = own.map_or_else(|| format!("={}", b.count), Into::into);
        let (leaf, plain) = (matches!(mark.kind(), "Text" | "Icon"), matches!(mark.kind(), "Box" | "Press"));
        let frame = frame.or(inner.as_ref().map(|i| i.frame)).unwrap_or_default();
        b.all.insert(key.clone(), Seen { part: format!("{} {}", mark.line(), mark.kind()), leaf, solid: !leaf && !plain, frame });
        let hide = b.ghost.as_ref() == Some(&key);
        let e = e.key(key);
        if leaf { e.opacity(if hide { 0.0 } else { 1.0 }).opacity_motion(rune::Spring::NONE) } else { e }
    })
}

pub(crate) struct Leaf { pub key: String, pub ink: [f32; 4] }

pub(crate) fn leaves(paths: &[String]) -> Vec<String> {
    let mut once = HashSet::new();
    BOOK.with(|b| b.borrow().as_ref().map_or_else(Vec::new, |b| paths.iter().filter_map(|p| p.rsplit('/').next()).filter(|k| b.all.get(*k).is_some_and(|s| s.leaf) && once.insert(k.to_string())).map(Into::into).collect()))
}

const NEAR: f32 = 3.0;
const FAIR: f32 = 0.9;

pub(crate) fn judge(paths: &[String], leaves: &[Leaf], rect: impl Fn(&str) -> Option<[f32; 4]>, scale: f32) -> Vec<Askew> {
    BOOK.with(|b| {
        let b = b.borrow();
        let Some(b) = b.as_ref() else { return vec![] };
        let mut inside: HashMap<&str, (HashSet<&str>, bool)> = HashMap::new();
        for p in paths {
            let chain: Vec<&str> = p.split('/').filter(|k| b.all.contains_key(*k)).collect();
            let Some((last, up)) = chain.split_last() else { continue };
            let me = &b.all[*last];
            for (i, k) in up.iter().enumerate() {
                let own = inside.entry(k).or_default();
                if me.leaf { own.0.insert(last); }
                own.1 |= me.solid || up[i + 1..].iter().chain([last]).any(|k| b.all[*k].frame.painted);
            }
        }
        let mut out: Vec<Askew> = vec![];
        for (key, (kids, mixed)) in inside {
            let me = &b.all[key];
            let mine: Vec<&Leaf> = leaves.iter().filter(|l| kids.contains(l.key.as_str())).collect();
            let Some([x, y, w, h]) = rect(key).filter(|_| !mine.is_empty()) else { continue };
            let [left, top, right, bottom] = [x, y, x + w, y + h].map(|v| if me.frame.painted { (v * scale).round() } else { v * scale });
            let f = me.frame;
            let one_line = mine.iter().all(|a| mine.iter().all(|c| a.ink[1] < c.ink[3] && c.ink[1] < a.ink[3]));
            let mut say = |part: &str, off: f32, one: &str, other: &str| out.push(Askew { part: part.into(), what: format!("is {:.1} px too far {} inside {} ({key}) at scale {scale}", off.abs(), if off > 0.0 { one } else { other }, me.part) });
            let middle_down = if f.column { f.along } else { f.across };
            if one_line && (f.painted || middle_down) {
                for l in &mine {
                    let off = ((l.ink[1] - top) - (bottom - l.ink[3])) / 2.0;
                    if off.abs() > FAIR && (off.abs() <= NEAR * scale) { say(&b.all[&l.key].part, off, "down", "up") }
                }
            }
            let middle_across = if f.column { f.across } else { f.along };
            if middle_across && !mixed && (!f.layers || mine.len() == 1) && kids.len() == mine.len() {
                let (from, to) = mine.iter().fold((f32::MAX, f32::MIN), |a, l| (a.0.min(l.ink[0]), a.1.max(l.ink[2])));
                let off = ((from - left) - (right - to)) / 2.0;
                if off.abs() > FAIR && to - from <= right - left { say(&b.all[&mine[0].key].part, off, "right", "left") }
            }
        }
        out.sort_by(|a, b| a.part.cmp(&b.part));
        out.dedup_by(|a, b| a.part == b.part);
        out
    })
}
