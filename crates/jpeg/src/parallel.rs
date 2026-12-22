//! Threads, only with the `threads` feature (docs/plan.md §3): a codec creates none unless its
//! caller asks. Bands of a buffer, each on a scoped thread: safe Rust, so no band can touch
//! another's bytes, and every thread is joined before `bands` returns.

/// Address space wanted free for each thread before any is started: its stack (std's default is
/// 2 MiB), and 1 MiB for the small records std and the C library make for it. Those cannot fail
/// gracefully: without room for them the process aborts.
const THREAD_ROOM: usize = 3 << 20;

/// Whether there is room for `threads` more threads and `bytes` besides: tried, and given back.
/// Another thread of the caller's may take it meanwhile, so this makes an abort for want of memory
/// unlikely, not impossible; without the feature there is none.
fn room(threads: usize, bytes: usize) -> bool {
    let mut trial = Vec::<u8>::new();
    let wanted = threads.saturating_mul(THREAD_ROOM).saturating_add(bytes);
    let had = trial.try_reserve_exact(wanted).is_ok();
    // Seen from outside, or the compiler may leave out an allocation nothing uses.
    std::hint::black_box(&mut trial);
    had
}

/// Runs `f` on `out` cut into bands of `band` bytes, each with its index, one thread a band
/// (the caller sizes bands so that there are as many as it asked for threads).
pub(crate) fn bands(out: &mut [u8], band: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    if band == 0 || out.len() <= band {
        f(0, out);
        return;
    }
    if !room(out.len().div_ceil(band), 0) {
        crate::in_turn(out, band, f);
        return;
    }
    let f = &f;
    let mut refused = false;
    #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
    std::thread::scope(|scope| {
        // Counted by hand: `enumerate` carries an overflow panic.
        let mut index = 0usize;
        for chunk in out.chunks_mut(band) {
            #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || f(index, chunk));
            refused |= spawned.is_err();
            index = index.saturating_add(1);
        }
    });
    // The system gave no thread for some band (`Scope::spawn` would have panicked): all of them
    // again, on this thread. Each writes its whole band, so the result is the same.
    if refused {
        crate::in_turn(out, band, f);
    }
}

/// `aside`, which allocates `bytes`, on a scoped thread while `here` runs on this one: what each
/// gave. When there is no room for a thread, or the system gives none, `aside` runs here
/// afterwards.
pub(crate) fn beside<A: Send, B>(
    bytes: usize,
    aside: impl Fn() -> A + Sync,
    here: impl FnOnce() -> B,
) -> (A, B) {
    if !room(1, bytes) {
        let given = here();
        return (aside(), given);
    }
    let mut slot = None;
    let (there, aside) = (&mut slot, &aside);
    #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
    let given = std::thread::scope(|scope| {
        // Refused, the closure is dropped and the slot stays empty.
        let _refused = std::thread::Builder::new()
            .spawn_scoped(scope, move || *there = Some(aside()))
            .is_err();
        here()
    });
    (slot.unwrap_or_else(aside), given)
}
