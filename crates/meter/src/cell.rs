//! A value changed in place from synchronous code, with no lock.
//!
//! The counters, the idle clocks and the meter's cursors are touched from synchronous methods (a counter is bumped in the
//! middle of a `match`, a scrape is read by a plain `fn`), so none of them can sit behind an async lock; and the rule of the
//! workspace is that no `std::sync` lock holds state either (AD-081). A [`Cell`] is a [`tokio::sync::watch`] channel used as
//! a cell: [`with`](Cell::with) calls a closure on the value in place through `send_modify`, from any thread, with no
//! receiver and no wait. The closure runs to its end before anything else touches the value, so it must be short, and it must
//! not await (it cannot: it is not async).

use tokio::sync::watch;

/// A value changed in place by [`with`](Self::with).
#[derive(Debug)]
pub(crate) struct Cell<T>(watch::Sender<T>);

impl<T> Cell<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(watch::Sender::new(value))
    }

    /// Runs `f` on the value and gives back what it returns.
    #[allow(clippy::expect_used)] // `send_modify` calls its closure exactly once, so `out` is set
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut out = None;
        self.0.send_modify(|value| out = Some(f(value)));
        out.expect("send_modify runs its closure")
    }
}

impl<T: Default> Default for Cell<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}
