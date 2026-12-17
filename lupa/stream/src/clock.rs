use std::cell::Cell;

pub trait Clock {
    fn now_ns(&self) -> u64;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ns(&self) -> u64 {
        lupa_core::clock::now_ns()
    }
}

#[derive(Debug, Default)]
pub struct ManualClock {
    now: Cell<u64>,
}

impl ManualClock {
    pub fn new(now_ns: u64) -> Self {
        Self {
            now: Cell::new(now_ns),
        }
    }

    pub fn set(&self, now_ns: u64) {
        self.now.set(now_ns);
    }

    pub fn advance(&self, delta_ns: u64) -> u64 {
        let next = self.now.get().saturating_add(delta_ns);
        self.now.set(next);
        next
    }
}

impl Clock for ManualClock {
    fn now_ns(&self) -> u64 {
        self.now.get()
    }
}
