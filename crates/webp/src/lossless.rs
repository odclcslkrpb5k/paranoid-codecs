//! Lossless images (RFC 9649, 3): prefix codes, copies, a cache of colours, and four transforms that are
//! undone at the end. Also what alpha is compressed with beside a lossy image.

use crate::bits::Bits;
use crate::{Error, Meter, zeroed};

/// Units of work a pixel decoded; and one that a transform is undone for.
const PIXEL_WORK: u64 = 12;
const UNDO_WORK: u64 = 8;
/// So many entries of all tables together make each pixel a unit dearer: 128 kB of them. The pixels of an image
/// whose parts have codes of their own are looked up all over the tables; where those are larger than what a
/// processor keeps near, each look-up waits for the memory. (Measured: some 330 ns a pixel for 64 MB.)
const ENTRIES_A_UNIT: usize = 1 << 15;
/// Units of work a prefix code, and each entry of its table and symbol it is for.
const CODE_WORK: u64 = 256;
const ENTRY_WORK: u64 = 4;

/// Bits looked up at once; longer codes have a second table.
const ROOT: u32 = 10;
const LONGEST: usize = 15;
/// A mark on an entry of the first table that leads to a second.
const FURTHER: u32 = 0x80;
/// The most entries of all tables together: 64 MB. (An image has up to 65536 groups of five codes,
/// each described by a few bytes; those of real images have a few hundred.)
const MAX_ENTRIES: usize = 1 << 24;

/// Symbols that are levels of a colour.
const LITERALS: usize = 256;
/// Prefix codes of lengths and of distances.
const LENGTHS: usize = 24;
const DISTANCES: usize = 40;
const MAX_CACHE_BITS: u32 = 11;

/// The order the lengths of code lengths come in.
const LENGTH_ORDER: [usize; 19] =
    [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// The nearest distances: how far to the left, and how many rows up.
const NEAR: [(i8, i8); 120] = [
    (0, 1),
    (1, 0),
    (1, 1),
    (-1, 1),
    (0, 2),
    (2, 0),
    (1, 2),
    (-1, 2),
    (2, 1),
    (-2, 1),
    (2, 2),
    (-2, 2),
    (0, 3),
    (3, 0),
    (1, 3),
    (-1, 3),
    (3, 1),
    (-3, 1),
    (2, 3),
    (-2, 3),
    (3, 2),
    (-3, 2),
    (0, 4),
    (4, 0),
    (1, 4),
    (-1, 4),
    (4, 1),
    (-4, 1),
    (3, 3),
    (-3, 3),
    (2, 4),
    (-2, 4),
    (4, 2),
    (-4, 2),
    (0, 5),
    (3, 4),
    (-3, 4),
    (4, 3),
    (-4, 3),
    (5, 0),
    (1, 5),
    (-1, 5),
    (5, 1),
    (-5, 1),
    (2, 5),
    (-2, 5),
    (5, 2),
    (-5, 2),
    (4, 4),
    (-4, 4),
    (3, 5),
    (-3, 5),
    (5, 3),
    (-5, 3),
    (0, 6),
    (6, 0),
    (1, 6),
    (-1, 6),
    (6, 1),
    (-6, 1),
    (2, 6),
    (-2, 6),
    (6, 2),
    (-6, 2),
    (4, 5),
    (-4, 5),
    (5, 4),
    (-5, 4),
    (3, 6),
    (-3, 6),
    (6, 3),
    (-6, 3),
    (0, 7),
    (7, 0),
    (1, 7),
    (-1, 7),
    (5, 5),
    (-5, 5),
    (7, 1),
    (-7, 1),
    (4, 6),
    (-4, 6),
    (6, 4),
    (-6, 4),
    (2, 7),
    (-2, 7),
    (7, 2),
    (-7, 2),
    (3, 7),
    (-3, 7),
    (7, 3),
    (-7, 3),
    (5, 6),
    (-5, 6),
    (6, 5),
    (-6, 5),
    (8, 0),
    (4, 7),
    (-4, 7),
    (7, 4),
    (-7, 4),
    (8, 1),
    (8, 2),
    (6, 6),
    (-6, 6),
    (8, 3),
    (5, 7),
    (-5, 7),
    (7, 5),
    (-7, 5),
    (8, 4),
    (6, 7),
    (-6, 7),
    (7, 6),
    (-7, 6),
    (8, 5),
    (7, 7),
    (-7, 7),
    (8, 6),
    (8, 7),
];

/// One prefix code: where its table begins among all, and which bits look into it.
#[derive(Debug, Clone, Copy, Default)]
struct Code {
    at: usize,
    mask: u32,
}

/// The codes of a part of the image: green, lengths and the cache; red; blue; alpha; distances.
type Group = [Code; 5];

/// A group's codes, and what they say that is the same for all of its pixels: alpha; and all but green.
#[derive(Debug, Clone, Copy, Default)]
struct Known {
    group: Group,
    alpha: Option<u32>,
    rest: Option<u32>,
}

/// Tables of all codes: entries of a symbol, or the place of a second table, and the bits it takes.
#[derive(Debug, Default)]
struct Tables {
    entries: Vec<u32>,
}

/// The low bits of `code`, the other way round.
fn reversed(code: u32, len: u32) -> u32 {
    code.reverse_bits().checked_shr(32u32.saturating_sub(len)).unwrap_or(0)
}

impl Tables {
    /// The table for symbols of these code lengths, 0 for those that have none. `None` unless the
    /// codes fill the space, as but a single one may not.
    fn build(&mut self, lengths: &[u8], meter: &mut Meter) -> Result<Option<Code>, Error> {
        meter.each(lengths.len(), ENTRY_WORK)?;
        meter.spend(CODE_WORK)?;
        let mut counts = [0u32; LONGEST + 1];
        for &len in lengths {
            if let Some(count) = counts.get_mut(usize::from(len)) {
                *count = count.saturating_add(1);
            }
        }
        counts[0] = 0;
        let at = self.entries.len();
        if counts.iter().fold(0u32, |sum, &n| sum.saturating_add(n)) == 1 {
            // A single symbol takes no bits.
            let symbol = lengths.iter().position(|&len| len > 0).unwrap_or(0);
            self.reserve(1)?;
            self.entries.push(entry(symbol, 0));
            return Ok(Some(Code { at, mask: 0 }));
        }
        // The first code of each length; past the last they must come out even.
        let mut firsts = [0u32; LONGEST + 1];
        let (mut code, mut longest) = (0u32, 0u32);
        for ((first, &count), len) in firsts.iter_mut().zip(&counts).zip(0u32..) {
            code = code.wrapping_shl(1);
            *first = code;
            code = code.saturating_add(count);
            if code > 1u32.wrapping_shl(len) {
                return Ok(None);
            }
            if count > 0 {
                longest = len;
            }
        }
        if code != 1 << LONGEST {
            return Ok(None);
        }
        let root = longest.min(ROOT);
        let mask = 1u32.wrapping_shl(root).wrapping_sub(1);
        let size = usize::try_from(mask).unwrap_or(0).saturating_add(1);
        // How long the longest code is of those that begin the same way.
        let mut longest_of = [0u32; 1 << ROOT];
        let mut next = firsts;
        let each = |next: &mut [u32; LONGEST + 1], len: u8| {
            let slot = next.get_mut(usize::from(len)).filter(|_| len > 0)?;
            let code = *slot;
            *slot = slot.wrapping_add(1);
            Some((reversed(code, u32::from(len)), u32::from(len)))
        };
        let place = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
        if longest > ROOT {
            for &len in lengths {
                if let Some((code, len)) = each(&mut next, len)
                    && len > ROOT
                    && let Some(slot) = longest_of.get_mut(place(code & mask))
                {
                    *slot = len.max(*slot);
                }
            }
        }
        self.reserve(size)?;
        self.entries.resize(at.saturating_add(size), 0);
        for (start, &longest) in (0..size).zip(&longest_of) {
            if longest > ROOT {
                let bits = longest.wrapping_sub(ROOT);
                let from = self.entries.len();
                let size = 1usize.wrapping_shl(bits);
                self.reserve(size)?;
                self.entries.resize(from.saturating_add(size), 0);
                if let Some(slot) = self.entries.get_mut(at.saturating_add(start)) {
                    *slot = entry(from.saturating_sub(at), bits | FURTHER);
                }
            }
        }
        meter.each(self.entries.len().saturating_sub(at), ENTRY_WORK)?;
        next = firsts;
        for (symbol, &len) in (0..lengths.len()).zip(lengths) {
            let Some((code, len)) = each(&mut next, len) else { continue };
            let (from, first, len, size) = if len > ROOT {
                let start = place(code & mask);
                let further = self.entries.get(at.saturating_add(start)).copied().unwrap_or(0);
                let bits = further & (FURTHER - 1);
                let from = at.saturating_add(place(further.wrapping_shr(8)));
                (from, code.wrapping_shr(ROOT), len.wrapping_sub(ROOT), 1usize.wrapping_shl(bits))
            } else {
                (at, code, len, size)
            };
            // Whatever the bits after it are.
            let step = 1usize.wrapping_shl(len);
            let mut k = place(first);
            while k < size {
                if let Some(slot) = self.entries.get_mut(from.saturating_add(k)) {
                    *slot = entry(symbol, len);
                }
                k = k.saturating_add(step);
            }
        }
        Ok(Some(Code { at, mask }))
    }

    fn reserve(&mut self, more: usize) -> Result<(), Error> {
        if self.entries.len().saturating_add(more) > MAX_ENTRIES {
            return Err(Error::Corrupt("more prefix codes than any image needs"));
        }
        self.entries.try_reserve(more).map_err(|_e| Error::OutOfMemory)
    }

    /// The next symbol, by itself.
    #[inline]
    fn symbol(&self, code: Code, bits: &mut Bits<'_>) -> usize {
        bits.fill();
        self.held_symbol(code, bits)
    }

    /// The next symbol, of whose bits (15 at most) all that there are must be held.
    #[inline]
    fn held_symbol(&self, code: Code, bits: &mut Bits<'_>) -> usize {
        let place = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
        let window = bits.held();
        let at = code.at.wrapping_add(place(window & code.mask));
        let mut found = self.entries.get(at).copied().unwrap_or(0);
        if found & FURTHER != 0 {
            bits.skip(ROOT);
            let mask = 1u32.wrapping_shl(found & (FURTHER - 1)).wrapping_sub(1);
            let from = code.at.wrapping_add(place(found.wrapping_shr(8)));
            let at = from.wrapping_add(place(window.wrapping_shr(ROOT) & mask));
            found = self.entries.get(at).copied().unwrap_or(0);
        }
        bits.skip(found & 0x7F);
        place(found.wrapping_shr(8))
    }

    /// A group's codes with what is the same for all of its pixels: what has one symbol only.
    fn known(&self, group: Group) -> Known {
        let [_, red, blue, alpha, _] = &group;
        let of = |code: &Code, by: u32| {
            let entry = self.entries.get(code.at).copied().unwrap_or(0);
            (code.mask == 0).then_some((entry.wrapping_shr(8) & 0xFF).wrapping_shl(by))
        };
        let alpha = of(alpha, 24);
        let rest = match (of(red, 16), of(blue, 0), alpha) {
            (Some(red), Some(blue), Some(alpha)) => Some(red | blue | alpha),
            _ => None,
        };
        Known { group, alpha, rest }
    }
}

fn entry(value: usize, bits: u32) -> u32 {
    u32::try_from(value).unwrap_or(0).wrapping_shl(8) | bits
}

/// All that says how an image is coded: its tables, its groups, and which of them each part has.
struct Codes {
    tables: Tables,
    all: Vec<Known>,
    parts: Vec<u32>,
    part_bits: u32,
}

/// Something done to the image before it was coded.
enum Transform {
    /// Each pixel is what is left of it after a guess by those before, of the kind its square has.
    Predict {
        bits: u32,
        kinds: Vec<u32>,
    },
    /// Red and blue are less by shares of green and red, which its square has.
    Colours {
        bits: u32,
        shares: Vec<u32>,
    },
    SubtractGreen,
    /// Pixels are numbers of colours, several to one when they are few.
    Palette {
        bits: u32,
        colours: Vec<u32>,
        width: usize,
    },
}

/// A decoded image: its pixels, alpha first, and how many rows are as they should be.
pub(crate) struct Decoded {
    pub(crate) pixels: Vec<u32>,
    pub(crate) rows: usize,
}

/// How many squares of `1 << bits` a side takes.
fn squares(side: usize, bits: u32) -> usize {
    side.div_ceil(1usize.wrapping_shl(bits).max(1))
}

struct Decoder<'a, 'm> {
    bits: Bits<'a>,
    meter: &'m mut Meter,
}

/// Decodes an image whose size is known, from after its header.
pub(crate) fn decode(
    data: &[u8],
    (width, height): (usize, usize),
    meter: &mut Meter,
) -> Result<Decoded, Error> {
    let mut decoder = Decoder { bits: Bits::new(data), meter };
    let mut transforms: Vec<Transform> = Vec::new();
    transforms.try_reserve_exact(4).map_err(|_e| Error::OutOfMemory)?;
    let mut coded = width;
    let mut seen = 0u32;
    while decoder.bits.read(1) == 1 {
        let kind = decoder.bits.read(2);
        if seen & 1u32.wrapping_shl(kind) != 0 {
            return Err(Error::Corrupt("the same transform twice"));
        }
        seen |= 1u32.wrapping_shl(kind);
        let transform = match kind {
            0 | 1 => {
                let bits = decoder.bits.read(3).wrapping_add(2);
                let own = decoder.image((squares(coded, bits), squares(height, bits)))?;
                if kind == 0 {
                    Transform::Predict { bits, kinds: own }
                } else {
                    Transform::Colours { bits, shares: own }
                }
            }
            2 => Transform::SubtractGreen,
            _ => {
                let count = decoder.bits.read(8).wrapping_add(1);
                let bits = match count {
                    0..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                let count = usize::try_from(count).unwrap_or(0);
                let mut colours = decoder.image((count, 1))?;
                // Each is what it is more than the one before.
                let mut last = 0;
                for colour in &mut colours {
                    last = add(*colour, last);
                    *colour = last;
                }
                let width = coded;
                coded = squares(coded, bits);
                Transform::Palette { bits, colours, width }
            }
        };
        if transforms.len() < 4 {
            transforms.push(transform);
        }
    }
    let (mut pixels, done) = decoder.coded((coded, height), true)?;
    let mut width = coded;
    for transform in transforms.iter().rev() {
        decoder.meter.each(pixels.len(), UNDO_WORK)?;
        match transform {
            Transform::Predict { bits, kinds } => predict(&mut pixels, width, *bits, kinds),
            Transform::Colours { bits, shares } => colours(&mut pixels, width, *bits, shares),
            Transform::SubtractGreen => {
                for pixel in &mut pixels {
                    let green = pixel.wrapping_shr(8) & 0xFF;
                    *pixel = add(*pixel, green.wrapping_shl(16) | green);
                }
            }
            Transform::Palette { bits, colours, width: own } => {
                pixels = unpacked(&pixels, width, *own, *bits, colours, decoder.meter)?;
                width = *own;
            }
        }
    }
    let rows = done.checked_div(coded).unwrap_or(0);
    // (What is guessed from rows that are not there is nothing.)
    for pixel in pixels.iter_mut().skip(rows.saturating_mul(width)) {
        *pixel = 0;
    }
    Ok(Decoded { pixels, rows })
}

impl Decoder<'_, '_> {
    /// An image that belongs to the description of another: all of it, or there is no use in it.
    fn image(&mut self, size: (usize, usize)) -> Result<Vec<u32>, Error> {
        let (pixels, done) = self.coded(size, false)?;
        if done < pixels.len() {
            return Err(Error::Corrupt("the lossless image's description ends early"));
        }
        Ok(pixels)
    }

    /// Pixels as they are coded, and how many of them there are before the data ends or is wrong. The
    /// `main` image may have different codes for its parts.
    fn coded(
        &mut self,
        (width, height): (usize, usize),
        main: bool,
    ) -> Result<(Vec<u32>, usize), Error> {
        let count = width.saturating_mul(height);
        self.meter.each(count, PIXEL_WORK)?;
        let cache_bits = if self.bits.read(1) == 1 { self.bits.read(4) } else { 0 };
        let cached = cache_bits > 0;
        if cache_bits > MAX_CACHE_BITS || (cached && cache_bits < 1) {
            return Err(Error::Corrupt("a cache of colours of no size there is"));
        }
        let cache_size = if cached { 1usize.wrapping_shl(cache_bits) } else { 0 };
        let mut parts = Vec::new();
        let (mut part_bits, mut groups) = (0, 1usize);
        if main && self.bits.read(1) == 1 {
            part_bits = self.bits.read(3).wrapping_add(2);
            parts = self.image((squares(width, part_bits), squares(height, part_bits)))?;
            for part in &mut parts {
                *part = part.wrapping_shr(8) & 0xFFFF;
                groups = groups.max(usize::try_from(*part).unwrap_or(0).saturating_add(1));
            }
        }
        let (tables, all) = self.groups(groups, cache_size)?;
        let far = u64::try_from(tables.entries.len() / ENTRIES_A_UNIT).unwrap_or(u64::MAX);
        self.meter.each(count, far)?;
        let cache = Cache { colours: zeroed(cache_size, 0u32)?, bits: cache_bits };
        let codes = Codes { tables, all, parts, part_bits };
        self.walk((width, height), &codes, cache)
    }

    /// The pixels of an image whose codes are known, and how many there are.
    fn walk(
        &mut self,
        (width, height): (usize, usize),
        codes: &Codes,
        mut cache: Cache,
    ) -> Result<(Vec<u32>, usize), Error> {
        let Codes { tables, all, parts, part_bits } = codes;
        let (part_bits, cached) = (*part_bits, cache.bits > 0);
        let count = width.saturating_mul(height);
        let mut pixels = zeroed(count, 0u32)?;
        let across = squares(width, part_bits);
        let nothing = Known::default();
        let of = |x: usize, y: usize| -> &Known {
            let place = y
                .wrapping_shr(part_bits)
                .wrapping_mul(across)
                .wrapping_add(x.wrapping_shr(part_bits));
            let part = parts.get(place).copied().unwrap_or(0);
            all.get(usize::try_from(part).unwrap_or(0)).unwrap_or(&nothing)
        };
        // How far from one pixel on its row its part goes; without parts, all is one.
        let side = 1usize.wrapping_shl(part_bits);
        let end_of = |at: usize, x: usize| {
            if parts.is_empty() {
                return count;
            }
            let end = (x | side.wrapping_sub(1)).wrapping_add(1).min(width);
            at.wrapping_add(end.wrapping_sub(x))
        };
        // (Held here, where the compiler can see that nothing else changes them.)
        let mut bits = std::mem::replace(&mut self.bits, Bits::new(&[]));
        let (mut at, mut stop) = (0usize, 0usize);
        let mut known = &nothing;
        while at < count {
            if at >= stop {
                let x = at.checked_rem(width).unwrap_or(0);
                known = of(x, at.checked_div(width).unwrap_or(0));
                stop = end_of(at, x);
                if let Some(rest) = known.rest
                    && known.group[0].mask == 0
                    && let green = tables.held_symbol(known.group[0], &mut bits)
                    && green < LITERALS
                {
                    // One colour all along, for which there are no bits.
                    let pixel = rest | u32::try_from(green).unwrap_or(0).wrapping_shl(8);
                    pixels.get_mut(at..stop.min(count)).unwrap_or_default().fill(pixel);
                    if cached {
                        cache.add(pixel);
                    }
                    at = stop;
                    continue;
                }
            }
            let Known { group, alpha, rest } = known;
            bits.fill();
            let green = tables.held_symbol(group[0], &mut bits);
            let pixel = if green < LITERALS {
                let green = u32::try_from(green).unwrap_or(0).wrapping_shl(8);
                if let Some(rest) = rest {
                    rest | green
                } else {
                    let of =
                        |v: usize, by: u32| u32::try_from(v & 0xFF).unwrap_or(0).wrapping_shl(by);
                    let red = of(tables.held_symbol(group[1], &mut bits), 16);
                    let blue = of(tables.held_symbol(group[2], &mut bits), 0);
                    let alpha = if let Some(alpha) = alpha {
                        *alpha
                    } else {
                        bits.fill();
                        of(tables.held_symbol(group[3], &mut bits), 24)
                    };
                    blue | green | red | alpha
                }
            } else if let Some(length) =
                green.checked_sub(LITERALS).filter(|&length| length < LENGTHS)
            {
                let length = amount(&mut bits, length);
                let distance = tables.symbol(group[4], &mut bits);
                let distance = far(amount(&mut bits, distance), width);
                if bits.is_over() || distance > at || length > count.saturating_sub(at) {
                    break;
                }
                copy(&mut pixels, at, distance, length);
                if cached {
                    let made = pixels.get(at..at.wrapping_add(length)).unwrap_or_default();
                    for &pixel in made {
                        cache.add(pixel);
                    }
                }
                at = at.wrapping_add(length);
                continue;
            } else {
                let k = green.wrapping_sub(LITERALS.wrapping_add(LENGTHS));
                let Some(&pixel) = cache.colours.get(k) else { break };
                pixel
            };
            if bits.is_over() {
                break;
            }
            if let Some(slot) = pixels.get_mut(at) {
                *slot = pixel;
            }
            if cached {
                cache.add(pixel);
            }
            at = at.wrapping_add(1);
        }
        self.bits = bits;
        Ok((pixels, at.min(count)))
    }

    /// The prefix codes of so many parts of an image.
    fn groups(&mut self, count: usize, cache_size: usize) -> Result<(Tables, Vec<Known>), Error> {
        let mut tables = Tables::default();
        let mut all: Vec<Known> = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..count {
            let mut group = Group::default();
            let green = LITERALS.saturating_add(LENGTHS).saturating_add(cache_size);
            let sizes = [green, LITERALS, LITERALS, LITERALS, DISTANCES];
            for (code, size) in group.iter_mut().zip(sizes) {
                *code = self.code(&mut tables, size)?;
            }
            all.push(tables.known(group));
        }
        Ok((tables, all))
    }

    /// Reads one prefix code for `size` symbols.
    fn code(&mut self, tables: &mut Tables, size: usize) -> Result<Code, Error> {
        // What is said of all that is wrong with one.
        const WRONG: Error = Error::Corrupt("a prefix code that is none");
        if self.bits.read(1) == 1 {
            // One symbol or two.
            let two = self.bits.read(1) == 1;
            let wide = if self.bits.read(1) == 1 { 8 } else { 1 };
            let first = usize::try_from(self.bits.read(wide)).unwrap_or(0);
            let second = if two { usize::try_from(self.bits.read(8)).unwrap_or(0) } else { first };
            if first >= size || second >= size {
                return Err(WRONG);
            }
            self.meter.spend(CODE_WORK)?;
            tables.reserve(2)?;
            let at = tables.entries.len();
            if first == second {
                tables.entries.push(entry(first, 0));
                return Ok(Code { at, mask: 0 });
            }
            tables.entries.push(entry(first.min(second), 1));
            tables.entries.push(entry(first.max(second), 1));
            return Ok(Code { at, mask: 1 });
        }
        // The lengths are coded themselves.
        let mut own = [0u8; LENGTH_ORDER.len()];
        let count = usize::try_from(self.bits.read(4)).unwrap_or(0).saturating_add(4);
        for &at in LENGTH_ORDER.iter().take(count) {
            if let Some(slot) = own.get_mut(at) {
                *slot = u8::try_from(self.bits.read(3)).unwrap_or(0);
            }
        }
        let keep = tables.entries.len();
        let code = tables.build(&own, self.meter)?.ok_or(WRONG)?;
        let mut left = size;
        if self.bits.read(1) == 1 {
            let wide = self.bits.read(3).wrapping_mul(2).wrapping_add(2);
            left = usize::try_from(self.bits.read(wide)).unwrap_or(0).saturating_add(2);
            if left > size {
                return Err(WRONG);
            }
        }
        // The most symbols there are: with the largest cache.
        let mut lengths = [0u8; LITERALS + LENGTHS + (1 << MAX_CACHE_BITS)];
        let lengths = lengths.get_mut(..size).ok_or(WRONG)?;
        let (mut at, mut last) = (0usize, 8u8);
        while at < size && left > 0 {
            left = left.wrapping_sub(1);
            let symbol = tables.symbol(code, &mut self.bits);
            if self.bits.is_over() {
                return Err(WRONG);
            }
            let (value, times) = match symbol {
                0..=15 => {
                    let len = u8::try_from(symbol).unwrap_or(0);
                    if len > 0 {
                        last = len;
                    }
                    (len, 1)
                }
                16 => (last, self.bits.read(2).wrapping_add(3)),
                17 => (0, self.bits.read(3).wrapping_add(3)),
                _ => (0, self.bits.read(7).wrapping_add(11)),
            };
            let times = usize::try_from(times).unwrap_or(0);
            let end = at.saturating_add(times);
            lengths.get_mut(at..end).ok_or(WRONG)?.fill(value);
            at = end;
        }
        tables.entries.truncate(keep);
        tables.build(lengths, self.meter)?.ok_or(WRONG)
    }
}

/// A length or a distance from its prefix code, by the bits after it.
#[inline]
fn amount(bits: &mut Bits<'_>, prefix: usize) -> usize {
    if prefix < 4 {
        return prefix.wrapping_add(1);
    }
    let more = u32::try_from(prefix.wrapping_sub(2) / 2).unwrap_or(0);
    let from = (prefix & 1).wrapping_add(2).wrapping_shl(more);
    let rest = usize::try_from(bits.read(more)).unwrap_or(0);
    from.wrapping_add(rest).wrapping_add(1)
}

/// Colours seen, each in the place its bits say.
struct Cache {
    colours: Vec<u32>,
    bits: u32,
}

impl Cache {
    #[inline]
    fn add(&mut self, colour: u32) {
        let at = 0x1E35_A7BDu32.wrapping_mul(colour).wrapping_shr(32u32.wrapping_sub(self.bits));
        if let Some(slot) = self.colours.get_mut(usize::try_from(at).unwrap_or(usize::MAX)) {
            *slot = colour;
        }
    }
}

/// A distance in pixels from its number: the first of them say how far to the side and up.
fn far(distance: usize, width: usize) -> usize {
    let Some(&(left, up)) = distance.checked_sub(1).and_then(|k| NEAR.get(k)) else {
        return distance.saturating_sub(NEAR.len());
    };
    let up = usize::try_from(up).unwrap_or(0);
    up.saturating_mul(width).saturating_add_signed(isize::from(left)).max(1)
}

/// Copies pixels from `distance` before `at` to there; those it has made too, if it is so near.
fn copy(pixels: &mut [u32], at: usize, distance: usize, length: usize) {
    let mut done = 0usize;
    while done < length {
        let to = at.wrapping_add(done);
        // (Twice as many each time, all of them the same few over and over.)
        let some = distance.saturating_add(done).min(length.wrapping_sub(done));
        let Some((before, after)) = pixels.split_at_mut_checked(to) else { return };
        let from = before.get(at.wrapping_sub(distance)..).unwrap_or_default();
        for (slot, &pixel) in after.iter_mut().zip(from).take(some) {
            *slot = pixel;
        }
        if some == 0 {
            return;
        }
        done = done.wrapping_add(some);
    }
}

/// Two pixels added, each of their four by itself.
#[inline]
fn add(a: u32, b: u32) -> u32 {
    // Every other of the four, so that none runs into the next.
    const HIGH: u32 = 0xFF00_FF00;
    let one = (a & HIGH).wrapping_add(b & HIGH) & HIGH;
    let other = (a & !HIGH).wrapping_add(b & !HIGH) & !HIGH;
    one | other
}

#[inline]
fn average(a: u32, b: u32) -> u32 {
    ((a ^ b) & 0xFEFE_FEFE).wrapping_shr(1).wrapping_add(a & b)
}

/// One in each of four numbers of sixteen bits.
const ONES: u64 = 0x0001_0001_0001_0001;

/// A pixel's four as numbers of sixteen bits, all in one.
#[inline]
fn apart(pixel: u32) -> u64 {
    let v = u64::from(pixel);
    let v = (v | v.wrapping_shl(16)) & 0x0000_FFFF_0000_FFFF;
    (v | v.wrapping_shl(8)) & ONES.wrapping_mul(0xFF)
}

/// The other way about, for numbers below 256.
#[inline]
fn together(v: u64) -> u32 {
    let v = (v | v.wrapping_shr(8)) & 0x0000_FFFF_0000_FFFF;
    u32::try_from((v | v.wrapping_shr(16)) & 0xFFFF_FFFF).unwrap_or(0)
}

/// Each held to a byte: `v` has them 256 more than they are, which is from 1 to 766. (By arithmetic: a
/// branch would be as good as random.)
#[inline]
fn held(v: u64) -> u64 {
    let most = v.wrapping_shr(9) & ONES;
    let some = (v.wrapping_shr(8) & ONES) | most;
    let all = |ones: u64| ones.wrapping_shl(8).wrapping_sub(ones);
    (v | all(most)) & all(some)
}

/// The pixel to the left and the one above, less the one between them.
#[inline]
fn slope(left: u64, above: u64, corner: u64) -> u64 {
    let more = above.wrapping_add(ONES.wrapping_mul(256)).wrapping_sub(corner);
    held(left.wrapping_add(more))
}

/// The mean of the pixel to the left and the one above, and half as much more as it is more than the one
/// between them, without what is less than one.
#[inline]
fn half_slope(left: u64, above: u64, corner: u64) -> u64 {
    let mean = left.wrapping_add(above).wrapping_shr(1) & ONES.wrapping_mul(0xFF);
    let more = mean.wrapping_add(ONES.wrapping_mul(256).wrapping_sub(corner));
    let less = !more.wrapping_shr(8) & ONES;
    let half = more.wrapping_add(mean.wrapping_mul(2)).wrapping_add(less).wrapping_shr(1);
    held((half & ONES.wrapping_mul(0x7FFF)).wrapping_add(ONES.wrapping_mul(128)))
}

/// Whichever of the pixels above and to the left is nearer to what a slope through them comes to.
#[inline]
fn select(left: u64, above: u64, corner: u64) -> u64 {
    let four = |v: u64| -> [i16; 4] {
        let [a, _, b, _, c, _, d, _] = v.to_le_bytes();
        [a, b, c, d].map(i16::from)
    };
    let corner = four(corner);
    let far = |v: u64| {
        let apart = four(v).into_iter().zip(corner).map(|(v, c)| v.wrapping_sub(c).wrapping_abs());
        apart.fold(0i16, i16::wrapping_add)
    };
    // (Which it is is as good as random: no branch.)
    std::hint::select_unpredictable(far(left) <= far(above), above, left)
}

/// What the first pixel is guessed to be: opaque black.
const BLACK: u32 = 0xFF00_0000;

/// Undoes the guesses.
fn predict(pixels: &mut [u32], width: usize, bits: u32, kinds: &[u32]) {
    let width = width.max(1);
    let across = squares(width, bits);
    let mut last = BLACK;
    let Some((first, _)) = pixels.split_at_mut_checked(width) else { return };
    for pixel in first {
        *pixel = add(*pixel, last);
        last = *pixel;
    }
    let height = pixels.len().checked_div(width).unwrap_or(0);
    for y in 1..height {
        let start = y.saturating_mul(width);
        let Some((before, own)) = pixels.split_at_mut_checked(start) else { return };
        let above = before.get(start.saturating_sub(width)..).unwrap_or_default();
        let own = own.get_mut(..width).unwrap_or_default();
        let Some(first) = own.first_mut() else { return };
        *first = add(*first, above.first().copied().unwrap_or(0));
        let (mut left, wrapped) = (*first, *first);
        let row = y.wrapping_shr(bits).saturating_mul(across);
        let kinds = kinds.get(row..).unwrap_or_default();
        let side = 1usize.wrapping_shl(bits);
        for (k, &kind) in (0..across).zip(kinds) {
            let from = k.saturating_mul(side).max(1);
            let to = k.saturating_add(1).saturating_mul(side).min(width);
            let own = own.get_mut(from..to).unwrap_or_default();
            let above = above.get(from.saturating_sub(1)..).unwrap_or_default();
            left = guess(own, above, left, wrapped, kind.wrapping_shr(8) & 15);
        }
    }
}

/// Undoes one kind of guess along part of a row: `above` begins one pixel before it, `left` is the pixel
/// before it, and `wrapped` what stands to the right of the row above: the first of this one.
fn guess(own: &mut [u32], above: &[u32], left: u32, wrapped: u32, kind: u32) -> u32 {
    let row = Row { own, above, left, wrapped };
    match kind {
        1 => row.along(|l, _, _, _| l),
        2 => row.along(|_, t, _, _| t),
        3 => row.along(|_, _, r, _| r),
        4 => row.along(|_, _, _, c| c),
        5 => row.along(|l, t, r, _| average(average(l, r), t)),
        6 => row.along(|l, _, _, c| average(l, c)),
        7 => row.along(|l, t, _, _| average(l, t)),
        8 => row.along(|_, t, _, c| average(c, t)),
        9 => row.along(|_, t, r, _| average(t, r)),
        10 => row.along(|l, t, r, c| average(average(l, c), average(t, r))),
        11 => row.along_wide(select),
        12 => row.along_wide(slope),
        13 => row.along_wide(half_slope),
        _ => row.along(|_, _, _, _| BLACK),
    }
}

struct Row<'r> {
    own: &'r mut [u32],
    above: &'r [u32],
    left: u32,
    wrapped: u32,
}

impl Row<'_> {
    /// The same for guesses from the pixel to the left, the one above and the one between them, all with
    /// their four apart: each waits for the one before, so nothing else is to be waited for.
    #[inline]
    fn along_wide(self, of: impl Fn(u64, u64, u64) -> u64) -> u32 {
        let Self { own, above, left, .. } = self;
        let mut last = apart(left);
        let mut corner = apart(above.first().copied().unwrap_or(0));
        for (pixel, &top) in own.iter_mut().zip(above.iter().skip(1)) {
            let top = apart(top);
            let sum = apart(*pixel).wrapping_add(of(last, top, corner));
            last = sum & ONES.wrapping_mul(0xFF);
            *pixel = together(last);
            corner = top;
        }
        together(last)
    }

    /// Adds to each pixel what `of` guesses from those to its left, above, above to the right and above to
    /// the left; the last.
    #[inline]
    fn along(self, of: impl Fn(u32, u32, u32, u32) -> u32) -> u32 {
        let Self { own, above, mut left, wrapped } = self;
        let mut corner = above.first().copied().unwrap_or(0);
        let above = above.get(1..).unwrap_or_default();
        // (Only the last of a row has nothing above to its right.)
        let whole = own.len().min(above.len().saturating_sub(1));
        let (most, rest) = own.split_at_mut_checked(whole).unwrap_or_default();
        for (pixel, near) in most.iter_mut().zip(above.windows(2)) {
            let &[top, right] = near else { break };
            *pixel = add(*pixel, of(left, top, right, corner));
            (left, corner) = (*pixel, top);
        }
        let after = above.get(whole..).unwrap_or_default();
        for (pixel, &top) in rest.iter_mut().zip(after) {
            *pixel = add(*pixel, of(left, top, wrapped, corner));
            (left, corner) = (*pixel, top);
        }
        left
    }
}

/// Gives red and blue back what was taken from them.
fn colours(pixels: &mut [u32], width: usize, bits: u32, shares: &[u32]) {
    let across = squares(width, bits);
    let side = 1usize.wrapping_shl(bits);
    // One byte of a pixel, the one `up` bits below its top, as a number with a sign.
    let signed = |pixel: u32, up: u32| pixel.wrapping_shl(up).cast_signed().wrapping_shr(24);
    for (y, row) in (0..usize::MAX).zip(pixels.chunks_mut(width.max(1))) {
        let shares = shares.get(y.wrapping_shr(bits).saturating_mul(across)..).unwrap_or_default();
        for (part, &by) in row.chunks_mut(side.max(1)).zip(shares) {
            let (green_red, green_blue, red_blue) = (signed(by, 24), signed(by, 16), signed(by, 8));
            // (In whole pixels, so that a processor does several at once.)
            for pixel in part {
                let own = *pixel;
                let green = signed(own, 16);
                let more = green.wrapping_mul(green_red).wrapping_shr(5).cast_unsigned();
                let red = own.wrapping_shr(16).wrapping_add(more) & 0xFF;
                let more = green.wrapping_mul(green_blue).wrapping_shr(5).cast_unsigned();
                let by_red = signed(red, 24).wrapping_mul(red_blue).wrapping_shr(5);
                let blue = own.wrapping_add(more).wrapping_add(by_red.cast_unsigned()) & 0xFF;
                *pixel = own & 0xFF00_FF00 | red.wrapping_shl(16) | blue;
            }
        }
    }
}

/// Numbers of colours as the colours; several numbers are in the green of one pixel.
fn unpacked(
    pixels: &[u32],
    from: usize,
    to: usize,
    bits: u32,
    colours: &[u32],
    meter: &mut Meter,
) -> Result<Vec<u32>, Error> {
    let height = pixels.len().checked_div(from).unwrap_or(0);
    let count = height.saturating_mul(to);
    meter.each(count, UNDO_WORK)?;
    let mut out = zeroed(count, 0u32)?;
    let wide = 8u32.wrapping_shr(bits);
    let mask = 1u32.wrapping_shl(wide).wrapping_sub(1);
    let several = 1usize.wrapping_shl(bits);
    for (own, row) in pixels.chunks(from.max(1)).zip(out.chunks_mut(to.max(1))) {
        for (&packed, slots) in own.iter().zip(row.chunks_mut(several.max(1))) {
            let mut numbers = packed.wrapping_shr(8) & 0xFF;
            for slot in slots {
                let number = usize::try_from(numbers & mask).unwrap_or(usize::MAX);
                *slot = colours.get(number).copied().unwrap_or(0);
                numbers = numbers.wrapping_shr(wide);
            }
        }
    }
    Ok(out)
}
