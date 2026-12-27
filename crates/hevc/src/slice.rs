//! The header of a part of a picture (§7.3.6.1).

use crate::Error;
use crate::bits::Bits;
use crate::sets::{Others, Sequence, Settings, Strengths, colour_steps};
use crate::weights::Weights;

/// The most pictures in a list.
pub(crate) const MOST: usize = 16;
/// The most pictures long before that a slice may say.
const MOST_LONG: usize = 32;

/// A picture long before (§7.4.7.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Long {
    /// The lower bits of when it is; and how often they went round since, if that is said.
    pub(crate) time: u32,
    pub(crate) rounds: Option<u32>,
    /// This picture may be made of it.
    pub(crate) used: bool,
}

/// Where parts of a slice's header lie, for others who decode it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Marks {
    /// How many bits say which pictures are kept, if no set of the sequence does; and which of those long before.
    pub(crate) near: usize,
    pub(crate) long: usize,
    /// Where it is told how long parts are: how many, each in so many bits, after so many.
    pub(crate) parts: (u32, u32, usize),
}

/// How a slice's blocks are made of other pictures. (It has two lists of them, one, or none.)
#[derive(Clone, Default)]
pub(crate) struct Between {
    /// It is not to be shown.
    pub(crate) is_hidden: bool,
    /// The lower bits of when it is.
    pub(crate) time: u32,
    /// Pictures that are kept.
    pub(crate) near: Others,
    long: [Long; MOST_LONG],
    long_count: usize,
    /// How many lists there are: 0 for a slice made of no other picture.
    pub(crate) lists: usize,
    pub(crate) counts: [usize; 2],
    /// Which of the pictures that it may be made of is at each place, where that is said.
    pub(crate) orders: [Option<[u8; MOST]>; 2],
    /// The second list's differences of vectors are nothing where both are used.
    pub(crate) no_second: bool,
    /// Its codes begin as those of the other kind of slice.
    pub(crate) other_codes: bool,
    /// Where vectors of another picture are taken from: its list, and its place there.
    pub(crate) old: Option<(usize, usize)>,
    pub(crate) weights: Option<Weights>,
    /// How many vectors there are to choose from.
    pub(crate) choices: u32,
    /// Blocks in squares of this size do not know of each other's vectors, as a power of two.
    pub(crate) apart: u32,
    pub(crate) marks: Marks,
}

impl Between {
    pub(crate) fn long(&self) -> &[Long] {
        self.long.get(..self.long_count).unwrap_or_default()
    }

    /// How many pictures it may be made of.
    pub(crate) fn used(&self) -> u32 {
        let near = self.near.all().iter().map(|own| own.1);
        let all = near.chain(self.long().iter().map(|own| own.used));
        all.fold(0, |sum, own| sum.wrapping_add(own.into()))
    }
}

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
    /// Which pictures it is made of, if of any: by their number in [`crate::grid::Map::lists`].
    pub(crate) lists: usize,
}

/// The kinds of units (Table 7-1).
pub(crate) mod kind {
    /// Pictures that no other of their kind is made of have even numbers below this; and those of the lowest kind of these are of times that count.
    pub(crate) const FREE: u8 = 16;
    /// Pictures that come after one at which the film can be entered, and are shown before it: with those before that (`RASL`), or without them.
    pub(crate) const EARLY: std::ops::Range<u8> = 6..10;
    /// Of these those with.
    pub(crate) const EARLY_WITH: std::ops::Range<u8> = 8..10;
    /// Those which nothing that comes before the picture to enter with is needed for no longer (`BLA`).
    pub(crate) const CUT: std::ops::Range<u8> = 16..19;
    /// The film ends here, or a part of it: what comes is a new one (`EOS_NUT`, `EOB_NUT`).
    pub(crate) const ENDS: [u8; 2] = [36, 37];
    /// What is said before a picture (`PREFIX_SEI_NUT`).
    pub(crate) const MESSAGE: u8 = 39;
    /// What is said before a picture (Table 7-1): parameters, what tells where one begins, messages, and what is kept for later editions.
    pub(crate) const BEFORE: [u8; 17] =
        [32, 33, 34, 35, MESSAGE, 41, 42, 43, 44, 48, 49, 50, 51, 52, 53, 54, 55];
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
    (sequence, settings, count): (&Sequence, &Settings, u32),
    before: Option<Slice>,
    between: &mut Between,
) -> Result<(u32, bool, Slice), Error> {
    let (mut dependent, mut from) = (false, 0);
    if !first {
        dependent = settings.dependent && bits.flag()?;
        from = bits.number(ceil_log2(count))?;
        if from >= count {
            return Err(Error::Corrupt("a slice after the picture"));
        }
    }
    let slice = if dependent {
        before.ok_or(Error::Corrupt("a part of a slice there is none of"))?
    } else {
        whole(bits, kind, from, (sequence, settings), between)?
    };
    between.marks.parts = (0, 0, 0);
    if settings.tiles.is_some() || settings.rows_apart {
        let count = bits.long()?;
        if count > 0 {
            // (Where parts begin is known once those before them are read.)
            let len = bits.most(31, "where parts begin")?.wrapping_add(1);
            between.marks.parts = (count, len, bits.at());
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
    between: &mut Between,
) -> Result<Slice, Error> {
    *between = Between::default();
    bits.skip(settings.more_bits)?;
    between.lists = match bits.most(2, "a kind of slice")? {
        0 => 2,
        1 => 1,
        _ => 0,
    };
    between.is_hidden = settings.said_output && !bits.flag()?;
    let old_vectors = !kind::ALL_NEW.contains(&kind) && others(bits, sequence, between)?;
    let mut offsets = (false, false);
    if sequence.offsets {
        offsets.0 = bits.flag()?;
        offsets.1 = !sequence.format.grey && bits.flag()?;
    }
    if between.lists > 0 {
        made_of(bits, old_vectors, (sequence, settings), between)?;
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
    Ok(Slice { from, offsets, step, colour_steps, some_colour_steps, strengths, across, lists: 0 })
}

/// Which pictures are kept, and whether vectors of one of them may be used.
fn others(bits: &mut Bits<'_>, sequence: &Sequence, own: &mut Between) -> Result<bool, Error> {
    own.time = bits.number(sequence.time_bits)?;
    let count = u32::try_from(sequence.others.len()).unwrap_or(0);
    own.near = if bits.flag()? {
        let which = if count > 1 { bits.number(ceil_log2(count))? } else { 0 };
        let which = usize::try_from(which).ok().and_then(|own| sequence.others.get(own));
        *which.ok_or(Error::Corrupt("a set like none"))?
    } else {
        let from = bits.at();
        let near = Others::read(bits, &sequence.others, true)?;
        own.marks.near = bits.at().saturating_sub(from);
        near
    };
    let from = bits.at();
    if let Some(listed) = sequence.long_before {
        let from_list = if listed > 0 { bits.most(32, "too many pictures")? } else { 0 };
        let all = bits.most(32, "too many pictures")?.wrapping_add(from_list);
        let mut rounds = 0u32;
        for i in 0..all {
            let (time, used) = if i < from_list {
                let which = if listed > 1 { bits.number(ceil_log2(listed))? } else { 0 };
                let which = usize::try_from(which).ok().filter(|_| which < listed);
                let which = which.and_then(|own| sequence.listed.get(own));
                *which.ok_or(Error::Corrupt("a picture that is not listed"))?
            } else {
                (bits.number(sequence.time_bits)?, bits.flag()?)
            };
            let mut said = None;
            if bits.flag()? {
                let more = bits.most(1 << 28, "a time too far off")?;
                // (Each says how much further back it is than the one before, among those listed and among the others.)
                rounds = if i == 0 || i == from_list { more } else { rounds.saturating_add(more) };
                said = Some(rounds);
            } else if i == 0 || i == from_list {
                rounds = 0;
            }
            let slot = own.long.get_mut(own.long_count);
            let slot = slot.ok_or(Error::Corrupt("too many pictures"))?;
            *slot = Long { time, rounds: said, used };
            own.long_count = own.long_count.saturating_add(1);
        }
    }
    own.marks.long = bits.at().saturating_sub(from);
    Ok(sequence.old_vectors && bits.flag()?)
}

/// Which pictures a slice is made of, and how (from `num_ref_idx_active_override_flag` on).
fn made_of(
    bits: &mut Bits<'_>,
    old_vectors: bool,
    (sequence, settings): (&Sequence, &Settings),
    own: &mut Between,
) -> Result<(), Error> {
    own.apart = settings.others.apart;
    let said = bits.flag()?;
    for (slot, usual) in own.counts.iter_mut().zip(settings.others.counts).take(own.lists) {
        let count = if said {
            bits.most(14, "how many pictures there are")?.wrapping_add(1)
        } else {
            usual.into()
        };
        *slot = usize::try_from(count).unwrap_or(1);
    }
    let used = own.used();
    if settings.others.said_orders && used > 1 {
        for (slot, count) in own.orders.iter_mut().zip(own.counts).take(own.lists) {
            if !bits.flag()? {
                continue;
            }
            let mut order = [0u8; MOST];
            for slot in order.iter_mut().take(count) {
                *slot = bits.byte(ceil_log2(used))?;
                if u32::from(*slot) >= used {
                    return Err(Error::Corrupt("a picture that is not listed"));
                }
            }
            *slot = Some(order);
        }
    }
    own.no_second = own.lists == 2 && bits.flag()?;
    own.other_codes = settings.others.said_codes && bits.flag()?;
    if old_vectors {
        let list = usize::from(own.lists == 2 && !bits.flag()?);
        let count = own.counts.get(list).copied().unwrap_or(1);
        let place = if count > 1 {
            let place = bits.long()?;
            usize::try_from(place).ok().filter(|own| *own < count)
        } else {
            Some(0)
        };
        own.old = Some((list, place.ok_or(Error::Corrupt("vectors of no picture"))?));
    }
    let is_weighted =
        if own.lists == 2 { settings.others.weighted[1] } else { settings.others.weighted[0] };
    if is_weighted {
        own.weights = Some(Weights::read(bits, sequence, &own.counts)?);
    }
    own.choices = 5u32.wrapping_sub(bits.most(4, "how many vectors there are")?);
    Ok(())
}

/// How many bits a number less than `count` has.
fn ceil_log2(count: u32) -> u32 {
    32u32.wrapping_sub(count.saturating_sub(1).leading_zeros())
}

#[cfg(test)]
mod tests {
    use crate::bits::Bits;
    use crate::bits::tests::{is_at_end, written};
    use crate::sets::tests::{SETTINGS, sequence};
    use crate::sets::{Sequence, Settings};

    /// The step a slice's header gives (or none), of a picture that others may be made of.
    fn step(more: &str, text: &str) -> Option<i32> {
        let data = sequence((64, 48), [0; 4], more);
        let sequence = Sequence::read(&mut Bits::new(&data)).unwrap().1;
        let data = written(&format!("{SETTINGS} 0"));
        let settings = Settings::read(&mut Bits::new(&data)).unwrap().1;
        let data = written(text);
        let mut bits = Bits::new(&data);
        let mut between = super::Between::default();
        let own = super::whole(&mut bits, 21, 0, (&sequence, &settings), &mut between).ok()?;
        assert!(is_at_end(&mut bits), "{more}: {text}");
        Some(own.step)
    }

    #[test]
    fn steps_have_a_least_and_a_most() {
        for (by, wanted) in [(-27, None), (-26, Some(0)), (3, Some(29)), (25, Some(51)), (26, None)]
        {
            // Two bits, its kind, whether it is shown, when (8 bits), a set of none of its own, and the steps.
            assert_eq!(step("u0 0", &format!("00 u2 1 8:7 0 u0 u0 s{by}")), wanted, "{by}");
        }
    }

    #[test]
    fn which_pictures_are_kept_is_passed_over() {
        let one = "u1 u0 u0 1";
        // Of one set none is chosen, of two by one bit, of three by two.
        assert_eq!(step(&format!("u1 {one} 0"), "00 u2 1 8:7 1 s1"), Some(27));
        assert_eq!(step(&format!("u2 {one} 0 {one} 0"), "00 u2 1 8:7 1 1 s1"), Some(27));
        let three = format!("u3 {one} 0 {one} 0 {one}");
        assert_eq!(step(&format!("{three} 0"), "00 u2 1 8:7 1 10 s1"), Some(27));
        // One like the last but one of them.
        assert_eq!(step(&format!("{three} 0"), "00 u2 1 8:7 0 1 u1 0 u0 1 1 s1"), Some(27));
        // Of long before: three that are listed (two are chosen, by two bits each), and one that is not; of one more is said when.
        let listed = "1 u3 9:1 9:2 9:3";
        let kept = "u2 u1 10 0 01 1 u5 9:6 0";
        let text = format!("00 u2 1 8:7 0 u0 u0 {kept} s1");
        assert_eq!(step(&format!("u0 {listed}"), &text), Some(27));
        // One that is listed needs no bits, and where there is none it is not asked how many.
        assert_eq!(step("u0 1 u1 9:1", "00 u2 1 8:7 0 u0 u0 u1 u0 1 u5 s1"), Some(27));
        assert_eq!(step("u0 1 u0", "00 u2 1 8:7 0 u0 u0 u2 9:6 0 9:5 1 u3 s1"), Some(27));
    }
}
