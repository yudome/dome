use crate::metrics::Stat;

pub const DEFAULT_CAPACITY: usize = 65_536;

pub struct Recorder {
    samples: Vec<f64>,
    capacity: usize,
    dropped: u64,
}

impl Recorder {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self { samples: Vec::with_capacity(capacity), capacity, dropped: 0 }
    }

    pub fn record(&mut self, value: f64) {
        if self.samples.len() < self.capacity {
            self.samples.push(value);
        } else {
            self.dropped += 1;
        }
    }

    pub fn samples(&self) -> &[f64] {
        &self.samples
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn stats(&self) -> Stats {
        let mut sorted = self.samples.clone();
        sorted.sort_unstable_by(f64::total_cmp);
        Stats::from_sorted(&sorted)
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub count: usize,
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

impl Stats {
    fn from_sorted(sorted: &[f64]) -> Self {
        Self {
            count: sorted.len(),
            p50: percentile(sorted, 0.50),
            p90: percentile(sorted, 0.90),
            p99: percentile(sorted, 0.99),
            max: sorted.last().copied().unwrap_or(0.0),
        }
    }

    pub fn get(&self, stat: Stat) -> f64 {
        match stat {
            Stat::P50 => self.p50,
            Stat::P90 => self.p90,
            Stat::P99 => self.p99,
            Stat::Max => self.max,
        }
    }
}

fn percentile(sorted: &[f64], quantile: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (quantile * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_nearest_rank() {
        let mut recorder = Recorder::with_capacity(100);
        for value in 1..=100 {
            recorder.record(value as f64);
        }
        let stats = recorder.stats();
        assert_eq!(stats.count, 100);
        assert_eq!(stats.p50, 50.0);
        assert_eq!(stats.p90, 90.0);
        assert_eq!(stats.p99, 99.0);
        assert_eq!(stats.max, 100.0);
    }

    #[test]
    fn stats_sort_unsorted_samples() {
        let mut recorder = Recorder::with_capacity(8);
        for value in [5.0, 1.0, 3.0, 2.0, 4.0] {
            recorder.record(value);
        }
        let stats = recorder.stats();
        assert_eq!(stats.p50, 3.0);
        assert_eq!(stats.p90, 5.0);
        assert_eq!(stats.p99, 5.0);
        assert_eq!(stats.max, 5.0);
    }

    #[test]
    fn single_and_empty() {
        let empty = Recorder::with_capacity(4).stats();
        assert_eq!(empty.count, 0);
        assert_eq!(empty.p99, 0.0);
        assert_eq!(empty.max, 0.0);

        let mut one = Recorder::with_capacity(4);
        one.record(7.0);
        let stats = one.stats();
        assert_eq!(stats.p50, 7.0);
        assert_eq!(stats.p99, 7.0);
        assert_eq!(stats.max, 7.0);
    }

    #[test]
    fn overflow_is_counted_not_stored() {
        let mut recorder = Recorder::with_capacity(4);
        for value in 0..10 {
            recorder.record(value as f64);
        }
        assert_eq!(recorder.len(), 4);
        assert_eq!(recorder.dropped(), 6);
        assert_eq!(recorder.stats().max, 3.0);
    }
}
