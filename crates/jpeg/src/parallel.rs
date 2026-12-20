//! Threads, only with the `threads` feature (docs/plan.md §3): a codec creates none unless its
//! caller asks. Bands of a buffer, each on a scoped thread: safe Rust, so no band can touch
//! another's bytes, and every thread is joined before `bands` returns.

/// Runs `f` on `out` cut into bands of `band` bytes, each with its index, one thread a band
/// (the caller sizes bands so that there are as many as it asked for threads).
pub(crate) fn bands(out: &mut [u8], band: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    if band == 0 || out.len() <= band {
        f(0, out);
        return;
    }
    let f = &f;
    #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
    std::thread::scope(|scope| {
        // Counted by hand: `enumerate` carries an overflow panic.
        let mut index = 0usize;
        for chunk in out.chunks_mut(band) {
            #[expect(clippy::disallowed_methods, reason = "the one place a codec may run threads")]
            scope.spawn(move || f(index, chunk));
            index = index.saturating_add(1);
        }
    });
}
