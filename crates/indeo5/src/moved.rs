//! Blocks that are made of an earlier picture.

use crate::frame::Plane;
use crate::slant::Block;

/// A row of a block, and one more, for what lies between two samples.
const WIDE: usize = 9;

/// Where a block comes from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) x: usize,
    pub(crate) y: usize,
    /// How far down and to the right, in samples or in halves of them.
    pub(crate) motion: [i32; 2],
    pub(crate) has_halves: bool,
}

/// At least as many places as a block has, and one more: counters end there.
const REACH: i64 = 9;

/// A row of a plane, from any place on: beyond the ends are the samples at the ends.
fn row(past: &Plane, y: i64, x: i64) -> [i16; WIDE] {
    let last = i64::try_from(past.height).unwrap_or(0).saturating_sub(1);
    let y = usize::try_from(y.min(last).max(0)).unwrap_or(0);
    let from = y.saturating_mul(past.width);
    let all = past.samples.get(from..).and_then(|own| own.get(..past.width)).unwrap_or_default();
    let inside = usize::try_from(x).ok().and_then(|x| all.get(x..)?.first_chunk().copied());
    inside.unwrap_or_else(|| {
        let mut own = [0; WIDE];
        let last = i64::try_from(past.width).unwrap_or(0).saturating_sub(1);
        for (to, at) in own.iter_mut().zip(x..x.saturating_add(REACH)) {
            let at = usize::try_from(at.min(last).max(0)).unwrap_or(0);
            *to = all.get(at).copied().unwrap_or(0);
        }
        own
    })
}

/// Adds a block of an earlier picture. (Of one of 4 by 4 more is added than is used.)
pub(crate) fn add(to: &mut Block, past: &Plane, place: Place) {
    let [mut down, mut right] = place.motion;
    let mut between = (false, false);
    if place.has_halves {
        between = (down & 1 == 1, right & 1 == 1);
        (down, right) = (down.wrapping_shr(1), right.wrapping_shr(1));
    }
    let at = |own: usize, by: i32| i64::try_from(own).unwrap_or(0).saturating_add(by.into());
    let (x, first) = (at(place.x, right), at(place.y, down));
    let mut above = row(past, first, x);
    for (to, y) in to.iter_mut().zip(first..first.saturating_add(REACH)) {
        let wide = |own: i16| i32::from(own);
        if between.0 {
            let below = row(past, y.saturating_add(1), x);
            let pairs = above.iter().zip(&below);
            let sides = above.iter().skip(1).zip(below.iter().skip(1));
            for ((to, (a, b)), (c, d)) in to.iter_mut().zip(pairs).zip(sides) {
                let two = wide(*a).wrapping_add(wide(*b));
                let own = if between.1 {
                    two.wrapping_add(wide(*c)).wrapping_add(wide(*d)).wrapping_shr(2)
                } else {
                    two.wrapping_shr(1)
                };
                *to = to.wrapping_add(own);
            }
            above = below;
            continue;
        }
        let own = if y == first { above } else { row(past, y, x) };
        for (to, (a, b)) in to.iter_mut().zip(own.iter().zip(own.iter().skip(1))) {
            let own =
                if between.1 { wide(*a).wrapping_add(wide(*b)).wrapping_shr(1) } else { wide(*a) };
            *to = to.wrapping_add(own);
        }
    }
}
