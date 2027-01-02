//! LZMA itself (its specification, "LZ part of LZMA" and "LZMA Decoding modes").

use crate::range::{Chance, EVEN, Range};
use crate::{Error, Meter};
use paranoid_window::Out;

/// The kinds of what came last, which the chances go by.
const KINDS: usize = 12;
/// From this kind on, what came last was a copy.
const AFTER_COPY: usize = 7;
/// The most places within a unit of 16 bytes that chances go by.
const PLACES: usize = 16;
/// The chances of a literal: of its 8 bits, alone, and by each bit of the byte that it was expected to be.
const LITERAL: usize = 0x300;
/// The shortest copy.
const SHORTEST: usize = 2;
/// The most distances whose lower bits have chances of their own.
const NEAR: usize = 128;
/// From this class of distances on, the middle bits are even.
const EVEN_FROM: usize = 14;

/// What is wrong when data makes no sense.
const BAD: Error = Error::Damaged("the packed data");

/// Units for each step: a literal, or a copy.
const STEP_WORK: u64 = 120;

/// How many bits of the byte before, and of the place, the chances go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Properties {
    /// Of the byte before, for literals: `lc`.
    before: u32,
    /// Of the place, for literals: `lp`.
    place: u32,
    /// Of the place, for all else: `pb`.
    step: u32,
}

impl Properties {
    pub(crate) fn read(byte: u8) -> Option<Self> {
        let (rest, before) = (byte / 9, byte % 9);
        let (step, place) = (rest / 5, rest % 5);
        (step < 5).then_some(Self { before: before.into(), place: place.into(), step: step.into() })
    }

    /// The bits that literals go by.
    pub(crate) fn of_literals(self) -> u32 {
        self.before.wrapping_add(self.place)
    }
}

/// The chances of a length.
#[derive(Debug, Clone)]
struct Lengths {
    is_more: Chance,
    is_most: Chance,
    low: [[Chance; 8]; PLACES],
    middle: [[Chance; 8]; PLACES],
    high: [Chance; 256],
}

impl Lengths {
    /// All even.
    const NEW: Self = Self {
        is_more: EVEN,
        is_most: EVEN,
        low: [[EVEN; 8]; PLACES],
        middle: [[EVEN; 8]; PLACES],
        high: [EVEN; 256],
    };

    /// A length less [`SHORTEST`].
    #[inline]
    fn read(&mut self, range: &mut Range<'_>, place: usize) -> usize {
        let place = place % PLACES;
        if !range.bit(&mut self.is_more) {
            return self.low.get_mut(place).map_or(0, |low| range.tree(low));
        }
        if !range.bit(&mut self.is_most) {
            return self
                .middle
                .get_mut(place)
                .map_or(0, |middle| range.tree(middle))
                .wrapping_add(8);
        }
        range.tree(&mut self.high).wrapping_add(16)
    }
}

/// What the chances of a step are, by the kind of what came last.
#[derive(Debug, Clone)]
struct Kind {
    /// Whether it is a copy.
    copy: [Chance; PLACES],
    /// Whether from as far back as one of the last four.
    again: Chance,
    /// Whether not the last, not the one before, not the one before that.
    older: [Chance; 3],
    /// Whether it is longer than one byte.
    long: [Chance; PLACES],
}

impl Kind {
    /// All even.
    const NEW: Self =
        Self { copy: [EVEN; PLACES], again: EVEN, older: [EVEN; 3], long: [EVEN; PLACES] };
}

/// All chances, and what came last.
#[derive(Debug)]
pub(crate) struct Model {
    properties: Properties,
    kinds: [Kind; KINDS],
    lengths: Lengths,
    lengths_again: Lengths,
    /// Classes of distances, by the length.
    classes: [[Chance; 64]; 4],
    near: [Chance; NEAR],
    last_bits: [Chance; 16],
    literals: Vec<[Chance; LITERAL]>,
    kind: usize,
    /// How far back the last four were from, less 1.
    last: [u32; 4],
}

/// Whether the data goes on, or said that it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The bytes that were asked for are there.
    Full,
    /// The mark of the end came.
    Marked,
}

impl Model {
    pub(crate) fn new(properties: Properties, meter: &mut Meter) -> Result<Self, Error> {
        let mut out = Self {
            properties,
            kinds: [Kind::NEW; KINDS],
            lengths: Lengths::NEW,
            lengths_again: Lengths::NEW,
            classes: [[EVEN; 64]; 4],
            near: [EVEN; NEAR],
            last_bits: [EVEN; 16],
            literals: Vec::new(),
            kind: 0,
            last: [0; 4],
        };
        out.reset(properties, meter)?;
        Ok(out)
    }

    /// Forgets all.
    pub(crate) fn reset(&mut self, properties: Properties, meter: &mut Meter) -> Result<(), Error> {
        let count = 1usize.wrapping_shl(properties.of_literals());
        // (768 numbers of two bytes each, and some 2000 besides.)
        meter.spend(count.saturating_add(3), 100)?;
        self.properties = properties;
        (self.kinds, self.lengths, self.lengths_again) =
            ([Kind::NEW; KINDS], Lengths::NEW, Lengths::NEW);
        (self.classes, self.near, self.last_bits) = ([[EVEN; 64]; 4], [EVEN; NEAR], [EVEN; 16]);
        self.literals.clear();
        self.literals.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        self.literals.resize(count, [EVEN; LITERAL]);
        (self.kind, self.last) = (0, [0; 4]);
        Ok(())
    }

    pub(crate) fn properties(&self) -> Properties {
        self.properties
    }

    /// Unpacks until the block of `out` is full, or the mark of the end comes.
    pub(crate) fn run(
        &mut self,
        range: &mut Range<'_>,
        out: &mut Out,
        meter: &mut Meter,
    ) -> Result<Ended, Error> {
        while !out.is_enough() {
            meter.spend(1, STEP_WORK)?;
            if let Some(ended) = self.step(range, out)? {
                return Ok(ended);
            }
            // (Zeros stand for what is missing: without this they would go on for long.)
            if range.rest().is_none() {
                return Err(Error::CutShort);
            }
        }
        Ok(Ended::Full)
    }

    /// The mark of the end, if it comes next.
    pub(crate) fn mark(&mut self, range: &mut Range<'_>, out: &mut Out) -> Result<(), Error> {
        match self.step(range, out) {
            Ok(Some(Ended::Marked)) => Ok(()),
            _ => Err(BAD),
        }
    }

    #[inline]
    fn step(&mut self, range: &mut Range<'_>, out: &mut Out) -> Result<Option<Ended>, Error> {
        let at = out.in_frame();
        let place = at & 1usize.wrapping_shl(self.properties.step).wrapping_sub(1);
        let (is_copy, is_late) = (self.kind, self.kind >= AFTER_COPY);
        let Some(kind) = self.kinds.get_mut(is_copy % KINDS) else { return Err(BAD) };
        let Some(chance) = kind.copy.get_mut(place % PLACES) else { return Err(BAD) };
        if !range.bit(chance) {
            self.literal(range, out, at)?;
            self.kind = match self.kind {
                0..4 => 0,
                kind @ 4..10 => kind.wrapping_sub(3),
                kind => kind.wrapping_sub(6),
            };
            return Ok(None);
        }
        let len = if range.bit(&mut kind.again) {
            if at == 0 {
                return Err(BAD);
            }
            let [of_first, of_second, of_third] = &mut kind.older;
            let [a, b, c, d] = self.last;
            if range.bit(of_first) {
                self.last = if !range.bit(of_second) {
                    [b, a, c, d]
                } else if !range.bit(of_third) {
                    [c, a, b, d]
                } else {
                    [d, a, b, c]
                };
            } else if let Some(chance) = kind.long.get_mut(place % PLACES)
                && !range.bit(chance)
            {
                self.kind = if is_late { 11 } else { 9 };
                out.copy(far(a), 1)?;
                return Ok(None);
            }
            self.kind = if is_late { 11 } else { 8 };
            self.lengths_again.read(range, place)
        } else {
            self.kind = if is_late { 10 } else { 7 };
            let len = self.lengths.read(range, place);
            let [a, b, c, _] = self.last;
            let far = self.distance(range, len);
            self.last = [far, a, b, c];
            if far == u32::MAX {
                return Ok(Some(Ended::Marked));
            }
            len
        };
        out.copy(far(self.last[0]), len.wrapping_add(SHORTEST))?;
        Ok(None)
    }

    #[inline]
    fn literal(&mut self, range: &mut Range<'_>, out: &mut Out, at: usize) -> Result<(), Error> {
        let Properties { before, place, .. } = self.properties;
        let of_place = at & 1usize.wrapping_shl(place).wrapping_sub(1);
        // (Of none, no bits: shifted by 8 a byte is 0, as a number of 16 bits.)
        let of_before = u16::from(out.last(1)).wrapping_shr(8u32.wrapping_sub(before));
        let table = of_place.wrapping_shl(before).wrapping_add(of_before.into());
        let chances = self.literals.get_mut(table).ok_or(BAD)?;
        let mut symbol = 1usize;
        if self.kind >= AFTER_COPY {
            // The byte that would have come if the copy had gone on is unlikely to be the same; but it is of use for as long as
            // its bits are the same.
            let mut expected = usize::from(out.last(far(self.last[0])));
            while symbol < 0x100 {
                let own = expected / 128 % 2;
                expected = expected.wrapping_mul(2);
                let Some(chance) =
                    chances.get_mut(own.wrapping_add(1).wrapping_mul(256).wrapping_add(symbol))
                else {
                    break;
                };
                let bit = usize::from(range.bit(chance));
                symbol = symbol.wrapping_mul(2).wrapping_add(bit);
                if own != bit {
                    break;
                }
            }
        }
        while symbol < 0x100 {
            let Some(chance) = chances.get_mut(symbol) else { break };
            symbol = symbol.wrapping_mul(2).wrapping_add(usize::from(range.bit(chance)));
        }
        let [byte, ..] = symbol.to_le_bytes();
        Ok(out.push_byte(byte)?)
    }

    /// How far back a copy of this length is from, less 1.
    fn distance(&mut self, range: &mut Range<'_>, len: usize) -> u32 {
        let class = self.classes.get_mut(len.min(3)).map_or(0, |classes| range.tree(classes));
        let small = u32::try_from(class).unwrap_or(0);
        if class < 4 {
            return small;
        }
        let bits = (small / 2).wrapping_sub(1);
        let high = (2 | (small % 2)).wrapping_shl(bits);
        if class < EVEN_FROM {
            // (Each class has its own part of the chances, one behind the other.)
            let from = usize::try_from(high.wrapping_sub(small)).unwrap_or(0);
            let chances = self.near.get_mut(from..).unwrap_or_default();
            return high.wrapping_add(range.tree_back(chances, bits));
        }
        let middle = range.even(bits.wrapping_sub(4)).wrapping_shl(4);
        high.wrapping_add(middle).wrapping_add(range.tree_back(&mut self.last_bits, 4))
    }
}

/// A distance of one that is stored less 1.
#[inline]
fn far(stored: u32) -> usize {
    usize::try_from(stored).unwrap_or(usize::MAX).saturating_add(1)
}
