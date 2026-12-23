//! Sorting without memory and without a panic, which the library's sorts have both of.

/// How often each may change places, on average, before what is left is put in a heap: what is few or
/// nearly in order needs no more.
const EXCHANGES: usize = 6;

/// Sorts so that `ordered` holds for each and the next. (`ordered(a, b)` says whether `a` may stand
/// before `b`; what stands before what among equals is not said.)
pub fn sort<T: Copy>(all: &mut [T], ordered: impl Fn(&T, &T) -> bool) {
    // One by one, each back to where it belongs, for as long as they are not far from it.
    let mut left = all.len().saturating_mul(EXCHANGES);
    for i in 1..all.len() {
        let mut at = i;
        while let Some(before) = at.checked_sub(1)
            && let (Some(a), Some(b)) = (all.get(before), all.get(at))
            && !ordered(a, b)
            && left > 0
        {
            exchange(all, before, at);
            at = before;
            left = left.saturating_sub(1);
        }
        if left == 0 {
            break;
        }
    }
    if left > 0 {
        return;
    }
    // A heap: n log n steps whatever the order it begins in. Whether one may stand after another:
    let after = |all: &[T], i: usize, j: usize| match (all.get(i), all.get(j)) {
        (Some(a), Some(b)) => ordered(b, a),
        (one, _) => one.is_some(),
    };
    let sink = |all: &mut [T], from: usize, len: usize| {
        let mut at = from;
        loop {
            let left = at.saturating_mul(2).saturating_add(1);
            let right = left.saturating_add(1);
            let larger = if right < len && after(all, right, left) { right } else { left };
            if larger >= len || after(all, at, larger) {
                return;
            }
            exchange(all, at, larger);
            at = larger;
        }
    };
    let len = all.len();
    for from in (0..len / 2).rev() {
        sink(all, from, len);
    }
    for end in (1..len).rev() {
        exchange(all, 0, end);
        sink(all, 0, end);
    }
}

fn exchange<T: Copy>(all: &mut [T], i: usize, j: usize) {
    if let (Some(&a), Some(&b)) = (all.get(i), all.get(j)) {
        if let Some(slot) = all.get_mut(i) {
            *slot = b;
        }
        if let Some(slot) = all.get_mut(j) {
            *slot = a;
        }
    }
}
