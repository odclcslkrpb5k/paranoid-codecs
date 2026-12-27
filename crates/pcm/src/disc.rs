//! Plain sound as discs have it, whose packets each say what they are.

use crate::Place::{
    BackCenter, BackLeft, BackRight, Center, Left, Low, Right, SideLeft, SideRight,
};
use crate::{Error, Place, places, set, whole};

/// What a packet has.
pub(crate) struct Told {
    pub(crate) places: &'static [Place],
    pub(crate) rate: u32,
    pub(crate) depth: u32,
    /// All its samples.
    pub(crate) count: usize,
}

/// The largest block of samples that belong together: four of each of eight channels, of 24 bits.
const BLOCK: usize = 96;

/// What a packet has of a block that the next one ends.
#[derive(Clone, Debug)]
pub(crate) struct Rest {
    own: [u8; BLOCK],
    count: usize,
    /// What the packet said of its sound: of another kind, nothing goes on.
    kind: u8,
}

impl Rest {
    pub(crate) fn new() -> Self {
        Self { own: [0; BLOCK], count: 0, kind: 0 }
    }
}

/// A packet of a DVD: three bytes, and samples, of which those of more than 16 bits are in fours, whose lowest bits come after all four.
///
/// (There is no free description of it. This is as `FFmpeg` has it.)
pub(crate) fn dvd(
    packet: &[u8],
    rest: &mut Rest,
    to: &mut Vec<i32>,
) -> Result<Option<Told>, Error> {
    let Some(([_, kind, _], own)) = packet.split_first_chunk::<3>() else { return Ok(None) };
    // (What stands between the rate and the channels means nothing.)
    let kind = kind & 0xF7;
    let depth = match kind.wrapping_shr(6) {
        0 => 16,
        1 => 20,
        2 => 24,
        _ => return Ok(None),
    };
    let rate = match kind.wrapping_shr(4) & 3 {
        0 => 48_000,
        1 => 96_000,
        2 => 44_100,
        _ => 32_000,
    };
    let channels = usize::from(kind & 7).wrapping_add(1);
    // Blocks: a whole number of fours, and of samples of each channel.
    let numbers: usize = match (depth, channels) {
        (16, own) => own,
        (_, 1 | 2 | 4) => 4,
        (_, 8) => 8,
        (_, own) => own.wrapping_mul(4),
    };
    // (Two bytes of each, and four or eight bits.)
    let block = match depth {
        16 => numbers.wrapping_mul(2),
        20 => numbers.wrapping_mul(5).wrapping_shr(1),
        _ => numbers.wrapping_mul(3),
    };
    if rest.kind != kind {
        *rest = Rest::new();
        rest.kind = kind;
    }
    let all = rest.count.saturating_add(own.len());
    let blocks = all.checked_div(block).unwrap_or(0);
    let count = blocks.saturating_mul(numbers);
    let slots = set(to, count)?;
    // What was left, with what ends it.
    let lack = if rest.count > 0 { block.saturating_sub(rest.count) } else { 0 };
    let Some((first, own)) = own.split_at_checked(lack) else {
        keep(rest, own);
        return Ok(Some(Told { places: places(channels), rate, depth, count: 0 }));
    };
    // (A single channel is in twos, not in fours.)
    let group = if channels == 1 { 2 } else { 4 };
    let now = if lack > 0 { numbers } else { 0 };
    let (now, later) = slots.split_at_mut_checked(now).unwrap_or_default();
    if lack > 0 {
        keep(rest, first);
        numbers_of(rest.own.get(..block).unwrap_or_default(), depth, group, now);
        rest.count = 0;
    }
    let whole = own.chunks_exact(block.max(1));
    let left = whole.remainder();
    for (from, to) in whole.zip(later.chunks_exact_mut(numbers.max(1))) {
        numbers_of(from, depth, group, to);
    }
    keep(rest, left);
    Ok(Some(Told { places: places(channels), rate, depth, count }))
}

/// Adds to what is left for the next packet.
fn keep(rest: &mut Rest, more: &[u8]) {
    let slots = rest.own.iter_mut().skip(rest.count);
    for (to, own) in slots.zip(more) {
        *to = *own;
    }
    rest.count = rest.count.saturating_add(more.len()).min(BLOCK);
}

/// One block: some numbers, of which each `group` has its highest 16 bits first, and then what is below them.
fn numbers_of(from: &[u8], depth: u32, group: usize, to: &mut [i32]) {
    if depth == 16 {
        whole::<2>(from, false, to);
        return;
    }
    let high = group.wrapping_mul(2);
    let low = if depth == 20 { group.wrapping_shr(1) } else { group };
    let all = from.chunks_exact(high.wrapping_add(low).max(1));
    for (from, to) in all.zip(to.chunks_exact_mut(group.max(1))) {
        let (from, lows) = from.split_at_checked(high).unwrap_or_default();
        whole::<2>(from, false, to);
        if depth == 20 {
            for (to, low) in to.as_chunks_mut::<2>().0.iter_mut().zip(lows) {
                let [one, two] = *to;
                *to = [
                    one.wrapping_shl(4) | i32::from(low.wrapping_shr(4)),
                    two.wrapping_shl(4) | i32::from(low & 15),
                ];
            }
        } else {
            for (to, low) in to.iter_mut().zip(lows) {
                *to = to.wrapping_shl(8) | i32::from(*low);
            }
        }
    }
}

/// Which channels a packet of a Blu-ray has, in its order; one that is missing is there to make their number even.
fn channels(kind: u8) -> (&'static [Place], &'static [Option<usize>]) {
    match kind {
        1 => (&[Center], &[Some(0), None]),
        3 => (&[Left, Right], &[Some(0), Some(1)]),
        4 => (&[Left, Right, Center], &[Some(0), Some(1), Some(2), None]),
        5 => (&[Left, Right, BackCenter], &[Some(0), Some(1), Some(2), None]),
        6 => (&[Left, Right, Center, BackCenter], &[Some(0), Some(1), Some(2), Some(3)]),
        7 => (&[Left, Right, BackLeft, BackRight], &[Some(0), Some(1), Some(2), Some(3)]),
        8 => (
            &[Left, Right, Center, BackLeft, BackRight],
            &[Some(0), Some(1), Some(2), Some(3), Some(4), None],
        ),
        9 => (
            &[Left, Right, Center, Low, BackLeft, BackRight],
            &[Some(0), Some(1), Some(2), Some(4), Some(5), Some(3)],
        ),
        10 => (
            &[Left, Right, Center, BackLeft, BackRight, SideLeft, SideRight],
            &[Some(0), Some(1), Some(2), Some(5), Some(3), Some(4), Some(6), None],
        ),
        11 => (
            &[Left, Right, Center, Low, BackLeft, BackRight, SideLeft, SideRight],
            &[Some(0), Some(1), Some(2), Some(6), Some(4), Some(5), Some(7), Some(3)],
        ),
        _ => (&[], &[]),
    }
}

/// A packet of a Blu-ray: four bytes, and samples of 16 or 24 bits, the highest byte first. (Those of 20 bits have 24, the last four of which are 0.)
///
/// (There is no free description of it. This is as `FFmpeg` has it, but for the 20 bits, which it refuses.)
pub(crate) fn blu_ray(packet: &[u8], to: &mut Vec<i32>) -> Result<Option<Told>, Error> {
    let Some(([_, _, kind, depth], own)) = packet.split_first_chunk::<4>() else { return Ok(None) };
    let depth = match depth.wrapping_shr(6) {
        1 => 16,
        2 | 3 => 24,
        _ => return Ok(None),
    };
    let rate = match kind & 15 {
        1 => 48_000,
        4 => 96_000,
        5 => 192_000,
        _ => return Ok(None),
    };
    let (places, order) = channels(kind.wrapping_shr(4));
    if places.is_empty() {
        return Ok(None);
    }
    let long: usize = if depth == 16 { 2 } else { 3 };
    let block = long.wrapping_mul(order.len());
    let count = own.len().checked_div(block).unwrap_or(0).saturating_mul(places.len());
    let slots = set(to, count)?.chunks_exact_mut(places.len().max(1));
    for (from, to) in own.chunks_exact(block.max(1)).zip(slots) {
        for (from, at) in from.chunks_exact(long.max(1)).zip(order) {
            if let Some(to) = at.and_then(|at| to.get_mut(at)) {
                let one = std::slice::from_mut(to);
                if depth == 16 {
                    whole::<2>(from, false, one);
                } else {
                    whole::<3>(from, false, one);
                }
            }
        }
    }
    Ok(Some(Told { places, rate, depth, count }))
}
