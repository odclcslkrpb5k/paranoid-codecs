//! Lossless images (RFC 9649, 3): prefix codes, copies, a cache of colours, and four transforms that are
//! undone at the end. Also what alpha is compressed with beside a lossy image.

use crate::bits::Bits;
use crate::{Error, Meter, zeroed};

/// Units of work a pixel decoded; and one that a transform is undone for.
const PIXEL_WORK: u64 = 12;
const UNDO_WORK: u64 = 8;
/// Units of work a prefix code, and each entry of its table and symbol it is for.
const CODE_WORK: u64 = 256;
const ENTRY_WORK: u64 = 4;

/// Bits looked up at once; longer codes have a second table.
const ROOT: u32 = 8;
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

    /// The next symbol.
    #[inline]
    fn symbol(&self, code: Code, bits: &mut Bits<'_>) -> usize {
        let place = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
        let window = bits.window();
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
}

fn entry(value: usize, bits: u32) -> u32 {
    u32::try_from(value).unwrap_or(0).wrapping_shl(8) | bits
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
        let mut pixels = zeroed(count, 0u32)?;
        let mut cache = Cache { colours: zeroed(cache_size, 0u32)?, bits: cache_bits };
        let across = squares(width, part_bits);
        let of = |x: usize, y: usize| -> Group {
            let place = y
                .wrapping_shr(part_bits)
                .wrapping_mul(across)
                .wrapping_add(x.wrapping_shr(part_bits));
            let part = parts.get(place).copied().unwrap_or(0);
            all.get(usize::try_from(part).unwrap_or(0)).copied().unwrap_or_default()
        };
        // (Without parts, all is one.)
        let mask = if parts.is_empty() {
            usize::MAX
        } else {
            1usize.wrapping_shl(part_bits).wrapping_sub(1)
        };
        let (mut at, mut x, mut y) = (0usize, 0usize, 0usize);
        let mut group = of(0, 0);
        while at < count {
            if x & mask == 0 {
                group = of(x, y);
            }
            let green = tables.symbol(group[0], &mut self.bits);
            if green < LITERALS {
                let red = tables.symbol(group[1], &mut self.bits);
                let blue = tables.symbol(group[2], &mut self.bits);
                let alpha = tables.symbol(group[3], &mut self.bits);
                if self.bits.is_over() {
                    break;
                }
                let own = [blue, green, red, alpha].map(|v| u8::try_from(v).unwrap_or(0));
                let pixel = u32::from_le_bytes(own);
                if let Some(slot) = pixels.get_mut(at) {
                    *slot = pixel;
                }
                cache.add(pixel);
                at = at.wrapping_add(1);
                x = x.wrapping_add(1);
                if x >= width {
                    (x, y) = (0, y.wrapping_add(1));
                }
                continue;
            }
            let Some(length) = green.checked_sub(LITERALS).filter(|&length| length < LENGTHS)
            else {
                let k = green.wrapping_sub(LITERALS.wrapping_add(LENGTHS));
                let Some(&pixel) = cache.colours.get(k) else { break };
                if self.bits.is_over() {
                    break;
                }
                if let Some(slot) = pixels.get_mut(at) {
                    *slot = pixel;
                }
                cache.add(pixel);
                at = at.wrapping_add(1);
                x = x.wrapping_add(1);
                if x >= width {
                    (x, y) = (0, y.wrapping_add(1));
                }
                continue;
            };
            let length = self.amount(length);
            let distance = tables.symbol(group[4], &mut self.bits);
            let distance = far(self.amount(distance), width);
            if self.bits.is_over() || distance > at || length > count.saturating_sub(at) {
                break;
            }
            copy(&mut pixels, at, distance, length);
            for &pixel in pixels.get(at..at.wrapping_add(length)).unwrap_or_default() {
                if !cached {
                    break;
                }
                cache.add(pixel);
            }
            at = at.wrapping_add(length);
            x = at.checked_rem(width).unwrap_or(0);
            y = at.checked_div(width).unwrap_or(0);
            group = of(x, y);
        }
        Ok((pixels, at))
    }

    /// The prefix codes of so many parts of an image.
    fn groups(&mut self, count: usize, cache_size: usize) -> Result<(Tables, Vec<Group>), Error> {
        let mut tables = Tables::default();
        let mut all: Vec<Group> = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..count {
            let mut group = Group::default();
            let green = LITERALS.saturating_add(LENGTHS).saturating_add(cache_size);
            let sizes = [green, LITERALS, LITERALS, LITERALS, DISTANCES];
            for (code, size) in group.iter_mut().zip(sizes) {
                *code = self.code(&mut tables, size)?;
            }
            all.push(group);
        }
        Ok((tables, all))
    }

    /// A length or a distance from its prefix code, by the bits after it.
    fn amount(&mut self, prefix: usize) -> usize {
        if prefix < 4 {
            return prefix.wrapping_add(1);
        }
        let more = u32::try_from(prefix.wrapping_sub(2) / 2).unwrap_or(0);
        let from = (prefix & 1).wrapping_add(2).wrapping_shl(more);
        let rest = usize::try_from(self.bits.read(more)).unwrap_or(0);
        from.wrapping_add(rest).wrapping_add(1)
    }

    /// Reads one prefix code for `size` symbols.
    fn code(&mut self, tables: &mut Tables, size: usize) -> Result<Code, Error> {
        // What is said of all that is wrong with one.
        const WRONG: Error = Error::Corrupt("a prefix code that is none");
        // The most symbols there are: with the largest cache.
        let mut lengths = [0u8; LITERALS + LENGTHS + (1 << MAX_CACHE_BITS)];
        let lengths = lengths.get_mut(..size).ok_or(WRONG)?;
        if self.bits.read(1) == 1 {
            // One symbol or two.
            let two = self.bits.read(1) == 1;
            let wide = if self.bits.read(1) == 1 { 8 } else { 1 };
            let first = self.bits.read(wide);
            let second = two.then(|| self.bits.read(8));
            for symbol in [Some(first), second].into_iter().flatten() {
                let slot = lengths.get_mut(usize::try_from(symbol).unwrap_or(usize::MAX));
                *slot.ok_or(WRONG)? = 1;
            }
            return tables.build(lengths, self.meter)?.ok_or(WRONG);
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

/// Whichever of the pixels above and to the left is nearer to what a slope through them comes to.
fn select(above: u32, left: u32, corner: u32) -> u32 {
    let (above_, left_, corner_) = (above.to_le_bytes(), left.to_le_bytes(), corner.to_le_bytes());
    let mut more = 0i32;
    for ((&a, &l), &c) in above_.iter().zip(&left_).zip(&corner_) {
        more = more.wrapping_add(i32::from(l.abs_diff(c))).wrapping_sub(i32::from(a.abs_diff(c)));
    }
    if more <= 0 { above } else { left }
}

fn each(a: u32, b: u32, c: u32, of: impl Fn(i32, i32, i32) -> i32) -> u32 {
    let (a, b, c) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes());
    let mut out = [0u8; 4];
    for (slot, ((&a, &b), &c)) in out.iter_mut().zip(a.iter().zip(&b).zip(&c)) {
        let v = of(i32::from(a), i32::from(b), i32::from(c));
        *slot = u8::try_from(v.max(0)).unwrap_or(u8::MAX);
    }
    u32::from_le_bytes(out)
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
    fn along(
        own: &mut [u32],
        above: &[u32],
        left: u32,
        wrapped: u32,
        of: impl Fn(u32, u32, u32, u32) -> u32,
    ) -> u32 {
        let mut left = left;
        let corners = above.iter();
        let tops = above.iter().skip(1);
        let rights = above.iter().skip(2).copied().chain(std::iter::once(wrapped));
        for (pixel, ((&corner, &top), right)) in own.iter_mut().zip(corners.zip(tops).zip(rights)) {
            *pixel = add(*pixel, of(left, top, right, corner));
            left = *pixel;
        }
        left
    }
    let along = |own: &mut [u32], of: &dyn Fn(u32, u32, u32, u32) -> u32| {
        along(own, above, left, wrapped, of)
    };
    match kind {
        1 => along(own, &|l, _, _, _| l),
        2 => along(own, &|_, t, _, _| t),
        3 => along(own, &|_, _, r, _| r),
        4 => along(own, &|_, _, _, c| c),
        5 => along(own, &|l, t, r, _| average(average(l, r), t)),
        6 => along(own, &|l, _, _, c| average(l, c)),
        7 => along(own, &|l, t, _, _| average(l, t)),
        8 => along(own, &|_, t, _, c| average(c, t)),
        9 => along(own, &|_, t, r, _| average(t, r)),
        10 => along(own, &|l, t, r, c| average(average(l, c), average(t, r))),
        11 => along(own, &|l, t, _, c| select(t, l, c)),
        12 => along(own, &|l, t, _, c| each(l, t, c, |l, t, c| l.wrapping_add(t).wrapping_sub(c))),
        13 => along(own, &|l, t, _, c| {
            each(average(l, t), c, 0, |v, c, _| v.wrapping_add(v.wrapping_sub(c) / 2))
        }),
        _ => along(own, &|_, _, _, _| BLACK),
    }
}

/// Gives red and blue back what was taken from them.
fn colours(pixels: &mut [u32], width: usize, bits: u32, shares: &[u32]) {
    let across = squares(width, bits);
    let side = 1usize.wrapping_shl(bits);
    let share = |by: u8, of: u8| {
        i32::from(by.cast_signed()).wrapping_mul(i32::from(of.cast_signed())).wrapping_shr(5)
    };
    let more = |v: u8, by: i32| {
        let [low, ..] = i32::from(v).wrapping_add(by).to_le_bytes();
        low
    };
    for (y, row) in (0..usize::MAX).zip(pixels.chunks_mut(width.max(1))) {
        let shares = shares.get(y.wrapping_shr(bits).saturating_mul(across)..).unwrap_or_default();
        for (part, &by) in row.chunks_mut(side.max(1)).zip(shares) {
            let [green_red, green_blue, red_blue, _] = by.to_le_bytes();
            for pixel in part {
                let [blue, green, red, alpha] = pixel.to_le_bytes();
                let red = more(red, share(green_red, green));
                let blue = more(blue, share(green_blue, green).wrapping_add(share(red_blue, red)));
                *pixel = u32::from_le_bytes([blue, green, red, alpha]);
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
