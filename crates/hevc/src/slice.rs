//! The header of a part of a picture (§7.3.6.1).

use crate::Error;
use crate::bits::Bits;
use crate::grid::Grid;
use crate::sets::{Others, Sequence, Settings, Strengths, colour_steps};

/// What is said of a slice; parts of it that depend on the one before have the same.
#[derive(Clone, Copy)]
pub(crate) struct Slice {
    /// The number of its first square, by which it is told from others.
    pub(crate) from: u32,
    /// Offsets are added to light, and to colours.
    pub(crate) offsets: (bool, bool),
    pub(crate) step: i32,
    pub(crate) colour_steps: (i8, i8),
    pub(crate) some_colour_steps: bool,
    pub(crate) strengths: Strengths,
    /// Filters go on over its upper and left edges.
    pub(crate) across: bool,
}

/// The kinds of units (Table 7-1).
pub(crate) mod kind {
    /// The first that is no slice of a picture, or not one of those that are known.
    pub(crate) const NO_SLICE: u8 = 32;
    /// Pictures at which one can begin to read, and the first after them.
    pub(crate) const BEGINS: std::ops::Range<u8> = 16..24;
    /// Of these the ones that nothing before is ever used after (`IDR_W_RADL`, `IDR_N_LP`).
    pub(crate) const ALL_NEW: [u8; 2] = [19, 20];
    /// `SPS_NUT`.
    pub(crate) const SEQUENCE: u8 = 33;
    /// `PPS_NUT`.
    pub(crate) const SETTINGS: u8 = 34;
}

/// Whether a slice is the first of a picture, and the number of its settings.
pub(crate) fn begin(bits: &mut Bits<'_>, kind: u8) -> Result<(bool, usize), Error> {
    let first = bits.flag()?;
    if kind::BEGINS.contains(&kind) {
        bits.skip(1)?;
    }
    let number = bits.most(63, "settings' number")?;
    Ok((first, usize::try_from(number).unwrap_or(0)))
}

/// What comes after [`begin`]: the number of the first square, and the slice; `before` is the one before it.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    (kind, first): (u8, bool),
    (sequence, settings, grid): (&Sequence, &Settings, &Grid),
    before: Option<Slice>,
) -> Result<(u32, bool, Slice), Error> {
    let (mut dependent, mut from) = (false, 0);
    if !first {
        dependent = settings.dependent && bits.flag()?;
        from = bits.number(ceil_log2(grid.count()))?;
        if from >= grid.count() {
            return Err(Error::Corrupt("a slice after the picture"));
        }
    }
    let slice = if dependent {
        before.ok_or(Error::Corrupt("a part of a slice there is none of"))?
    } else {
        whole(bits, kind, from, (sequence, settings))?
    };
    if settings.tiles.is_some() || settings.rows_apart {
        let count = bits.long()?;
        if count > 0 {
            // (Where parts begin is known once those before them are read.)
            let len = bits.most(31, "where parts begin")?.wrapping_add(1);
            for _ in 0..count {
                bits.skip(len)?;
            }
        }
    }
    if settings.header_more {
        let count = bits.most(256, "a header too long")?;
        bits.skip(count.wrapping_mul(8))?;
    }
    if !bits.flag()? {
        return Err(Error::Corrupt("a slice's header without an end"));
    }
    Ok((from, dependent, slice))
}

fn whole(
    bits: &mut Bits<'_>,
    kind: u8,
    from: u32,
    (sequence, settings): (&Sequence, &Settings),
) -> Result<Slice, Error> {
    bits.skip(settings.more_bits)?;
    // (0 and 1 are of blocks from other pictures.)
    if bits.most(2, "a kind of slice")? != 2 {
        return Err(Error::Unsupported("pictures made of others"));
    }
    if settings.said_output {
        bits.skip(1)?;
    }
    if !kind::ALL_NEW.contains(&kind) {
        others(bits, sequence)?;
    }
    let mut offsets = (false, false);
    if sequence.offsets {
        offsets.0 = bits.flag()?;
        offsets.1 = !sequence.format.grey && bits.flag()?;
    }
    let step = settings.step.wrapping_add(bits.signed((-100, 100), "a slice's steps")?);
    let least = i32::from(sequence.format.depth).wrapping_sub(8).wrapping_mul(-6);
    if step < least || step > 51 {
        return Err(Error::Corrupt("a slice's steps"));
    }
    let own_steps = if settings.slice_colour_steps { colour_steps(bits)? } else { (0, 0) };
    let some_colour_steps = settings.some_colour_steps.is_some() && bits.flag()?;
    let strengths = if settings.own_strengths && bits.flag()? {
        Strengths::read(bits)?
    } else {
        settings.strengths
    };
    let mut across = settings.across_slices;
    if across && (offsets.0 || offsets.1 || !strengths.off) {
        across = bits.flag()?;
    }
    let colour_steps = (
        own_steps.0.wrapping_add(settings.colour_steps.0),
        own_steps.1.wrapping_add(settings.colour_steps.1),
    );
    Ok(Slice { from, offsets, step, colour_steps, some_colour_steps, strengths, across })
}

/// Which pictures are kept for others, which is passed over.
fn others(bits: &mut Bits<'_>, sequence: &Sequence) -> Result<(), Error> {
    bits.skip(sequence.time_bits)?;
    let count = u32::try_from(sequence.others.len()).unwrap_or(0);
    if !bits.flag()? {
        Others::read(bits, &sequence.others, true)?;
    } else if count > 1 {
        bits.skip(ceil_log2(count))?;
    }
    if let Some(listed) = sequence.long_before {
        let from_list = if listed > 0 { bits.most(32, "too many pictures")? } else { 0 };
        let all = bits.most(32, "too many pictures")?.wrapping_add(from_list);
        for i in 0..all {
            if i < from_list {
                bits.skip(if listed > 1 { ceil_log2(listed) } else { 0 })?;
            } else {
                bits.skip(sequence.time_bits.wrapping_add(1))?;
            }
            if bits.flag()? {
                bits.long()?;
            }
        }
    }
    if sequence.old_vectors {
        bits.skip(1)?;
    }
    Ok(())
}

/// How many bits a number less than `count` has.
fn ceil_log2(count: u32) -> u32 {
    32u32.wrapping_sub(count.saturating_sub(1).leading_zeros())
}
