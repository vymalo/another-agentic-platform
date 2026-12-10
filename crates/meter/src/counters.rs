//! Where the meter counts what it does: a seam (AD-020) the composition root fills with its own registry.

/// The counters the meter bumps. `aap-controller`'s `Metrics` implements it, so the meter's series are in the
/// operator's own scrape; the names are in [`crate::metric`].
pub trait Counters: Send + Sync {
    /// Add one to the series `series{labels}`.
    fn inc(&self, series: &'static str, labels: &[(&str, &str)]);

    /// Add `n` to the series `series{labels}`. Adding 0 makes no series.
    fn add(&self, series: &'static str, labels: &[(&str, &str)], n: u64);
}

/// Counters kept in memory, for tests (feature `testkit`).
#[cfg(any(test, feature = "testkit"))]
pub use memory::MemoryCounters;

#[cfg(any(test, feature = "testkit"))]
mod memory {
    use std::collections::BTreeMap;

    use super::Counters;
    use crate::cell::Cell;

    type Key = (&'static str, Vec<(String, String)>);

    /// [`Counters`] in memory: `get` reads a series back, 0 when it was never touched.
    #[derive(Debug, Default)]
    pub struct MemoryCounters {
        series: Cell<BTreeMap<Key, u64>>,
    }

    fn key(series: &'static str, labels: &[(&str, &str)]) -> Key {
        (
            series,
            labels
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        )
    }

    impl MemoryCounters {
        /// An empty set.
        pub fn new() -> Self {
            Self::default()
        }

        /// The value of a series, 0 when it was never touched.
        pub fn get(&self, series: &'static str, labels: &[(&str, &str)]) -> u64 {
            self.series
                .with(|map| map.get(&key(series, labels)).copied().unwrap_or(0))
        }
    }

    impl Counters for MemoryCounters {
        fn inc(&self, series: &'static str, labels: &[(&str, &str)]) {
            self.add(series, labels, 1);
        }

        fn add(&self, series: &'static str, labels: &[(&str, &str)], n: u64) {
            if n == 0 {
                return;
            }
            self.series
                .with(|map| *map.entry(key(series, labels)).or_insert(0) += n);
        }
    }
}
