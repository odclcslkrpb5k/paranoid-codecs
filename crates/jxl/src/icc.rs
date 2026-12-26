//! A colour profile's bytes, of what is stored: commands, and what differs from what was to be expected (Annex E).

use crate::num::{at, rem, size as long};
use crate::{Error, push};

/// Bytes of the header of any ICC profile (ICC.1, 7.2).
const HEADER: usize = 128;
/// What a header is taken to hold, but for its first four bytes: where, and what.
const EXPECTED: [(usize, &[u8]); 6] = [
    (8, &[4]),
    (12, b"mntrRGB XYZ "),
    (36, b"acsp"),
    (70, &[246, 214]),
    (73, &[1]),
    (78, &[211, 45]),
];
/// Names of tags, from command 4 on.
const TAGS: [&[u8; 4]; 17] = [
    b"cprt", b"wtpt", b"bkpt", b"rXYZ", b"gXYZ", b"bXYZ", b"kXYZ", b"rTRC", b"gTRC", b"bTRC",
    b"kTRC", b"chad", b"desc", b"chrm", b"dmnd", b"dmdd", b"lumi",
];
/// Names of kinds of data, from command 16 on.
const KINDS: [&[u8; 4]; 8] =
    [b"XYZ ", b"desc", b"text", b"mluc", b"para", b"curv", b"sf32", b"gbd "];

/// What is said of a file where its profile ends too soon.
const SHORT: Error = Error::Corrupt("a colour profile cut short");
/// What is said of a file where its profile is unpacked by commands that make no sense.
const WRONG: Error = Error::Corrupt("the commands of a colour profile");
type R<T> = Result<T, Error>;

/// Bytes, from the first on.
struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> R<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(count).ok_or(SHORT)?;
        self.0 = rest;
        Ok(own)
    }
    fn byte(&mut self) -> R<u8> {
        self.take(1)?.first().copied().ok_or(SHORT)
    }
    /// A number in sevens of bits, the lowest first; of 32 bits at most.
    fn number(&mut self) -> R<u32> {
        let mut v = 0u64;
        for shift in (0u32..63).step_by(7) {
            let byte = self.byte()?;
            v |= u64::from(byte & 127).wrapping_shl(shift);
            if byte < 128 {
                return u32::try_from(v).map_err(|_e| WRONG);
            }
        }
        Err(WRONG)
    }
    fn size(&mut self) -> R<usize> {
        self.number().map(long)
    }
}

/// The largest profile there may be: far more than any has.
const MOST: usize = 1 << 22;

/// The profile itself.
pub(crate) fn unpack(packed: &[u8]) -> R<Vec<u8>> {
    let mut data = Bytes(packed);
    let size = data.size()?;
    if size > MOST {
        return Err(Error::Unsupported("so large a colour profile"));
    }
    let count = data.size()?;
    let mut commands = Bytes(data.take(count)?);
    let mut out = Vec::new();
    out.try_reserve_exact(size).map_err(|_e| Error::OutOfMemory)?;
    header(size, &mut data, &mut out)?;
    if out.len() < size {
        tags(&mut commands, &mut data, &mut out, size)?;
        while !commands.0.is_empty() {
            content(&mut commands, &mut data, &mut out, size)?;
        }
    }
    if out.len() != size || !data.0.is_empty() || !commands.0.is_empty() {
        return Err(WRONG);
    }
    Ok(out)
}

fn header(size: usize, data: &mut Bytes<'_>, out: &mut Vec<u8>) -> R<()> {
    let mut expected = [0u8; HEADER];
    let long = u32::try_from(size).map_err(|_e| WRONG)?.to_be_bytes();
    let mut expect = |from: usize, what: &[u8]| {
        expected.iter_mut().skip(from).zip(what).for_each(|(slot, v)| *slot = *v);
    };
    expect(0, &long);
    for (from, what) in EXPECTED {
        expect(from, what);
    }
    for i in 0..HEADER.min(size) {
        let name = [at(out, 40usize), at(out, 41usize)];
        let own = match (i, name) {
            // Who made it is who made the way of making it.
            (80..=83, _) => at(out, i.wrapping_sub(76)),
            (41..=43, [b'A', _]) => at(b"PPL", i.wrapping_sub(41)),
            (41..=43, [b'M', _]) => at(b"SFT", i.wrapping_sub(41)),
            (42 | 43, [b'S', b'G']) => at(b"I ", i.wrapping_sub(42)),
            (42 | 43, [b'S', b'U']) => at(b"NW", i.wrapping_sub(42)),
            _ => at(&expected, i),
        };
        push(out, data.byte()?.wrapping_add(own))?;
    }
    Ok(())
}

/// More bytes, if they do not make it larger than it is to be.
fn more(out: &mut Vec<u8>, size: usize, bytes: impl IntoIterator<Item = u8>) -> R<()> {
    for v in bytes {
        if out.len() >= size {
            return Err(WRONG);
        }
        push(out, v)?;
    }
    Ok(())
}

fn tags(commands: &mut Bytes<'_>, data: &mut Bytes<'_>, out: &mut Vec<u8>, size: usize) -> R<()> {
    let Some(count) = commands.number()?.checked_sub(1) else { return Ok(()) };
    more(out, size, count.to_be_bytes())?;
    let mut put = |tag: &[u8], start: u32, long: u32| {
        more(out, size, tag.iter().copied())?;
        more(out, size, start.to_be_bytes())?;
        more(out, size, long.to_be_bytes())
    };
    let far = |a: u32, b: u32| a.checked_add(b).ok_or(WRONG);
    let mut last = (count.checked_mul(12).and_then(|v| v.checked_add(128)), 0u32);
    while !commands.0.is_empty() {
        let command = commands.byte()?;
        let code = command & 63;
        let tag: &[u8] = match code {
            0 => break,
            1 => data.take(4)?,
            2 => b"rTRC",
            3 => b"rXYZ",
            _ => *TAGS.get(usize::from(code).wrapping_sub(4)).ok_or(WRONG)?,
        };
        let start =
            if command & 64 != 0 { commands.number()? } else { far(last.0.ok_or(WRONG)?, last.1)? };
        let long = match tag {
            _ if command & 128 != 0 => commands.number()?,
            b"rXYZ" | b"gXYZ" | b"bXYZ" | b"kXYZ" | b"wtpt" | b"bkpt" | b"lumi" => 20,
            _ => last.1,
        };
        last = (Some(start), long);
        put(tag, start, long)?;
        if code == 2 {
            put(b"gTRC", start, long)?;
            put(b"bTRC", start, long)?;
        }
        if code == 3 {
            let second = far(start, long)?;
            put(b"gXYZ", second, long)?;
            put(b"bXYZ", far(second, long)?, long)?;
        }
    }
    Ok(())
}

/// Numbers of `width` bytes, stored all first bytes first.
fn mixed(data: &[u8], width: usize) -> impl Iterator<Item = u8> + '_ {
    let rows = crate::num::parts(data.len(), width).max(1);
    (0..rows).flat_map(move |row| {
        let places = (0..width).map(move |i| i.wrapping_mul(rows).wrapping_add(row));
        places.map_while(|place| data.get(place).copied())
    })
}

fn content(
    commands: &mut Bytes<'_>,
    data: &mut Bytes<'_>,
    out: &mut Vec<u8>,
    size: usize,
) -> R<()> {
    match commands.byte()? {
        1 => more(out, size, data.take(commands.size()?)?.iter().copied()),
        2 => more(out, size, mixed(data.take(commands.size()?)?, 2)),
        3 => more(out, size, mixed(data.take(commands.size()?)?, 4)),
        4 => foretold(commands, data, out, size),
        10 => {
            more(out, size, *b"XYZ \0\0\0\0")?;
            more(out, size, data.take(12)?.iter().copied())
        }
        kind => {
            let name = usize::from(kind).checked_sub(16).and_then(|k| KINDS.get(k)).ok_or(WRONG)?;
            more(out, size, **name)?;
            more(out, size, [0; 4])
        }
    }
}

/// Numbers of one, two or four bytes, less what those before make likely.
fn foretold(
    commands: &mut Bytes<'_>,
    data: &mut Bytes<'_>,
    out: &mut Vec<u8>,
    size: usize,
) -> R<()> {
    let flags = commands.byte()?;
    let width = match flags & 3 {
        0 => 1usize,
        1 => 2,
        3 => 4,
        _ => return Err(WRONG),
    };
    let order = flags.wrapping_shr(2) & 3;
    let stride = if flags & 16 != 0 { commands.size()? } else { width };
    if order == 3 || stride < width || out.len().saturating_sub(1) / 4 < stride {
        return Err(WRONG);
    }
    let start = out.len();
    for (i, by) in crate::num::numbered(mixed(data.take(commands.size()?)?, width)) {
        // The number this byte is of, as it was one, two and three strides before.
        let place = rem(i, width);
        let own = start.saturating_add(i.wrapping_sub(place));
        let before = |times: usize| {
            let from = own.saturating_sub(stride.saturating_mul(times));
            // (As in libjxl: of bytes that are not all there yet, none count.)
            let all = out.get(from..from.saturating_add(width)).unwrap_or_default();
            all.iter().fold(0u32, |v, b| v.wrapping_shl(8) | u32::from(*b))
        };
        let (a, b, c) = (before(1), before(2), before(3));
        let v = match order {
            0 => a,
            1 => a.wrapping_mul(2).wrapping_sub(b),
            _ => a.wrapping_sub(b).wrapping_mul(3).wrapping_add(c),
        };
        let v = at(v.to_be_bytes().get(4usize.wrapping_sub(width)..).unwrap_or_default(), place);
        more(out, size, [by.wrapping_add(v)])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![expect(clippy::arithmetic_side_effects, reason = "a test of a few small numbers")]

    use super::{HEADER, unpack};

    /// A profile of these commands and this data, after a header that is `begun` where that says so, and no tags.
    fn made(begun: &[(usize, u8)], commands: &[u8], data: &[u8], more: usize) -> Vec<u8> {
        let mut head = [0u8; HEADER];
        for &(at, v) in begun {
            head[at] = v;
        }
        // (Sizes are of 7 bits each byte.)
        let size = u16::try_from(HEADER + more).unwrap();
        let size = [u8::try_from(size & 127 | 128).unwrap(), u8::try_from(size >> 7).unwrap()];
        let count = u8::try_from(commands.len() + 1).unwrap();
        unpack(&[&size[..], &[count, 0], commands, &head, data].concat()).unwrap()
    }

    #[test]
    fn who_made_it_is_known_by_two_letters() {
        for name in [b"APPL", b"MSFT", b"SGI ", b"SUNW"] {
            // (An A or M is enough.)
            let known = if name[0] == b'S' { 2 } else { 1 };
            let begun: Vec<_> = (40..40 + known).map(|at| (at, name[at - 40])).collect();
            let own = made(&[&begun[..], &[(4, 7), (5, 8)]].concat(), &[1, 1], &[0], 1);
            assert_eq!(own[40..44], *name);
            // Who made it is who made the way of making it.
            assert_eq!(own[80..84], own[4..8]);
            assert_eq!((own[4], own[5]), (7, 8));
        }
    }

    /// Numbers that go on as they began have nothing said of them but 0: the same, by even steps, or by steps of even steps.
    #[test]
    fn numbers_go_on_as_they_began() {
        for (flags, width) in [(0u8, 1usize), (1, 2), (3, 4)] {
            for order in 0..3u8 {
                for each in 1..3usize {
                    let one = |i: usize| {
                        // `each` lines of numbers in turn, whose place in theirs is `n`.
                        let (n, line) =
                            (u32::try_from(i / each).unwrap(), u32::try_from(i % each).unwrap());
                        let v = match order {
                            0 => 201 + line,
                            1 => 3 + n * (5 + line * 90),
                            _ => 7 + n * n * (3 + line * 40) + n,
                        };
                        v.wrapping_mul(if width == 4 { 70_001 } else { 1 }).to_be_bytes()
                    };
                    let all: Vec<u8> =
                        (0..9 * each).flat_map(|i| one(i)[4 - width..].to_vec()).collect();
                    // Three of each line as they are, and then the rest with something added to its first byte.
                    let begun = 3 * each * width;
                    let count = all.len() - begun;
                    let byte = |v: usize| u8::try_from(v).unwrap();
                    let stride = if each > 1 { vec![byte(each * width)] } else { Vec::new() };
                    let told = flags | order << 2 | if each > 1 { 16 } else { 0 };
                    let commands =
                        [&[1, byte(begun), 4, told], &stride[..], &[byte(count)]].concat();
                    let data = [&all[..begun], &vec![0; count]].concat();
                    let own = made(&[], &commands, &data, all.len());
                    assert_eq!(own[HEADER..], all, "{width} {order} {each}");
                }
            }
        }
    }

    /// Of numbers of more than one byte all first bytes are stored first.
    #[test]
    fn what_is_said_of_a_number_is_added_by_bytes() {
        let own = made(&[], &[1, 4, 4, 1, 4], &[1, 255, 1, 255, 2, 3, 4, 5], 8);
        assert_eq!(own[HEADER..], [1, 255, 1, 255, 3, 3, 6, 8]);
    }
}
