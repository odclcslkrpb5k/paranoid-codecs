//! Codes of bits: what the next ones mean.

use crate::bits::Bits;
use crate::tables::{ADDED, ALONE, CHANGE, LIGHT, MOTION};

/// Codes in the order of their bits, each of which goes on to where the next begins.
#[derive(Debug)]
pub(crate) struct Codes<const N: usize> {
    /// The first 32 bits that begin with each.
    starts: [u32; N],
    /// How long each is, and what it means.
    own: &'static [(u8, i16); N],
}

/// The mean brightness of a block that is made of nothing else.
pub(crate) static LIGHTS: Codes<256> = lay(&LIGHT, 0);
/// How much brighter or darker a block is than that before it.
pub(crate) static CHANGES: Codes<512> = lay(&CHANGE, 0);
/// How far a motion is from the one expected, in one direction. (The first two codes of 12 bits mean nothing.)
pub(crate) static MOTIONS: Codes<32> = lay(&MOTION, 2 << 20);

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "done by the compiler, which refuses what is out of bounds or too large"
)]
const fn lay<const N: usize>(own: &'static [(u8, i16); N], first: u32) -> Codes<N> {
    let mut starts = [0; N];
    let mut next = first as u64;
    let mut at = 0;
    while at < N {
        starts[at] = next as u32;
        next += 1 << (32 - own[at].0);
        at += 1;
    }
    // The last ends where all that there is does: none is missing, and none too long.
    assert!(next == 1 << 32 || (first > 0 && next == 1 << 31));
    Codes { starts, own }
}

impl<const N: usize> Codes<N> {
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> Option<i16> {
        let next = bits.next();
        let after = self.starts.partition_point(|own| *own <= next);
        let (long, own) = *self.own.get(after.checked_sub(1)?)?;
        bits.skip(long.into());
        Some(own)
    }
}

/// What a block has.
pub(crate) enum Count {
    /// Nothing at all.
    Nothing,
    /// A brightness, and so many vectors.
    Of(usize),
}

/// How many vectors a block of some size has, 0 being the smallest. `None` if that is no code.
#[inline]
pub(crate) fn vectors(bits: &mut Bits<'_>, size: usize, is_added: bool) -> Option<Count> {
    let next = bits.next();
    let all = if is_added { &ADDED } else { &ALONE }.get(size)?;
    let is_own = |own: &&(u8, u8, i8)| {
        own.1 > 0 && next.wrapping_shr(32u32.wrapping_sub(own.1.into())) == u32::from(own.0)
    };
    let (_, long, many) = all.iter().find(is_own)?;
    bits.skip((*long).into());
    Some(usize::try_from(*many).map_or(Count::Nothing, Count::Of))
}
