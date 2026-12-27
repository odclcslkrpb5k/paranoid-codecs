//! What a set of channels has of a frame: how its bands are stored, and their numbers (5.4.3 to 5.6).

use crate::bits::Bits;
use crate::book::Books;
use crate::filter::{BANDS, LOW_PAST, fit, round, times};
use crate::head::{EIGHT, Head};
use crate::numbers::{EXTRA, FINE_STEPS, JOINT, SCALES_SEVEN, SCALES_SIX, STEPS};
use crate::vectors;

/// Numbers of a band that a frame has at the most (`NBLKS`).
pub(crate) const TIMES: usize = 128;
/// Numbers of a band before a frame, out of which its first are foretold.
pub(crate) const PAST: usize = 4;
/// Numbers of the low channel that a frame has at the most, with those before it.
pub(crate) const LOWS: usize = LOW_PAST + TIMES / 2;
/// Kinds of levels that have codes, by how many levels there are.
pub(crate) const KINDS: usize = 10;
/// How many ways to code each kind there are, and where the first of its books is in [`Books::levels`].
pub(crate) const WAYS: [(usize, usize); KINDS] =
    [(1, 0), (3, 1), (3, 4), (3, 7), (3, 10), (7, 13), (7, 20), (7, 27), (7, 34), (7, 41)];
/// Kinds of which four levels can be one number (table 5-26): how many levels there are, and how many bits the number has.
const FOURS: [(u32, u32); 7] = [(3, 7), (5, 10), (7, 12), (9, 13), (13, 15), (17, 17), (25, 19)];
/// The greatest number that says how levels are stored (table 5-26).
const SIZE_MOST: usize = 26;
/// Levels that are stored as they are have as many bits less than the number of their kind.
const PLAIN: usize = 3;
/// How much a step of the low channel is, 0.035 times 2^27 (5.6).
const LOW_STEP: i32 = 4_697_620;
/// What ends a part of a frame.
pub(crate) const END: u32 = 0xFFFF;

/// How a channel is stored in this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Plan {
    /// Bands that it has, and the first of them that is made of vectors.
    pub(crate) bands: usize,
    vectors: usize,
    /// The channel whose waves its higher bands have.
    pub(crate) source: Option<usize>,
    change_book: usize,
    pub(crate) scale_book: usize,
    pub(crate) size_book: usize,
    /// Of each kind of levels how it is coded, and how much louder it is then.
    pub(crate) ways: [usize; KINDS],
    extra: [i32; KINDS],
}

/// What a part of a frame says of a channel's bands.
#[derive(Clone, Copy, Debug)]
struct Side {
    /// By which vector a band is foretold, if it is.
    foretold: [Option<u16>; BANDS],
    sizes: [usize; BANDS],
    /// From which eight numbers on the second scale is meant; 0 if there is none.
    changes: [usize; BANDS],
    scales: [[i32; 2]; BANDS],
    joint: [i32; BANDS],
}

/// What nothing was read for yet: all is 0, which is no sound.
const SIDE: Side = Side {
    foretold: [None; BANDS],
    sizes: [0; BANDS],
    changes: [0; BANDS],
    scales: [[0; 2]; BANDS],
    joint: [0; BANDS],
};

/// The numbers of a channel's bands: those of a frame after [`PAST`] of the one before.
pub(crate) type Waves = [[i32; PAST + TIMES]; BANDS];

#[derive(Clone, Debug)]
pub(crate) struct Channel {
    pub(crate) plan: Plan,
    side: Side,
    /// From which eight numbers on the second scale of a band is meant, in each part of the frame.
    pub(crate) changes: [[u8; BANDS]; PARTS],
    pub(crate) waves: Waves,
}

impl Channel {
    #[expect(
        clippy::large_stack_arrays,
        reason = "a constant: it is copied to where channels are kept"
    )]
    pub(crate) const NEW: Self = Self {
        plan: Plan {
            bands: 0,
            vectors: 0,
            source: None,
            change_book: 0,
            scale_book: 0,
            size_book: 0,
            ways: [0; KINDS],
            extra: [0; KINDS],
        },
        side: SIDE,
        changes: [[0; BANDS]; PARTS],
        waves: [[0; PAST + TIMES]; BANDS],
    };

    /// Forgets the numbers before a frame.
    pub(crate) fn forget(&mut self) {
        for own in &mut self.waves {
            *own.first_chunk_mut::<PAST>().unwrap_or(&mut [0; PAST]) = [0; PAST];
        }
    }
}

/// Which channels of a frame are read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Which {
    /// How many there are before them: none before those of the core.
    pub(crate) before: usize,
    /// They count their own channels only where one has the waves of another.
    pub(crate) is_apart: bool,
    /// Where what says how they are stored ends, if that is known.
    pub(crate) end: Option<usize>,
}

/// Reads the number of the channel that has the waves for the higher bands of this one, if there is one (table 5-22).
pub(crate) fn source_of(
    bits: &mut Bits<'_>,
    count: usize,
    which: Which,
    to: &mut Option<usize>,
) -> Option<()> {
    let own = bits.count(3);
    // (Channels after the core count the last one before them as the first.)
    let first = if which.is_apart { which.before.saturating_sub(1) } else { 0 };
    *to = own.checked_sub(1).map(|own| own.wrapping_add(first));
    to.is_none_or(|own| own < count).then_some(())
}

/// Reads how the channels are stored (5.4.3), all of them side by side.
fn plan(bits: &mut Bits<'_>, all: &mut [Channel], which: Which) -> Option<()> {
    let count = all.len();
    let all = all.get_mut(which.before..)?;
    for own in &mut *all {
        own.plan.bands = bits.count(5).checked_add(2).filter(|own| *own <= BANDS)?;
    }
    for own in &mut *all {
        own.plan.vectors = bits.count(5).checked_add(1)?;
    }
    for own in &mut *all {
        source_of(bits, count, which, &mut own.plan.source)?;
    }
    for own in &mut *all {
        own.plan.change_book = bits.count(2);
    }
    for own in &mut *all {
        own.plan.scale_book = bits.count(3);
        if own.plan.scale_book == 7 {
            return None;
        }
    }
    for own in &mut *all {
        own.plan.size_book = bits.count(3);
        if own.plan.size_book == 7 {
            return None;
        }
    }
    for (kind, (ways, _)) in WAYS.iter().enumerate() {
        // (As many bits as their number needs, with one more way for levels without codes.)
        let long = ways.wrapping_add(1).trailing_zeros();
        for to in all.iter_mut().filter_map(|own| own.plan.ways.get_mut(kind)) {
            *to = bits.count(long);
        }
    }
    for (kind, (ways, _)) in WAYS.iter().enumerate() {
        for own in &mut *all {
            if own.plan.ways.get(kind).is_some_and(|own| own < ways) {
                *own.plan.extra.get_mut(kind)? = *EXTRA.get(bits.count(2))?;
            }
        }
    }
    Some(())
}

/// How large a scale of a book is (D.1).
pub(crate) fn large(book: usize, own: usize) -> Option<i32> {
    let table: &[i32] = if book > 5 { &SCALES_SEVEN } else { &SCALES_SIX };
    // (None is 0: those that are stand for none.)
    table.get(own).copied().filter(|own| *own > 0)
}

/// Reads a scale. `last` is the one before it.
pub(crate) fn scale(
    bits: &mut Bits<'_>,
    books: &Books,
    book: usize,
    last: &mut i32,
) -> Option<i32> {
    if let Some(book) = books.scales.get(book) {
        *last = last.checked_add(book.read(bits))?;
    } else {
        *last = i32::try_from(bits.read(if book == 5 { 6 } else { 7 })).ok()?;
    }
    large(book, usize::try_from(*last).ok()?)
}

/// Reads how loud the waves of another channel are in a band.
pub(crate) fn joint_scale(bits: &mut Bits<'_>, books: &Books, book: usize) -> Option<i32> {
    let own = match books.scales.get(book) {
        Some(book) => book.read(bits),
        None => bits.read(if book == 5 { 6 } else { 7 }).cast_signed(),
    };
    JOINT.get(usize::try_from(own.checked_add(64)?).ok()?).copied()
}

/// Reads what a part of the frame says of its channels (5.5). `parts` is how many times eight numbers it has.
fn side(
    bits: &mut Bits<'_>,
    books: &Books,
    head: &Head,
    (channels, before): (&mut [Channel], usize),
    (part, parts): (usize, usize),
) -> Option<()> {
    let all = channels.get_mut(before..)?;
    for own in &mut *all {
        own.side = SIDE;
        for to in own.side.foretold.iter_mut().take(own.plan.bands) {
            *to = bits.flag().then_some(0);
        }
    }
    for to in all.iter_mut().flat_map(|own| own.side.foretold.iter_mut().flatten()) {
        *to = u16::try_from(bits.read(12)).ok()?;
    }
    for own in &mut *all {
        for to in own.side.sizes.iter_mut().take(own.plan.vectors) {
            *to = match books.sizes.get(own.plan.size_book) {
                Some(book) => usize::try_from(book.read(bits)).ok()?,
                None if own.plan.size_book == 5 => bits.count(4),
                None => bits.count(5),
            };
            if *to > SIZE_MOST {
                return None;
            }
        }
    }
    for own in all.iter_mut().filter(|_| parts > 1) {
        let book = books.changes.get(own.plan.change_book)?;
        for (to, _) in own.side.changes.iter_mut().zip(own.side.sizes).filter(|own| own.1 > 0) {
            *to = usize::try_from(book.read(bits)).ok()?;
        }
    }
    for own in &mut *all {
        for (to, own) in own.changes.get_mut(part)?.iter_mut().zip(own.side.changes) {
            *to = u8::try_from(own).ok()?;
        }
        let mut last = 0;
        let book = own.plan.scale_book;
        let told = own.side.sizes.iter().zip(own.side.changes);
        for (band, (to, (size, change))) in own.side.scales.iter_mut().zip(told).enumerate() {
            let is_vector = band >= own.plan.vectors;
            let is_told = if is_vector { band < own.plan.bands } else { *size > 0 };
            if is_told {
                to[0] = scale(bits, books, book, &mut last)?;
                if change > 0 {
                    to[1] = scale(bits, books, book, &mut last)?;
                }
            }
        }
    }
    // Those that have waves of another channel: which book, and how loud.
    let mut joint = [None; crate::CHANNELS];
    for (to, _) in joint.iter_mut().zip(&*all).filter(|own| own.1.plan.source.is_some()) {
        *to = Some(bits.count(3)).filter(|own| *own < 7);
        (*to)?;
    }
    for (at, book) in (before..channels.len()).zip(joint) {
        let Some(book) = book else { continue };
        let plan = channels.get(at)?.plan;
        let last = source(channels, &plan)?;
        for to in channels.get_mut(at)?.side.joint.iter_mut().take(last).skip(plan.bands) {
            *to = joint_scale(bits, books, book)?;
        }
    }
    if head.has_range && before == 0 {
        // How much quieter loud sound can be made: a player's matter, and nobody asked for it.
        bits.skip(8);
    }
    if head.has_sums {
        bits.skip(16);
    }
    (!bits.is_over()).then_some(())
}

/// How many bands the channel has whose waves another one has.
fn source(all: &[Channel], plan: &Plan) -> Option<usize> {
    all.get(plan.source?).map(|own| own.plan.bands)
}

/// Reads eight levels of a kind that is not 0, and says whether they had codes of their own.
pub(crate) fn levels(
    bits: &mut Bits<'_>,
    books: &Books,
    plan: &Plan,
    size: usize,
) -> Option<([i32; EIGHT], bool)> {
    let mut to = [0; EIGHT];
    let kind = size.wrapping_sub(1);
    let ways = WAYS.get(kind).zip(plan.ways.get(kind));
    if let Some(((_, first), way)) = ways.filter(|((ways, _), own)| *own < ways) {
        let book = books.levels.get(first.wrapping_add(*way))?;
        for to in &mut to {
            *to = book.read(bits);
        }
        return Some((to, true));
    }
    blocks(bits, size).map(|own| (own, false))
}

/// Reads eight levels that have no codes: four are one number, or each is one.
pub(crate) fn blocks(bits: &mut Bits<'_>, size: usize) -> Option<[i32; EIGHT]> {
    let mut to = [0; EIGHT];
    if let Some((count, long)) = FOURS.get(size.wrapping_sub(1)) {
        let half = count.wrapping_shr(1).cast_signed();
        let mut codes = [bits.read(*long), bits.read(*long)];
        for (to, code) in to.as_chunks_mut::<{ EIGHT / 2 }>().0.iter_mut().zip(&mut codes) {
            for to in to {
                *to = code.checked_rem(*count)?.cast_signed().wrapping_sub(half);
                *code = code.checked_div(*count)?;
            }
        }
        return (codes == [0, 0]).then_some(to);
    }
    let long = u32::try_from(size.wrapping_sub(PLAIN)).ok()?;
    for to in &mut to {
        *to = bits.signed(long);
    }
    Some(to)
}

/// What levels are worth: `step` has 22 bits after the point.
pub(crate) fn worth(levels: &[i32; EIGHT], step: i32, scale: i32) -> [i32; EIGHT] {
    /// What a level is multiplied by has no more bits than this, so that decoders can do with 32 and 24.
    const BITS: u32 = 23;
    let by = i64::from(step).wrapping_mul(scale.into());
    let more = if by > 1i64.wrapping_shl(BITS) {
        64u32.wrapping_sub(by.wrapping_shr(BITS).leading_zeros())
    } else {
        0
    };
    let by = by.wrapping_shr(more);
    let point = 22u32.saturating_sub(more);
    levels.map(|own| fit(round(i64::from(own).wrapping_mul(by), point)))
}

/// Reads the numbers of a part of the frame (5.6): `parts` times eight of each band, after `at` of them.
fn waves(
    bits: &mut Bits<'_>,
    books: &Books,
    head: &Head,
    (channels, before): (&mut [Channel], usize),
    (at, parts): (usize, usize),
    lows: &mut [i32],
) -> Option<()> {
    let first = at.checked_add(PAST)?;
    let count = parts.checked_mul(EIGHT)?;
    let all = channels.get_mut(before..)?;
    for own in &mut *all {
        let bands = own.waves.iter_mut().zip(&own.side.scales).take(own.plan.bands);
        for (to, scale) in bands.skip(own.plan.vectors) {
            let from = vectors::high(bits.count(10))?;
            for (to, own) in to.get_mut(first..)?.iter_mut().zip(from).take(count) {
                *to = fit(i32::from(*own).wrapping_mul(scale[0]).wrapping_add(8).wrapping_shr(4));
            }
        }
    }
    if head.low > 0 && before == 0 {
        let long = parts.checked_mul(head.low)?.checked_mul(2)?;
        let skip = at.checked_mul(head.low)?.wrapping_shr(2);
        let to = lows.get_mut(skip..)?.get_mut(..long)?;
        for to in &mut *to {
            *to = bits.signed(8);
        }
        let scale = SCALES_SEVEN.get(bits.count(8)).copied().filter(|own| *own > 0)?;
        let scale = times(LOW_STEP, scale, 23);
        for to in to {
            *to = fit(to.wrapping_mul(scale).wrapping_shr(4));
        }
    }
    let steps = if head.is_fine { &FINE_STEPS } else { &STEPS };
    for part in 0..parts {
        let first = part.checked_mul(EIGHT)?.checked_add(first)?;
        for own in &mut *all {
            if bits.is_over() {
                return None;
            }
            let bands = own.waves.iter_mut().zip(&own.side.sizes).take(own.plan.vectors);
            let scales = own.side.scales.iter().zip(own.side.changes);
            for ((to, size), (scale, change)) in bands.zip(scales) {
                let to = to.get_mut(first..)?.first_chunk_mut::<EIGHT>()?;
                if *size == 0 {
                    *to = [0; EIGHT];
                    continue;
                }
                let (levels, has_code) = levels(bits, books, &own.plan, *size)?;
                let [early, late] = *scale;
                let mut scale = if change > 0 && part >= change { late } else { early };
                if has_code {
                    let extra = *own.plan.extra.get(size.wrapping_sub(1))?;
                    let more = i64::from(extra).wrapping_mul(scale.into()).wrapping_shr(22);
                    scale = fit(i32::try_from(more).ok()?);
                }
                *to = worth(&levels, *steps.get(*size)?, scale);
            }
        }
        let is_last = part.wrapping_add(1) == parts;
        if (is_last || head.has_marks) && bits.read(16) != END {
            return None;
        }
    }
    for own in &mut *all {
        for (to, vector) in own.waves.iter_mut().zip(&own.side.foretold) {
            let Some(vector) = vector else { continue };
            let to = to.get_mut(at..)?.get_mut(..count.checked_add(PAST)?)?;
            foretell(to, *vectors::past(usize::from(*vector))?);
        }
    }
    joint(channels, before, first, count)
}

/// Adds to numbers what is foretold out of the four before each.
pub(crate) fn foretell(to: &mut [i32], by: [i16; PAST]) {
    let mut last: [i32; PAST] = to.first_chunk().copied().unwrap_or_default();
    for to in to.iter_mut().skip(PAST) {
        let [a, b, c, d] = last;
        let sum = [d, c, b, a]
            .iter()
            .zip(by)
            .fold(0i64, |sum, (own, by)| sum.wrapping_add(i64::from(*own).wrapping_mul(by.into())));
        *to = fit(to.wrapping_add(fit(round(sum, 13))));
        last = [b, c, d, *to];
    }
}

/// Gives channels the higher bands of others.
fn joint(all: &mut [Channel], before: usize, first: usize, count: usize) -> Option<()> {
    for at in before..all.len() {
        let plan = all.get(at)?.plan;
        let Some(last) = source(all, &plan) else { continue };
        let from = plan.source?;
        for band in plan.bands..last {
            let mut own = [0; TIMES / 4];
            let waves = all.get(from)?.waves.get(band)?.get(first..)?;
            for (to, own) in own.iter_mut().zip(waves).take(count) {
                *to = *own;
            }
            let channel = all.get_mut(at)?;
            let by = *channel.side.joint.get(band)?;
            let to = channel.waves.get_mut(band)?.get_mut(first..)?;
            for (to, own) in to.iter_mut().zip(own).take(count) {
                *to = fit(times(own, by, 17));
            }
        }
    }
    Some(())
}

/// How many parts a frame has at the most (`SUBFS`).
pub(crate) const PARTS: usize = 16;

/// Reads all that a set of channels has in a frame: how they are stored, and their numbers. The set ends where `all` does. How long the
/// parts of the frame are is told by the first set, and is the same for the others. `None` if something cannot be. [`keep`] is to follow.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    books: &Books,
    head: &Head,
    (all, which): (&mut [Channel], Which),
    parts: &mut [usize],
    lows: &mut [i32],
) -> Option<()> {
    let before = which.before;
    plan(bits, all, which)?;
    if let Some(end) = which.end {
        (bits.at <= end).then(|| bits.at = end)?;
    } else if head.has_sums {
        bits.skip(16);
    }
    let mut at = 0usize;
    for (index, part) in (0..PARTS).zip(parts) {
        if before == 0 {
            *part = bits.count(2).wrapping_add(1);
            // (How many numbers more a last frame has: it is not known that there is one.)
            bits.skip(3);
        }
        let next = at.checked_add(part.checked_mul(EIGHT)?).filter(|own| *own <= head.times)?;
        side(bits, books, head, (all, before), (index, *part))?;
        waves(bits, books, head, (all, before), (at, *part), lows)?;
        at = next;
    }
    // What is not told is silent.
    let end = at.checked_add(PAST)?;
    for at in before..all.len() {
        let plan = all.get(at)?.plan;
        let bands = plan.bands.max(source(all, &plan).unwrap_or(0));
        for (band, own) in all.get_mut(at)?.waves.iter_mut().enumerate() {
            own.get_mut(if band < bands { end } else { 0 }..)?.fill(0);
        }
    }
    Some(())
}

/// Keeps what the next frame needs of this one.
pub(crate) fn keep(all: &mut [Channel], times: usize) {
    for own in all.iter_mut().flat_map(|own| &mut own.waves) {
        let last = own.get(times..).and_then(|own| own.first_chunk::<PAST>()).copied();
        if let (Some(to), Some(last)) = (own.first_chunk_mut::<PAST>(), last) {
            *to = last;
        }
    }
}
