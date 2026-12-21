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

/// `aside` on a scoped thread while `here` runs on this one: what each gave. When the system
/// gives no thread, `aside` runs here afterwards.
pub(crate) fn beside<A: Send, B>(aside: impl Fn() -> A + Sync, here: impl FnOnce() -> B) -> (A, B) {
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
