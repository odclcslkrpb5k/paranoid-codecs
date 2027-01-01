//! Three ways of writing a block (RFC 1951, 3.2.3), and what each takes.

use crate::codes::{LONGEST, code_lengths, codes};
use crate::{Error, reserve};

/// Bits that belong together, the first one lowest.
#[derive(Clone, Copy, Default)]
pub(crate) struct Bits {
    pub(crate) own: u32,
    pub(crate) count: u32,
}

/// Numbers for bytes, the end, and how long what is repeated is.
pub(crate) const PLAIN: usize = 286;
/// The number that ends a block.
const END: usize = 256;
/// Numbers for how far back it is.
pub(crate) const FAR: usize = 30;
/// The longest that is repeated at once.
pub(crate) const MOST: usize = 258;
/// Numbers for the lengths of codes, and the longest code that they can have.
const LONG: usize = 19;
const LONG_MOST: usize = 7;
/// The order in which how long their codes are is written (3.2.7).
const ORDER: [usize; LONG] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
/// How much a block has at the most that is written as it is.
const RAW: usize = 65_535;

/// The number for how long something is, less 3, and the bits after it (3.2.5): four numbers for each power of two.
#[inline]
pub(crate) fn long(own: u32) -> (usize, Bits) {
    if own == 255 {
        return (285, Bits::default());
    }
    let count = own.wrapping_shr(3).checked_ilog2().map_or(0, |own| own.saturating_add(1));
    let step = count.wrapping_mul(4).wrapping_add(own.wrapping_shr(count));
    let bits = Bits { own: own & 1u32.wrapping_shl(count).wrapping_sub(1), count };
    (usize::try_from(step).unwrap_or(0).saturating_add(257), bits)
}

/// The number for how far back something is, less 1, and the bits after it: two for each power of two.
#[inline]
pub(crate) fn far(own: u32) -> (usize, Bits) {
    let count = own.wrapping_shr(2).checked_ilog2().map_or(0, |own| own.saturating_add(1));
    let step = count.wrapping_mul(2).wrapping_add(own.wrapping_shr(count));
    let bits = Bits { own: own & 1u32.wrapping_shl(count).wrapping_sub(1), count };
    (usize::try_from(step).unwrap_or(0), bits)
}

/// Puts bits after one another in bytes, the first lowest.
#[derive(Default)]
pub(crate) struct Writer {
    own: u64,
    count: u32,
}

impl Writer {
    /// (32 at the most, and there is room for as many bytes.)
    #[inline]
    fn put(&mut self, bits: Bits, to: &mut Vec<u8>) {
        self.own |= u64::from(bits.own).wrapping_shl(self.count);
        self.count = self.count.wrapping_add(bits.count);
        if self.count >= 32 {
            let [a, b, c, d, ..] = self.own.to_le_bytes();
            to.extend_from_slice(&[a, b, c, d]);
            self.own = self.own.wrapping_shr(32);
            self.count = self.count.wrapping_sub(32);
        }
    }

    /// Goes on with the next byte.
    pub(crate) fn align(&mut self, to: &mut Vec<u8>) {
        let count = usize::try_from(self.count.div_ceil(8)).unwrap_or(0);
        to.extend_from_slice(self.own.to_le_bytes().get(..count).unwrap_or_default());
        *self = Self::default();
    }
}

/// A block that is not written yet.
pub(crate) struct Block {
    /// A byte as it is; or how long, less 3, by 65536, how far back, less 1, and the highest bit.
    pub(crate) steps: Vec<u32>,
    /// What it stands for, as long as it could be written like that.
    pub(crate) raw: Vec<u8>,
    is_raw: bool,
    plain: [u32; PLAIN],
    far: [u32; FAR],
}

/// Says that a step repeats something.
const REPEATS: u32 = 1 << 31;
/// Steps of a block at the most: what the codes are made for. More of them take fewer bits for the codes, and fit less.
pub(crate) const STEPS: usize = 1 << 14;

impl Block {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut own = Self {
            steps: Vec::new(),
            raw: Vec::new(),
            is_raw: true,
            plain: [0; PLAIN],
            far: [0; FAR],
        };
        reserve(&mut own.steps, STEPS + 2)?;
        reserve(&mut own.raw, RAW)?;
        Ok(own)
    }

    /// (One place in the bytes can make two steps.)
    pub(crate) fn is_full(&self) -> bool {
        self.steps.len() >= STEPS
    }

    fn step(&mut self, own: u32) {
        if self.steps.len() < self.steps.capacity() {
            self.steps.push(own);
        }
    }

    fn keep(&mut self, own: &[u8]) {
        if self.is_raw && RAW.saturating_sub(self.raw.len()) >= own.len() {
            self.raw.extend_from_slice(own);
        } else {
            self.is_raw = false;
        }
    }

    #[inline]
    pub(crate) fn byte(&mut self, own: u8) {
        self.keep(&[own]);
        self.step(own.into());
        if let Some(count) = self.plain.get_mut(usize::from(own)) {
            *count = count.wrapping_add(1);
        }
    }

    /// These are there so many bytes before.
    #[inline]
    pub(crate) fn repeat(&mut self, own: &[u8], back: usize) {
        self.keep(own);
        let length = u32::try_from(own.len().saturating_sub(3)).unwrap_or(0);
        let back = u32::try_from(back.saturating_sub(1)).unwrap_or(0);
        self.step(REPEATS | length.wrapping_shl(16) | back);
        if let Some(count) = self.plain.get_mut(long(length).0) {
            *count = count.wrapping_add(1);
        }
        if let Some(count) = self.far.get_mut(far(back).0) {
            *count = count.wrapping_add(1);
        }
    }

    /// Writes all in the way that takes the least, and begins anew.
    pub(crate) fn write(
        &mut self,
        is_last: bool,
        to: &mut Vec<u8>,
        bits: &mut Writer,
    ) -> Result<(), Error> {
        self.plain[END] = 1;
        let own = Codes::of(&self.plain, &self.far);
        let fixed = Codes::fixed();
        let sizes = [&own, &fixed].map(|own| own.size(&self.plain, &self.far));
        // (With the bits that a byte is filled up with, at the worst.)
        let raw = u64::try_from(self.raw.len()).unwrap_or(0).saturating_mul(8).saturating_add(42);
        let best = sizes[0].min(sizes[1]);
        let room = if self.is_raw { best.min(raw) } else { best };
        reserve(to, usize::try_from(room.div_ceil(8)).unwrap_or(usize::MAX).saturating_add(16))?;
        let kind = |own: u32| Bits { own: own.wrapping_shl(1) | u32::from(is_last), count: 3 };
        if self.is_raw && raw <= best {
            bits.put(kind(0), to);
            bits.align(to);
            let size = u16::try_from(self.raw.len()).unwrap_or(0);
            to.extend_from_slice(&size.to_le_bytes());
            to.extend_from_slice(&(!size).to_le_bytes());
            to.extend_from_slice(&self.raw);
        } else if sizes[1] <= sizes[0] {
            bits.put(kind(1), to);
            fixed.write(&self.steps, bits, to);
        } else {
            bits.put(kind(2), to);
            own.head.iter().for_each(|own| bits.put(*own, to));
            own.write(&self.steps, bits, to);
        }
        self.steps.clear();
        self.raw.clear();
        self.is_raw = true;
        self.plain = [0; PLAIN];
        self.far = [0; FAR];
        Ok(())
    }
}

/// The codes of a block, and how they are said.
struct Codes {
    plain: [Bits; PLAIN],
    far: [Bits; FAR],
    head: Head,
}

/// What says the codes of a block: 3 numbers, 19 lengths of codes for lengths, and two for each length at the most.
type Head = List<{ 3 + LONG + 2 * (PLAIN + FAR) }>;

/// So many bits one after the other, at the most.
struct List<const N: usize> {
    own: [Bits; N],
    count: usize,
}

impl<const N: usize> List<N> {
    const EMPTY: Self = Self { own: [Bits { own: 0, count: 0 }; N], count: 0 };

    fn put(&mut self, own: u32, count: u32) {
        if let Some(to) = self.own.get_mut(self.count) {
            *to = Bits { own, count };
            self.count = self.count.saturating_add(1);
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Bits> {
        self.own.iter().take(self.count)
    }
}

impl Codes {
    /// Those that are always the same (3.2.6).
    fn fixed() -> Self {
        // (Two numbers more have codes, which nothing is said with, but the codes of others depend on them.)
        let mut all = [8u8; PLAIN + 2];
        all.iter_mut().take(256).skip(144).for_each(|own| *own = 9);
        all.iter_mut().take(280).skip(256).for_each(|own| *own = 7);
        let all = codes(&all);
        let mut plain = [Bits::default(); PLAIN];
        plain.iter_mut().zip(all).for_each(|(to, own)| *to = own);
        let mut far = [Bits::default(); FAR];
        for (to, own) in far.iter_mut().zip(0u32..) {
            *to = Bits { own: own.reverse_bits().wrapping_shr(27), count: 5 };
        }
        Self { plain, far, head: Head::EMPTY }
    }

    /// Those that fit what is there.
    fn of(plain: &[u32; PLAIN], far: &[u32; FAR]) -> Self {
        // (At least two codes for each: some readers want all codes to be used.)
        let (mut plain, mut far) = (*plain, *far);
        two(&mut plain);
        two(&mut far);
        let plain = code_lengths(&plain, LONGEST);
        let far = code_lengths(&far, LONGEST);
        Self { head: head(&plain, &far), plain: codes(&plain), far: codes(&far) }
    }

    /// How many bits a block takes with them.
    fn size(&self, plain: &[u32; PLAIN], far: &[u32; FAR]) -> u64 {
        /// Bits after the numbers of lengths, from 265 on one more for each four; and of distances, from 4 on one more for each two.
        fn more(own: usize, from: usize, step: usize) -> u32 {
            let own = own.checked_sub(from).and_then(|own| own.checked_div(step));
            own.and_then(|own| u32::try_from(own).ok()).map_or(0, |own| own.saturating_add(1))
        }
        let sum = |codes: &[Bits], counts: &[u32], from: usize, step: usize| {
            let each = (0..usize::MAX).zip(codes.iter().zip(counts));
            each.fold(0u64, |sum, (at, (code, count))| {
                let more = if at == 285 { 0 } else { more(at, from, step) };
                let long = u64::from(code.count.saturating_add(more));
                sum.saturating_add(long.saturating_mul((*count).into()))
            })
        };
        let head = self.head.iter().fold(3, |sum: u64, own| sum.saturating_add(own.count.into()));
        head.saturating_add(sum(&self.plain, plain, 265, 4))
            .saturating_add(sum(&self.far, far, 4, 2))
    }

    /// Writes steps, and the end. (There is room for them.)
    fn write(&self, steps: &[u32], bits: &mut Writer, to: &mut Vec<u8>) {
        let plain = |own: usize| self.plain.get(own).copied().unwrap_or_default();
        for step in steps {
            if step & REPEATS == 0 {
                bits.put(plain(usize::try_from(*step).unwrap_or(0)), to);
            } else {
                let (number, more) = long(step.wrapping_shr(16) & 0xFF);
                bits.put(plain(number), to);
                bits.put(more, to);
                let (number, more) = far(step & 0xFFFF);
                bits.put(self.far.get(number).copied().unwrap_or_default(), to);
                bits.put(more, to);
            }
        }
        bits.put(plain(END), to);
    }
}

/// Has at least two numbers used.
fn two(counts: &mut [u32]) {
    let used =
        counts.iter().filter(|own| **own > 0).fold(0usize, |count, _| count.saturating_add(1));
    let free = counts.iter_mut().filter(|own| **own == 0);
    free.take(2usize.saturating_sub(used)).for_each(|own| *own = 1);
}

/// Says how long the codes are (3.2.7): with codes of their own, and what is repeated only once.
fn head(plain: &[u8; PLAIN], far: &[u8; FAR]) -> Head {
    let used = |own: &[u8], least: usize| {
        let zeros = own
            .iter()
            .rev()
            .take_while(|own| **own == 0)
            .fold(0usize, |count, _| count.saturating_add(1));
        own.len().saturating_sub(zeros).max(least)
    };
    let (count, fars) = (used(plain, 257), used(far, 1));
    let mut all = [0u8; PLAIN + FAR];
    let from = plain.iter().take(count).chain(far.iter().take(fars));
    all.iter_mut().zip(from).for_each(|(to, own)| *to = *own);
    let mut rest = all.get(..count.saturating_add(fars)).unwrap_or_default();
    // Each number, with the bits after it.
    let mut steps = List::<{ PLAIN + FAR }>::EMPTY;
    let mut before = None;
    while let Some(own) = rest.first().copied() {
        let same = rest
            .iter()
            .take_while(|next| **next == own)
            .fold(0usize, |count, _| count.saturating_add(1));
        let (number, bits, least, taken) = match own {
            0 if same >= 11 => (18, 7, 11, same.min(138)),
            0 if same >= 3 => (17, 3, 3, same),
            _ if same >= 3 && before == Some(own) => (16, 2, 3, same.min(6)),
            _ => (u32::from(own), 0, 1, 1),
        };
        let more = u32::try_from(taken.saturating_sub(least)).unwrap_or(0);
        steps.put(number | more.wrapping_shl(8), bits);
        before = Some(own);
        rest = rest.get(taken..).unwrap_or_default();
    }
    let mut counts = [0u32; LONG];
    for step in steps.iter() {
        if let Some(count) = counts.get_mut(usize::try_from(step.own & 0xFF).unwrap_or(0)) {
            *count = count.saturating_add(1);
        }
    }
    two(&mut counts);
    let longs = code_lengths(&counts, LONG_MOST);
    let codes = codes(&longs);
    let unused = ORDER
        .iter()
        .rev()
        .take_while(|own| longs.get(**own) == Some(&0))
        .fold(0usize, |count, _| count.saturating_add(1));
    let said = LONG.saturating_sub(unused).max(4);
    let mut to = Head::EMPTY;
    let small = |own: usize, less: usize| u32::try_from(own.saturating_sub(less)).unwrap_or(0);
    to.put(small(count, 257), 5);
    to.put(small(fars, 1), 5);
    to.put(small(said, 4), 4);
    for own in ORDER.iter().take(said) {
        to.put(longs.get(*own).copied().unwrap_or(0).into(), 3);
    }
    for step in steps.iter() {
        let code = codes.get(usize::try_from(step.own & 0xFF).unwrap_or(0)).copied();
        let code = code.unwrap_or_default();
        to.put(code.own, code.count);
        if step.count > 0 {
            to.put(step.own.wrapping_shr(8), step.count);
        }
    }
    to
}
