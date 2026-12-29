//! Blocks: a head, and parts that each say what they are (`open_utils.c`). Each has one channel or two.

use crate::bits::Bits;
use crate::finish::{Low, Point, Rest};
use crate::passes::Passes;
use crate::words::{Loss, Usual, Words, power};
use crate::{long, short};

/// The most samples of each channel in a block: more than any program writes, that fill 131,072.
pub(crate) const LONGEST: usize = 1 << 18;
/// How long the head of a block is in a file.
const HEAD: usize = 32;
/// Samples a second, by the number that a head has for it.
const RATES: [u32; 15] = [
    6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
    192_000,
];

/// What a block's head says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    /// It was written by the first program of all, that has something more in one part.
    is_first_kind: bool,
    /// The number of its first sample, and how many the stream has, if that is said.
    pub(crate) first: Option<u64>,
    pub(crate) all: Option<u64>,
    pub(crate) count: usize,
    flags: u32,
    sum: u32,
}

impl Head {
    fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// Some bits of it as a number.
    fn part(&self, up: u32, mask: u32) -> u32 {
        self.flags.wrapping_shr(up) & mask
    }

    pub(crate) fn bytes(&self) -> u32 {
        self.part(0, 3).wrapping_add(1)
    }

    /// One channel is heard.
    pub(crate) fn is_mono(&self) -> bool {
        self.has(4)
    }

    /// One is stored. (Of two that are the same, one is.)
    pub(crate) fn is_one(&self) -> bool {
        self.has(4 | 1 << 30)
    }

    /// Something was lost, so that there is less to store.
    pub(crate) fn has_loss(&self) -> bool {
        self.has(8)
    }

    fn is_joint(&self) -> bool {
        self.has(0x10)
    }

    /// Its samples are numbers with a point.
    pub(crate) fn is_real(&self) -> bool {
        self.has(0x80) && !self.is_dsd()
    }

    /// It begins the sound of some time, and ends it: with more than two channels there are more blocks for it.
    pub(crate) fn is_begin(&self) -> bool {
        self.has(0x800)
    }

    pub(crate) fn is_end(&self) -> bool {
        self.has(0x1000)
    }

    /// Its samples have one bit each, and are eight times as many.
    pub(crate) fn is_dsd(&self) -> bool {
        self.has(1 << 31)
    }

    /// Reads the head of a block as a file has it: what is in the block, and what comes after it.
    pub(crate) fn read(own: &[u8]) -> Option<(Self, &[u8], &[u8])> {
        let (head, rest) = own.split_first_chunk::<HEAD>()?;
        let [b'w', b'v', b'p', b'k', head @ ..] = *head else { return None };
        let [s0, s1, s2, s3, v0, v1, high, high_all, head @ ..] = head;
        let [a0, a1, a2, a3, i0, i1, i2, i3, c0, c1, c2, c3, f0, f1, f2, f3, k0, k1, k2, k3] = head;
        let size = usize::try_from(u32::from_le_bytes([s0, s1, s2, s3])).ok()?;
        let (body, rest) = rest.split_at_checked(size.checked_sub(HEAD.wrapping_sub(8))?)?;
        let version = u16::from_le_bytes([v0, v1]);
        let up = |high: u8| u64::from(high).wrapping_shl(32);
        let all = u32::from_le_bytes([a0, a1, a2, a3]);
        // (The highest number says that it is not known, and so each 2^32 more are one less.)
        let sure = (all != u32::MAX).then(|| u64::from(all).wrapping_add(up(high_all)));
        let count = usize::try_from(u32::from_le_bytes([c0, c1, c2, c3])).ok()?;
        let head = Self {
            is_first_kind: version == 0x402,
            first: Some(u64::from(u32::from_le_bytes([i0, i1, i2, i3])).wrapping_add(up(high))),
            all: sure.map(|own| own.saturating_sub(high_all.into())),
            count,
            flags: u32::from_le_bytes([f0, f1, f2, f3]),
            sum: u32::from_le_bytes([k0, k1, k2, k3]),
        };
        let is_known = (0x402..=0x410).contains(&version) && count <= LONGEST;
        let whole = own.get(..HEAD.wrapping_add(body.len()))?;
        (is_known && head.is_sound(whole)).then_some((head, body, rest))
    }

    /// The same as Matroska has it, that leaves out what it says itself. How many samples it has was told before.
    pub(crate) fn short(count: usize, own: &[u8]) -> Option<(Self, &[u8], &[u8])> {
        let ([f0, f1, f2, f3, k0, k1, k2, k3], rest) = own.split_first_chunk::<8>()?;
        let head = Self {
            is_first_kind: false,
            first: None,
            all: None,
            count,
            flags: u32::from_le_bytes([*f0, *f1, *f2, *f3]),
            sum: u32::from_le_bytes([*k0, *k1, *k2, *k3]),
        };
        if head.is_begin() && head.is_end() {
            return Some((head, rest, &[]));
        }
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let (body, rest) =
            rest.split_at_checked(usize::try_from(u32::from_le_bytes(*size)).ok()?)?;
        Some((head, body, rest))
    }

    /// Newer programs add up all of a block, and say at its end what that is.
    fn is_sound(&self, whole: &[u8]) -> bool {
        if !self.has(1 << 28) {
            return true;
        }
        let add = |own: &[u8]| {
            let pairs = own.as_chunks::<2>().0.iter();
            pairs.fold(u32::MAX, |sum, own| {
                sum.wrapping_mul(3).wrapping_add(u16::from_le_bytes(*own).into())
            })
        };
        // (It is the last part, and has two bytes or four.)
        if let Some((rest, [0x2F, 2, own @ ..])) = whole.split_last_chunk::<6>() {
            return u32::from_le_bytes(*own) == add(rest);
        }
        if let Some((rest, [0x2F, 1, own @ ..])) = whole.split_last_chunk::<4>() {
            let sum = add(rest);
            let [a, b, ..] = (sum ^ sum.wrapping_shr(16)).to_le_bytes();
            return *own == [a, b];
        }
        false
    }
}

/// What is in a block.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Block<'a> {
    passes: Passes,
    words: Words,
    bits: Option<Bits<'a>>,
    rest: Option<Rest<'a>>,
    low: Option<Low>,
    point: Point,
    dsd: Option<&'a [u8]>,
    /// Samples a second, and which speakers there are, if it says so.
    pub(crate) rate: Option<u32>,
    pub(crate) mask: Option<u32>,
}

/// Its parts, one after the other: what each is, and what is in it. The second is `None` once they are not what they were.
fn parts(own: &[u8]) -> impl Iterator<Item = Option<(u8, &[u8])>> {
    let mut own = own;
    std::iter::from_fn(move || {
        if own.is_empty() {
            return None;
        }
        let read = |own: &mut &'_ [u8]| -> Option<(u8, usize)> {
            let ([kind, low], rest) = own.split_first_chunk::<2>()?;
            *own = rest;
            let mut words = usize::from(*low);
            if kind & 0x80 > 0 {
                let ([middle, high], rest) = own.split_first_chunk::<2>()?;
                *own = rest;
                words |= usize::from(*middle).wrapping_shl(8) | usize::from(*high).wrapping_shl(16);
            }
            Some((*kind, words.wrapping_mul(2)))
        };
        let part = read(&mut own).and_then(|(kind, size)| {
            let (first, rest) = own.split_at_checked(size)?;
            own = rest;
            // (Of an odd one the last byte is nothing.)
            let first = if kind & 0x40 > 0 { first.split_last()?.1 } else { first };
            Some((kind & 0x3F, first))
        });
        if part.is_none() {
            own = &[];
        }
        Some(part)
    })
}

/// Which speakers there are, by the bits that a WAV file has for them.
fn mask(own: &[u8]) -> Option<u32> {
    // (With more than eight, how many there are takes three bytes, and before that one.)
    let own = match own.len() {
        6 | 7 => own.get(3..)?,
        1..=5 => own.get(1..)?,
        _ => return None,
    };
    let bytes = own.iter().rev();
    Some(bytes.fold(0, |mask, own| mask.wrapping_shl(8) | u32::from(*own)))
}

impl<'a> Block<'a> {
    pub(crate) fn read(head: &Head, own: &'a [u8]) -> Option<Self> {
        let is_one = head.is_one();
        let mut to = Self::default();
        let mut usual = [Usual::default(); 2];
        let mut loss = head.has_loss().then(Loss::default);
        for part in parts(own) {
            let (kind, own) = part?;
            match kind {
                // What passes go by, how large their parts are, and the samples before.
                2 => to.passes = Passes::read(own, is_one)?,
                3 => to.passes.parts(own, is_one)?,
                4 => {
                    let more = match (head.is_first_kind && head.has_loss(), is_one) {
                        (false, _) => 0,
                        (true, true) => 2,
                        (true, false) => 4,
                    };
                    to.passes.past(own.get(more..)?, is_one)?;
                }
                5 => {
                    let all = own.as_chunks::<2>().0.chunks(3);
                    if own.len() != if is_one { 6 } else { 12 } {
                        return None;
                    }
                    for (to, own) in usual.iter_mut().zip(all) {
                        for (to, own) in to.medians.iter_mut().zip(own) {
                            *to = power(u16::from_le_bytes(*own).into()).cast_unsigned();
                        }
                    }
                }
                6 => losses(head, own, &mut usual, loss.as_mut()?)?,
                8 => to.point = Point::read(*own.as_array()?),
                9 => to.low = Some(Low::read(*own.as_array()?)),
                10 => to.bits = Some(Bits::new(own)),
                12 | 0x2C => {
                    let (sum, own) = own.split_first_chunk::<4>()?;
                    let mut bits = Bits::new(own);
                    let mut limits = [0; 2];
                    if kind == 0x2C {
                        let count = if head.is_real() { 2 } else { 1 };
                        limits.iter_mut().take(count).for_each(|own| *own = bits.get(5));
                    }
                    to.rest = Some(Rest { bits, sum: u32::from_le_bytes(*sum), limits });
                }
                13 => to.mask = Some(mask(own)?),
                14 => to.dsd = Some(own),
                0x27 => {
                    to.rate = match *own {
                        [a, b, c] => Some(u32::from_le_bytes([a, b, c, 0])),
                        [a, b, c, d] => Some(u32::from_le_bytes([a, b, c, d & 0x7F])),
                        _ => None,
                    }
                }
                // Nothing; what the program was; how noise was moved, which only files with the rest of it need; and what may be left out.
                0 | 1 | 7 | 0x20.. => {}
                _ => return None,
            }
        }
        to.words = Words::new(loss, is_one);
        to.words.usual = usual;
        let known = usize::try_from(head.part(23, 15)).ok().and_then(|own| RATES.get(own));
        // (One that has no number, and is not told.)
        to.rate = known.copied().or(to.rate);
        if let Some(own) = to.dsd.filter(|_| head.is_dsd()) {
            // (Of eight at once, so many times faster it is.)
            let up = u32::from(*own.first()?);
            to.rate = to.rate.and_then(|own| own.checked_mul(1u32.checked_shl(up)?));
        }
        Some(to)
    }

    /// Some last bits were not stored.
    pub(crate) fn is_short(&self, head: &Head) -> bool {
        self.rest.is_none()
            && if head.is_real() {
                self.point.is_more()
            } else {
                self.low.is_some_and(|own| own.stored > 0)
            }
    }

    /// Makes its samples: `all` has as many as are stored. `None` if they are not what they were.
    pub(crate) fn make(
        &self,
        head: &Head,
        all: &mut [i32],
        tables: &mut crate::dsd::Tables,
    ) -> Option<()> {
        let is_one = head.is_one();
        if head.is_dsd() {
            crate::dsd::read(self.dsd?, all, is_one, tables)?;
            return (add(all) == head.sum).then_some(());
        }
        let (mut bits, mut words, mut passes) = (self.bits?, self.words, self.passes);
        if is_one {
            for to in all.iter_mut() {
                *to = words.next(&mut bits, false)?;
            }
        } else {
            for [one, two] in crate::pairs(all) {
                *one = words.next(&mut bits, false)?;
                *two = words.next(&mut bits, true)?;
            }
        }
        passes.make(all, is_one);
        if !is_one && head.is_joint() {
            // (Of their difference, and their mean.)
            for [one, two] in crate::pairs(all) {
                *two = two.wrapping_sub(one.wrapping_shr(1));
                *one = one.wrapping_add(*two);
            }
        }
        // (Of two at once each counts for three of the one before too.)
        if add(all) != head.sum {
            return None;
        }
        if head.is_real() {
            return crate::finish::pointed(all, self.point, self.rest);
        }
        let low = self.low.or_else(|| head.has(0x100).then(Low::default));
        let low = low.filter(|_| head.has(0x100));
        crate::finish::whole(
            all,
            low,
            self.rest,
            (head.part(13, 31), head.bytes(), head.has_loss()),
        )?;
        // (More than there is room for is no sample of any file.)
        let up = 32u32.wrapping_sub(head.bytes().wrapping_mul(8));
        all.iter().all(|own| own.wrapping_shl(up).wrapping_shr(up) == *own).then_some(())
    }
}

/// How samples add up, to be compared.
fn add(all: &[i32]) -> u32 {
    all.iter().fold(u32::MAX, |sum, own| sum.wrapping_mul(3).wrapping_add(own.cast_unsigned()))
}

/// How far off samples may be.
fn losses(head: &Head, own: &[u8], usual: &mut [Usual; 2], to: &mut Loss) -> Option<()> {
    let count = if head.is_one() { 1 } else { 2 };
    (to.is_rate, to.is_shared) = (head.has(0x200), head.has(0x400));
    let mut own = own;
    let mut next = || {
        let (first, rest) = own.split_first_chunk::<2>()?;
        own = rest;
        Some(*first)
    };
    if to.is_rate {
        for to in usual.iter_mut().take(count) {
            to.level = power(long(next()?)).cast_unsigned();
        }
    }
    for to in to.rates.iter_mut().take(count) {
        *to = long(next()?).cast_unsigned().wrapping_shl(16);
    }
    if let Some(first) = next() {
        to.grows[0] = power(short(first));
        if count > 1 {
            to.grows[1] = power(short(next()?));
        }
    }
    own.is_empty().then_some(())
}
