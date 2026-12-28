//! Threads, only with the `threads` feature (docs/plan.md §3): a codec creates none unless its caller asks. Each job on a
//! scoped thread of its own: safe Rust, so none can touch another's, and all are joined before `run` returns.

/// Address space wanted free for each thread before any is started: its stack (std's default is 2 MiB), and 1 MiB for the
/// small records std and the C library make for it. Those cannot fail gracefully: without room for them the process aborts.
#[cfg(feature = "threads")]
const THREAD_ROOM: usize = 3 << 20;

/// Whether there is room for so many more threads: tried, and given back. Another thread of the caller's may take it
/// meanwhile, so this makes an abort for want of memory unlikely, not impossible; without the feature there is none.
#[cfg(feature = "threads")]
fn room(threads: usize) -> bool {
    let mut trial = Vec::<u8>::new();
    let had = trial.try_reserve_exact(threads.saturating_mul(THREAD_ROOM)).is_ok();
    // Seen from outside, or the compiler may leave out an allocation nothing uses.
    std::hint::black_box(&mut trial);
    had
}

/// Does all jobs at once, the last on this thread. Where there is no room for threads, or the system gives none, only that is
/// done for certain: so each has to take its share of work that is left, and not to have a share of its own.
#[cfg(feature = "threads")]
pub(crate) fn run<T: Send>(jobs: &mut [T], one: impl Fn(&mut T) + Sync) {
    let Some((own, others)) = jobs.split_last_mut() else { return };
    beside(others, &one, || one(own));
}

/// Does `own` on this thread, and each of the other jobs on one of its own, if there is room: so all of it has to be done by `own` where no
/// other takes its share.
#[cfg(feature = "threads")]
pub(crate) fn beside<T: Send, R>(
    others: &mut [T],
    one: impl Fn(&mut T) + Sync,
    own: impl FnOnce() -> R,
) -> R {
    if others.is_empty() || !room(others.len()) {
        return own();
    }
    let one = &one;
    #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
    std::thread::scope(|scope| {
        for job in others {
            #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
            let _refused = std::thread::Builder::new().spawn_scoped(scope, move || one(job));
        }
        own()
    })
}

/// Does `own`, and no other.
#[cfg(not(feature = "threads"))]
pub(crate) fn beside<T, R>(_: &mut [T], _: impl Fn(&mut T), own: impl FnOnce() -> R) -> R {
    own()
}

/// Does all jobs, one after the other.
#[cfg(not(feature = "threads"))]
pub(crate) fn run<T>(jobs: &mut [T], one: impl Fn(&mut T)) {
    jobs.iter_mut().for_each(one);
}

#[cfg(all(test, feature = "threads"))]
mod tests {
    #[test]
    fn each_job_is_done_on_a_thread_of_its_own() {
        // (Were they all left undone, no picture would tell: each would be read in its turn.)
        let mut jobs = [None; 4];
        super::run(&mut jobs, |own| *own = Some(std::thread::current().id()));
        assert_eq!(jobs[3], Some(std::thread::current().id()));
        for (i, own) in jobs.iter().enumerate() {
            assert!(own.is_some() && !jobs[..i].contains(own), "{jobs:?}");
        }
    }
}
