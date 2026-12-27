//! A clock that only runs while this thread has a processor, for the work meters (`crates/*/tests/meter.rs`, which take it in by its
//! path): what else runs on the machine takes a processor away, and that is not what a unit of work costs.

use std::sync::OnceLock;
use std::time::Duration;

/// How long this thread has had a processor.
#[expect(clippy::disallowed_methods, clippy::unwrap_used, reason = "a test reads its own clock")]
fn on_processor() -> Duration {
    // (The count is brought up to date when a thread gives way, and otherwise only a thousand times a second.)
    std::thread::yield_now();
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    Duration::from_nanos(own.split_whitespace().next().unwrap().parse().unwrap())
}

/// What it takes to look at the clock, which is some microseconds: the least of some times.
fn own_cost() -> Duration {
    static COST: OnceLock<Duration> = OnceLock::new();
    let one = |_| {
        let start = on_processor();
        on_processor().saturating_sub(start)
    };
    *COST.get_or_init(|| (0..100).map(one).min().unwrap_or_default())
}

/// A time to count from, as `std::time::Instant`.
#[derive(Clone, Copy)]
pub(crate) struct Clock(Duration);

impl Clock {
    pub(crate) fn now() -> Self {
        let _known = own_cost();
        Self(on_processor())
    }

    pub(crate) fn elapsed(self) -> Duration {
        on_processor().saturating_sub(self.0).saturating_sub(own_cost())
    }
}
