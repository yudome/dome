use rustix::time::{ClockId, clock_gettime};

pub fn now_ns() -> u64 {
    let ts = clock_gettime(ClockId::Monotonic);
    (ts.tv_sec as u64) * 1_000_000_000 + ts.tv_nsec as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn monotonic_and_advances() {
        let first = now_ns();
        let second = now_ns();
        assert!(second >= first);
        thread::sleep(Duration::from_millis(2));
        let third = now_ns();
        assert!(third > second);
        assert!(third - second >= 1_000_000);
    }
}
