use std::{cell::RefCell, collections::HashMap, panic::Location, time::{Duration, Instant}};

#[derive(Clone, Debug, PartialEq)]
pub struct Cost { pub part: String, pub build_ms: f64, pub draw_ms: f64, pub redraws: u32, pub ram: i64, pub grows: i64 }

#[derive(Clone, Copy)]
pub(crate) struct Mark { kind: &'static str, at: &'static Location<'static> }

#[derive(Default)]
struct Row { name: String, time: Duration, redraws: u32, moves: u32, pictures: i64, parent: Option<usize>, merged: Option<usize>, seen: usize }

struct Book { rows: Vec<Row>, index: HashMap<(&'static str, u32, u32), usize>, keys: HashMap<String, usize>, last: Instant, hide: Option<usize>, stretch: u32, owners: Vec<Option<usize>>, drawing: bool }

thread_local! { static BOOK: RefCell<Option<Book>> = const { RefCell::new(None) }; }

fn with<R>(f: impl FnOnce(&mut Book) -> R) -> Option<R> { BOOK.with(|b| b.borrow_mut().as_mut().map(f)) }

impl Mark {
    pub(crate) fn kind(self) -> &'static str { self.kind }
    pub(crate) fn line(self) -> String { format!("{}:{}", self.at.file(), self.at.line()) }
    pub(crate) fn place(self) -> String { format!("{}:{}", self.at.file(), self.at.line()) + &format!(":{}", self.at.column()) }
    #[track_caller]
    pub(crate) fn new(kind: &'static str) -> Option<Mark> {
        let mark = Mark { kind, at: Location::caller() };
        with(|b| { if let Some(row) = b.row(mark) { b.charge(row) } });
        Some(mark)
    }
}

impl Book {
    fn row(&mut self, m: Mark) -> Option<usize> {
        if !self.drawing || m.at.file().contains("kit/src/") { return None }
        let next = self.rows.len();
        let row = *self.index.entry((m.at.file(), m.at.line(), m.at.column())).or_insert(next);
        if row == next { self.rows.push(Row { name: format!("{}:{} {}", m.at.file(), m.at.line(), m.kind), ..Row::default() }) }
        Some(row)
    }
    fn charge(&mut self, row: usize) {
        let now = Instant::now();
        self.rows[row].time += now - self.last;
        self.last = now;
        self.turn(Some(row));
    }
    fn turn(&mut self, row: Option<usize>) {
        if self.stretch == 0 { return }
        if let Some(o) = self.owners.get_mut(self.stretch as usize) { *o = row }
        self.stretch += 1;
        memory::owner(self.stretch);
    }
}

pub(crate) fn placed(mark: Option<Mark>, own: Option<&str>, e: rune::El) -> rune::El {
    let made = mark.and_then(|mark| with(|b| b.row(mark).map(|row| {
        b.charge(row);
        b.rows[row].seen += 1;
        if let Some(inner) = e.key_ref().and_then(|k| b.keys.get(k)).copied() && inner != row { b.rows[inner].merged = Some(row) }
        let key = own.map_or_else(|| format!("~{row}-{}", b.rows[row].seen), Into::into);
        b.keys.insert(key.clone(), row);
        (key, b.hide == Some(row))
    })).flatten());
    match made { Some((key, true)) => e.key(key).hidden(true), Some((key, false)) => e.key(key), None => e }
}

pub(crate) fn picture(mark: Option<Mark>, bytes: i64) { if let Some(mark) = mark { with(|b| if let Some(row) = b.row(mark) { b.rows[row].pictures = bytes }); } }

pub(crate) fn begin() { crate::level::begin(); with(|b| { b.drawing = true; b.last = Instant::now(); b.rows.iter_mut().for_each(|r| r.seen = 0); if b.stretch > 0 { b.stretch = 1; memory::owner(1) } }); }
pub(crate) fn end() { with(|b| { b.drawing = false; b.turn(None); memory::owner(0) }); }

pub(crate) fn later<R>(f: impl FnOnce() -> R) -> R {
    with(|b| { b.drawing = true; b.last = Instant::now(); if b.stretch > 0 { memory::owner(b.stretch) } });
    let out = f();
    end();
    out
}

pub(crate) fn start() { BOOK.with(|b| *b.borrow_mut() = Some(Book { rows: vec![], index: HashMap::new(), keys: HashMap::new(), last: Instant::now(), hide: None, stretch: 0, owners: vec![], drawing: false })) }
pub(crate) fn stop() { memory::owner(0); BOOK.with(|b| *b.borrow_mut() = None) }
pub(crate) fn hide(row: Option<usize>) { with(|b| b.hide = row); }
pub(crate) fn rows() -> usize { with(|b| b.rows.len()).unwrap_or(0) }
pub(crate) fn is_merged(row: usize) -> bool { with(|b| b.rows[row].merged.is_some()).unwrap_or(false) }
pub(crate) fn clear_time() { with(|b| b.rows.iter_mut().for_each(|r| r.time = Duration::ZERO)); }
pub(crate) fn times() -> Vec<f64> { with(|b| b.rows.iter().map(|r| r.time.as_secs_f64() * 1000.0).collect()).unwrap_or_default() }

fn chain(b: &Book, path: &str) -> Vec<usize> { path.split('/').filter_map(|k| b.keys.get(k)).copied().collect() }

pub(crate) fn painted(paths: &[String]) {
    with(|b| for p in paths { if let Some(row) = p.rsplit('/').find_map(|k| b.keys.get(k)).copied() { b.rows[row].redraws += 1 } });
}
pub(crate) fn moved(row: usize, times: u32) { with(|b| b.rows[row].moves = times); }
pub(crate) fn nest(paths: &[String]) { with(|b| for p in paths { if let [.., up, row] = chain(b, p)[..] && up != row { b.rows[row].parent = Some(up) } }); }

pub(crate) fn count_memory() { with(|b| if b.stretch == 0 { b.owners = vec![None; memory::MOST]; b.stretch = 1 }); }

pub(crate) fn kept() -> Vec<i64> {
    with(|b| {
        let mut all = vec![0; b.rows.len()];
        for (i, owner) in b.owners.iter().enumerate() { if let Some(row) = owner { all[*row] += memory::live(i) } }
        all
    }).unwrap_or_default()
}

pub(crate) fn costs(build: &[f64], whole: &[f64], kept: &[i64], grows: &[i64]) -> Vec<Cost> {
    with(|b| {
        let up = |mut row: usize| { while let Some(next) = b.rows[row].merged { row = next } row };
        let own = |all: &[f64], row: usize| all.get(row).copied().unwrap_or(0.0);
        let mut draw: Vec<f64> = (0..b.rows.len()).map(|r| own(whole, r)).collect();
        for (row, r) in b.rows.iter().enumerate() { if let Some(p) = r.parent && r.merged.is_none() { draw[up(p)] -= own(whole, row).max(0.0) } }
        let mut quiet = vec![false; b.rows.len()];
        for r in b.rows.iter().filter(|r| r.moves > 0) {
            let mut next = r.parent.map(up);
            while let Some(p) = next.filter(|p| !quiet[*p]) { quiet[p] = true; next = b.rows[p].parent.map(up) }
        }
        let moves = |i: usize| if quiet[i] { 0 } else { b.rows[i].moves };
        let mut out: Vec<Cost> = b.rows.iter().enumerate().map(|(i, r)| Cost { part: r.name.clone(), build_ms: 0.0, draw_ms: draw[i].max(0.0), redraws: r.redraws + moves(i), ram: r.pictures, grows: 0 }).collect();
        for i in 0..out.len() {
            let to = up(i);
            out[to].build_ms += own(build, i);
            out[to].ram += kept.get(i).copied().unwrap_or(0);
            out[to].grows += grows.get(i).copied().unwrap_or(0);
        }
        let mut i = 0;
        out.retain(|_| { i += 1; b.rows[i - 1].merged.is_none() });
        out.sort_by(|a, b| (b.build_ms + b.draw_ms).total_cmp(&(a.build_ms + a.draw_ms)));
        out
    }).unwrap_or_default()
}

#[cfg(not(feature = "blame"))]
mod memory {
    pub(crate) const MOST: usize = 1;
    pub(crate) fn owner(_: u32) {}
    pub(crate) fn live(_: usize) -> i64 { 0 }
}

#[cfg(feature = "blame")]
#[allow(unsafe_code)]
pub mod memory {
    use std::{alloc::{GlobalAlloc, Layout, System}, cell::Cell, sync::atomic::{AtomicI64, Ordering::Relaxed}};

    pub(crate) const MOST: usize = 1 << 16;
    static LIVE: [AtomicI64; MOST] = [const { AtomicI64::new(0) }; MOST];
    thread_local! { static OWNER: Cell<u32> = const { Cell::new(0) }; }

    pub(crate) fn owner(id: u32) { OWNER.set(if (id as usize) < MOST { id } else { 0 }) }
    pub(crate) fn live(id: usize) -> i64 { LIVE.get(id).map_or(0, |l| l.load(Relaxed)) }

    pub struct Counter;

    fn wider(l: Layout) -> Option<(Layout, usize)> {
        let head = l.align().max(16);
        Some((Layout::from_size_align(l.size().checked_add(head)?, head).ok()?, head))
    }

    unsafe impl GlobalAlloc for Counter {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let Some((wide, head)) = wider(l) else { return std::ptr::null_mut() };
            let start = unsafe { System.alloc(wide) };
            if start.is_null() { return start }
            let id = OWNER.try_with(Cell::get).unwrap_or(0);
            LIVE[id as usize].fetch_add(l.size() as i64, Relaxed);
            unsafe { let at = start.add(head); at.sub(4).cast::<u32>().write(id); at }
        }
        unsafe fn dealloc(&self, at: *mut u8, l: Layout) {
            let Some((wide, head)) = wider(l) else { return };
            unsafe {
                LIVE[at.sub(4).cast::<u32>().read() as usize].fetch_sub(l.size() as i64, Relaxed);
                System.dealloc(at.sub(head), wide)
            }
        }
    }
}
