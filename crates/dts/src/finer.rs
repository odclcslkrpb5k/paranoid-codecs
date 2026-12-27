//! More bits for the bands of the core (XBR, 6.2): what the levels of the core leave out, as levels with smaller steps.

use crate::bits::Bits;
use crate::core::CHANNELS;
use crate::filter::BANDS;
use crate::head::{EIGHT, Head};
use crate::numbers::FINE_STEPS;
use crate::set::{self, Channel, END, PAST};
use crate::substream::is_whole;

/// What it begins with.
const MARK: u32 = 0x655E_315E;
/// Sets of channels at the most.
const SETS: usize = 4;
/// The greatest number that says how levels are stored.
const SIZE_MOST: usize = 26;

/// How a channel of a part is stored: of each band, how, and how large its levels are, early and late.
#[derive(Clone, Copy, Debug)]
struct Side {
    sizes: [usize; BANDS],
    scales: [[i32; 2]; BANDS],
}

/// Reads all of it, and adds it to what the core has. `parts` is how many times eight numbers each part of the frame has.
pub(crate) fn read(data: &[u8], head: &Head, all: &mut [Channel], parts: &[usize]) -> Option<()> {
    let mut bits = Bits::new(data);
    if bits.read(32) != MARK {
        return None;
    }
    let mut end = bits.count(6).checked_add(1)?.checked_mul(8)?;
    if !is_whole(&bits, 32, end) {
        return None;
    }
    let sets = bits.count(2).checked_add(1)?;
    let mut sizes = [0; SETS];
    for to in sizes.iter_mut().take(sets) {
        *to = bits.count(14).checked_add(1)?;
    }
    let has_late = bits.flag();
    let mut counts = [0; SETS];
    let mut bands = [0; SETS * EIGHT];
    let mut skip = 0usize;
    for to in counts.iter_mut().take(sets) {
        *to = bits.count(3).checked_add(1)?;
        let long = bits.read(2).wrapping_add(5);
        for to in bands.iter_mut().skip(skip).take(*to) {
            *to = bits.count(long).checked_add(1).filter(|own| *own <= BANDS)?;
        }
        skip = skip.checked_add(*to)?;
    }
    if bits.at > end {
        return None;
    }
    let mut from = 0usize;
    for (size, count) in sizes.iter().zip(counts).take(sets) {
        bits.at = end;
        let to = from.checked_add(count)?;
        if let Some(all) = all.get_mut(from..to) {
            let mut at = PAST;
            for (part, count) in (0..set::PARTS).zip(parts) {
                let which = (part, *count, has_late);
                self::part(&mut bits, head, all, bands.get(from..to)?, which, at)?;
                at = at.checked_add(count.checked_mul(EIGHT)?)?;
            }
        }
        from = to;
        end = end.checked_add(size.checked_mul(8)?)?;
        if bits.at > end {
            return None;
        }
    }
    Some(())
}

/// Reads a part of the frame.
fn part(
    bits: &mut Bits<'_>,
    head: &Head,
    all: &mut [Channel],
    bands: &[usize],
    (part, count, has_late): (usize, usize, bool),
    from: usize,
) -> Option<()> {
    let mut sides = [Side { sizes: [0; BANDS], scales: [[0; 2]; BANDS] }; CHANNELS];
    let mut longs = [0; CHANNELS];
    let sides = sides.get_mut(..all.len())?;
    for (to, _) in longs.iter_mut().zip(&*all) {
        *to = bits.read(2).wrapping_add(2);
    }
    for ((side, bands), long) in sides.iter_mut().zip(bands).zip(longs) {
        for to in side.sizes.iter_mut().take(*bands) {
            *to = Some(bits.count(long)).filter(|own| *own <= SIZE_MOST)?;
        }
    }
    for (to, _) in longs.iter_mut().zip(&*all) {
        *to = Some(bits.read(3)).filter(|own| *own > 0)?;
    }
    let late = |channel: &Channel, band: usize| {
        let own = channel.changes.get(part).and_then(|own| own.get(band)).copied();
        usize::from(own.filter(|_| has_late).unwrap_or(0))
    };
    for ((side, channel), long) in sides.iter_mut().zip(&*all).zip(longs) {
        let told = side.scales.iter_mut().zip(side.sizes);
        for (band, (to, _)) in (0..BANDS).zip(told).filter(|own| own.1.1 > 0) {
            to[0] = set::large(channel.plan.scale_book, bits.count(long))?;
            if late(channel, band) > 0 {
                to[1] = set::large(channel.plan.scale_book, bits.count(long))?;
            }
        }
    }
    for eight in 0..count {
        let from = eight.checked_mul(EIGHT)?.checked_add(from)?;
        for (side, channel) in sides.iter().zip(&mut *all) {
            if bits.is_over() {
                return None;
            }
            let told = side.sizes.iter().zip(side.scales);
            for (band, (size, [early, scale])) in (0..BANDS).zip(told).filter(|own| *own.1.0 > 0) {
                let change = late(channel, band);
                let scale = if change > 0 && eight >= change { scale } else { early };
                let own = set::blocks(bits, *size)?;
                let own = set::worth(&own, *FINE_STEPS.get(*size)?, scale);
                let to = channel.waves.get_mut(band)?.get_mut(from..)?;
                for (to, own) in to.iter_mut().zip(own) {
                    *to = to.wrapping_add(own);
                }
            }
        }
        let is_last = eight.wrapping_add(1) == count;
        if (is_last || head.has_marks) && bits.read(16) != END {
            return None;
        }
    }
    Some(())
}
