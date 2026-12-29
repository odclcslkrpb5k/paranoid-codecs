//! Frames that are packed without loss (DST, of ISO/IEC 14496-3): each bit is guessed from the 128 before it, and how likely the guess is to be right says how
//! many bits it takes.

use crate::bits::Bits;
use crate::{CHANNELS, Error, slow};

/// Numbers that a filter has at the most, one for each bit before.
const TAPS: usize = 128;
/// How likely guesses are, at the most so many numbers.
const LIKELY: usize = 64;
/// Filters at the most, and tables of how likely guesses are: two for each channel.
const TABLES: usize = 2 * CHANNELS;
/// Parts that a frame can have, each with a filter or a table of its own, of filters and of tables; and how many bytes such a part has at least.
const FILTERS: Parts = Parts { most: 4, least: 128 };
const TABLE: Parts = Parts { most: 8, least: 4 };
/// How the numbers of a filter follow from those before, in eighths; and those of a table.
const OF_FILTERS: [&[i32]; 3] = [&[-8], &[-16, 8], &[-9, -5, 6]];
const OF_TABLES: [&[i32]; 3] = [&[-8], &[-16, 8], &[-24, 24, -8]];

/// So many zeros at the end of a frame may be missing, as programs may leave them away: more than that by chance are none in 2^64.
const ZEROS: i64 = 64;

struct Parts {
    most: usize,
    least: usize,
}

/// What a filter adds for each eight of the bits before, for each that these can be.
type Filter = [[i16; 256]; TAPS / 8];

/// The parts of one channel: up to which byte each goes, and which filter or table it has.
#[derive(Clone, Copy, Default)]
struct Row {
    parts: [(usize, usize); 8],
    count: usize,
}

impl Row {
    /// Which filter or table is that of this byte.
    fn of(&self, at: usize) -> usize {
        let own = self.parts.iter().take(self.count).find(|own| at < own.0);
        own.map_or(0, |own| own.1)
    }
}

/// What a frame is unpacked with.
#[derive(Clone, Debug)]
pub(crate) struct Tables {
    filters: Vec<Filter>,
    /// How long each filter is.
    long: [usize; TABLES],
    likely: [[u8; LIKELY]; TABLES],
}

/// How many bits a number has that is no higher than this.
fn width(most: usize) -> u32 {
    usize::BITS.saturating_sub(most.leading_zeros())
}

/// Reads where the parts of all channels end, in a frame of so many bytes for each.
fn parts(bits: &mut Bits<'_>, rows: &mut [Row], long: usize, of: &Parts) -> Option<()> {
    let most = long.checked_sub(of.least)?;
    let mut unit = None;
    let is_same = bits.flag();
    let mut first = None;
    for row in rows {
        if let Some(first) = first.filter(|_| is_same) {
            *row = first;
            continue;
        }
        let (mut at, mut left) = (0usize, most);
        *row = Row::default();
        for to in row.parts.iter_mut().take(of.most) {
            row.count = row.count.saturating_add(1);
            to.0 = long;
            if bits.flag() {
                break;
            }
            if row.count == of.most {
                return None;
            }
            // (In what the lengths are told is told once.)
            let unit = if let Some(unit) = unit {
                unit
            } else {
                let own = usize::try_from(bits.read(width(most))).ok()?;
                (1..=most).contains(&own).then_some(())?;
                *unit.insert(own)
            };
            let own = usize::try_from(bits.read(width(left.checked_div(unit)?))).ok()?;
            let own = own.saturating_mul(unit);
            (of.least..=left).contains(&own).then_some(())?;
            at = at.saturating_add(own);
            left = left.saturating_sub(own);
            to.0 = at;
        }
        first = Some(*row);
    }
    Some(())
}

/// Reads which filter or table each part has, and returns how many there are.
fn map(bits: &mut Bits<'_>, rows: &mut [Row]) -> Option<usize> {
    let mut count = 0usize;
    let is_same = bits.flag();
    let mut first: Option<Row> = None;
    for row in rows {
        if let Some(first) = first.filter(|_| is_same) {
            // (As many parts have to be there, but they may be as long as they like.)
            (row.count == first.count).then_some(())?;
            for (to, own) in row.parts.iter_mut().zip(&first.parts) {
                to.1 = own.1;
            }
            continue;
        }
        for to in row.parts.iter_mut().take(row.count) {
            // (The first of all is 0, without a bit.)
            let own = usize::try_from(bits.read(width(count))).ok()?;
            (own <= count).then_some(())?;
            to.1 = own;
            count = count.max(own.saturating_add(1));
        }
        first = Some(*row);
    }
    (count <= TABLES).then_some(count)
}

/// A number of which small ones are short, with its sign.
fn number(bits: &mut Bits<'_>, low: u32) -> Option<i32> {
    let mut high = 0i32;
    while !bits.flag() {
        high = high.saturating_add(1);
        // (More than any number here can be: also of zeros after the end.)
        (high <= 1024).then_some(())?;
    }
    let own = high.wrapping_shl(low) | bits.read(low).cast_signed();
    Some(if own != 0 && bits.flag() { own.wrapping_neg() } else { own })
}

/// Reads the numbers of a filter or a table, all of which have to be one of these.
fn numbers(
    bits: &mut Bits<'_>,
    to: &mut [i32],
    before: [&[i32]; 3],
    whole: fn(&mut Bits<'_>) -> i32,
    range: std::ops::RangeInclusive<i32>,
) -> Option<()> {
    if !bits.flag() {
        for to in to {
            *to = whole(bits);
        }
        return Some(());
    }
    let by = before.get(usize::try_from(bits.read(2)).ok()?)?;
    (by.len() < to.len()).then_some(())?;
    // The last ones, the latest first.
    let mut last = [0i32; 3];
    let mut low = 0;
    for (to, at) in to.iter_mut().zip(0usize..) {
        *to = if at < by.len() {
            whole(bits)
        } else {
            if at == by.len() {
                low = bits.read(3);
            }
            let guess = by
                .iter()
                .zip(&last)
                .fold(0i32, |sum, (by, own)| sum.wrapping_add(by.wrapping_mul(*own)));
            // (Eighths, to the nearest: what is in the middle goes away from 0 if the guess is above it.)
            let guess = if guess >= 0 {
                guess.wrapping_add(4).wrapping_shr(3)
            } else {
                3i32.wrapping_sub(guess).wrapping_shr(3).wrapping_neg()
            };
            number(bits, low)?.wrapping_sub(guess)
        };
        range.contains(to).then_some(())?;
        let [one, two, _] = last;
        last = [*to, one, two];
    }
    Some(())
}

/// Tells bits apart by how likely each was.
struct Coder<'a> {
    bits: Bits<'a>,
    /// How far the rest reaches, of 4096, and where in that the bits are.
    range: u32,
    at: u32,
}

impl<'a> Coder<'a> {
    fn new(mut bits: Bits<'a>) -> Self {
        let at = bits.read(12);
        Self { bits, range: 4095, at }
    }

    /// The next one, that is 0 as often as this of 256.
    #[inline]
    fn next(&mut self, zeros: u8) -> u8 {
        let part = self.range.wrapping_shr(8) | self.range.wrapping_shr(7) & 1;
        let zeros = part.wrapping_mul(zeros.into());
        let ones = self.range.wrapping_sub(zeros);
        let own = self.at < ones;
        if own {
            self.range = ones;
        } else {
            self.at = self.at.wrapping_sub(ones);
            self.range = zeros;
        }
        if self.range < 2048 {
            // (It has 12 bits again. It is never 0, as none is that likely.)
            let up = self.range.leading_zeros().wrapping_sub(20) & 31;
            self.range = self.range.wrapping_shl(up);
            self.at = self.at.wrapping_shl(up) | self.bits.read(up);
        }
        own.into()
    }
}

impl Tables {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut filters = Vec::new();
        filters.try_reserve_exact(TABLES).map_err(|_unavailable| Error::OutOfMemory)?;
        for _ in 0..TABLES {
            filters.push([[0; 256]; TAPS / 8]);
        }
        Ok(Self { filters, long: [0; TABLES], likely: [[0; LIKELY]; TABLES] })
    }

    /// Reads the filters.
    fn filters(&mut self, bits: &mut Bits<'_>, count: usize) -> Option<i32> {
        let mut first = None;
        for (filter, to) in self.filters.iter_mut().zip(&mut self.long).take(count) {
            let mut own = [0i32; TAPS];
            let long = usize::try_from(bits.read(7)).ok()?.saturating_add(1);
            *to = long;
            numbers(bits, own.get_mut(..long)?, OF_FILTERS, |bits| bits.signed(9), -256..=255)?;
            first = first.or(Some(own[0]));
            for (table, own) in filter.iter_mut().zip(own.as_chunks::<8>().0) {
                *table = sums(own);
            }
        }
        first
    }

    /// Reads how likely guesses are.
    fn likely(&mut self, bits: &mut Bits<'_>, count: usize) -> Option<()> {
        for to in self.likely.iter_mut().take(count) {
            let mut own = [128i32; LIKELY];
            let long = usize::try_from(bits.read(6)).ok()?.saturating_add(1);
            let own = own.get_mut(..long)?;
            // (One alone is not told: half and half.)
            if long > 1 {
                let whole = |bits: &mut Bits<'_>| bits.read(7).cast_signed().saturating_add(1);
                numbers(bits, own, OF_TABLES, whole, 1..=128)?;
            }
            // (The last one is that of all above.)
            let last = u8::try_from(*own.last()?).ok()?;
            *to = [last; LIKELY];
            for (to, own) in to.iter_mut().zip(own) {
                *to = u8::try_from(*own).ok()?;
            }
        }
        Some(())
    }

    /// Unpacks a frame to bytes, one of each channel after the other. `None` if it makes no sense.
    pub(crate) fn unpack(&mut self, packet: &[u8], channels: usize, to: &mut [u8]) -> Option<()> {
        let long = to.len().checked_div(channels)?;
        let mut bits = Bits::new(packet);
        if !bits.flag() {
            // It is not packed. (One bit is anything, and six are 0.)
            (bits.read(7).trailing_zeros() >= 6).then_some(())?;
            let own = packet.get(1..)?;
            (own.len() >= to.len()).then_some(())?;
            for (to, own) in to.iter_mut().zip(own) {
                *to = *own;
            }
            return Some(());
        }
        let mut filters = [Row::default(); CHANNELS];
        let filters = filters.get_mut(..channels)?;
        let mut likely = [Row::default(); CHANNELS];
        let likely = likely.get_mut(..channels)?;
        let is_same = bits.flag();
        parts(&mut bits, filters, long, &FILTERS)?;
        if is_same {
            for (to, own) in likely.iter_mut().zip(&*filters) {
                *to = *own;
            }
        } else {
            parts(&mut bits, likely, long, &TABLE)?;
        }
        let is_same = bits.flag();
        let count = map(&mut bits, filters)?;
        let tables = if is_same {
            for (to, own) in likely.iter_mut().zip(&*filters) {
                (to.count == own.count).then_some(())?;
                for (to, own) in to.parts.iter_mut().zip(&own.parts) {
                    to.1 = own.1;
                }
            }
            count
        } else {
            map(&mut bits, likely)?
        };
        let mut sides = [Side::default(); CHANNELS];
        let sides = sides.get_mut(..channels)?;
        for side in &mut *sides {
            side.half = usize::from(bits.flag());
        }
        let first = self.filters(&mut bits, count)?;
        self.likely(&mut bits, tables)?;
        for (side, row) in sides.iter_mut().zip(&*filters) {
            // (So many bits at the beginning are as likely as not.)
            side.half = side.half.saturating_mul(*self.long.get(row.of(0))?);
        }
        (bits.unread() > 0 && !bits.flag()).then_some(())?;
        let mut coder = Coder::new(bits);
        // (One bit says nothing: how likely it is are the seven low bits of the first number, the other way round, and one more.)
        let of = u8::try_from(first & 127).unwrap_or(0).reverse_bits().wrapping_shr(1);
        coder.next(of.wrapping_add(1));
        for (to, at) in to.chunks_exact_mut(channels).zip(0..long) {
            for (side, (filter, likely)) in sides.iter_mut().zip(filters.iter().zip(&*likely)) {
                (side.filter, side.likely) = (filter.of(at), likely.of(at));
            }
            self.eight(&mut coder, sides, at, to)?;
        }
        // (It ends in the last byte, or a little after that, as zeros at the end may be left away.)
        (-ZEROS..8).contains(&coder.bits.unread()).then_some(())
    }

    /// Unpacks eight bits of each channel.
    #[inline]
    fn eight(
        &self,
        coder: &mut Coder<'_>,
        sides: &mut [Side],
        at: usize,
        to: &mut [u8],
    ) -> Option<()> {
        for bit in 0..8 {
            let at = at.wrapping_mul(8).wrapping_add(bit);
            for (side, to) in sides.iter_mut().zip(&mut *to) {
                let filter = self.filters.get(side.filter)?;
                let past = side.past.to_le_bytes();
                let guess = filter.iter().zip(past).fold(0i16, |sum, (table, own)| {
                    sum.wrapping_add(table.get(usize::from(own)).copied().unwrap_or(0))
                });
                let zeros = if at < side.half {
                    128
                } else {
                    let sure = usize::from(guess.unsigned_abs().wrapping_shr(3)).min(LIKELY - 1);
                    *self.likely.get(side.likely)?.get(sure)?
                };
                let own = coder.next(zeros) ^ u8::from(guess < 0);
                *to = to.wrapping_shl(1) | own;
                side.past = side.past.wrapping_shl(1) | u128::from(own);
            }
        }
        Some(())
    }
}

/// One channel while its frame is unpacked.
#[derive(Clone, Copy)]
struct Side {
    /// The last 128 bits, of which the lowest is the latest. A frame begins as if ones and zeros had taken turns.
    past: u128,
    half: usize,
    filter: usize,
    likely: usize,
}

impl Default for Side {
    fn default() -> Self {
        Self { past: u128::from_ne_bytes([0xAA; 16]), half: 0, filter: 0, likely: 0 }
    }
}

/// What eight numbers of a filter come to for all that eight bits can be: added for a one, and taken away for a zero.
fn sums(own: &[i32; 8]) -> [i16; 256] {
    let mut all = [0i16; 256];
    for (to, bits) in all.iter_mut().zip(0u32..) {
        let sum = own.iter().zip(0u32..).fold(0i32, |sum, (own, at)| {
            let is_one = bits.wrapping_shr(at) & 1 == 1;
            if is_one { sum.wrapping_add(*own) } else { sum.wrapping_sub(*own) }
        });
        // (Eight of up to 256 are no more than 2048.)
        *to = i16::try_from(sum).unwrap_or(0);
    }
    all
}

/// Nothing to be heard.
pub(crate) fn hush(to: &mut [u8]) {
    to.fill(slow::NOTHING);
}
