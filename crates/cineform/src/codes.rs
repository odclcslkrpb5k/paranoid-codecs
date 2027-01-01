//! Bits, and the codes of a band's numbers (SMPTE ST 2073-1, 10.4 and annex C).

use crate::tables::{Code, NEW, OLD};

/// How many bits are looked up first: nearly all codes are no longer, with the sign that comes after them.
const SHORT: u32 = 12;
/// How many bits of an entry say how long the code is, with its sign; and how many noughts it is for. Above them is the number that it stands for.
const LONG: u32 = 5;
const RUN: u32 = 9;
/// The number that stands for the end of a band.
pub(crate) const END: i32 = 256;
/// The largest number there is a code for, and as many below nought.
const MOST: i32 = 255;
/// How many numbers there are between these two, with both.
pub(crate) const COUNT: usize = 511;

/// What the next bits begin with, if that is known after so few; or else 0.
type Table = [i32; 1 << SHORT];

static NEWER: Table = lay(&NEW);
static OLDER: Table = lay(&OLD);

/// Lays codes out: each, with both signs if it has one, wherever the next bits begin with it.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_wrap,
    reason = "done by the compiler, which refuses what is out of bounds or too large; all numbers are of few bits"
)]
const fn lay(codes: &[Code]) -> Table {
    let mut all = [0; 1 << SHORT];
    let mut own = 0;
    while own < codes.len() {
        let (long, code, run, value) = codes[own];
        let signs = if value == 0 || value as i32 == END { 1 } else { 2 };
        let mut sign = 0;
        while sign < signs {
            let long = long + signs - 1;
            if long <= SHORT {
                let value = if sign == 0 { value as i32 } else { -(value as i32) };
                let entry = (value << (LONG + RUN)) | ((run as i32) << LONG) | long as i32;
                let first = ((code << (signs - 1)) | sign) << (SHORT - long);
                let mut at = 0;
                while at < 1 << (SHORT - long) {
                    all[(first + at) as usize] = entry;
                    at += 1;
                }
            }
            sign += 1;
        }
        own += 1;
    }
    all
}

/// How many numbers are written at once, and how many near nought can stand in an entry for that: from 15 below to 15 above.
const TOGETHER: usize = 4;
const NEAR: usize = 32;
/// Which of these is nought.
const NOUGHT: u8 = 16;

/// What the next bits begin with, as far as it is whole codes of noughts and of numbers near them: up to four numbers, or a longer run of noughts.
#[derive(Debug, Clone, Copy)]
struct Several {
    /// The numbers, each by its place among the near ones; what is after the last is nought.
    near: [u8; TOGETHER],
    /// How many numbers it is for, and how many bits. If there is nothing of the kind, both are 0.
    count: u16,
    long: u16,
}

static NEWER_SEVERAL: [Several; 1 << SHORT] = several(&NEWER);
static OLDER_SEVERAL: [Several; 1 << SHORT] = several(&OLDER);

/// Puts together what codes come one after the other in the same bits.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "done by the compiler, which refuses what is out of bounds or too large; all numbers are of few bits"
)]
const fn several(table: &Table) -> [Several; 1 << SHORT] {
    #[expect(clippy::large_stack_arrays, reason = "the compiler's, and not a program's")]
    let mut all = [Several { near: [NOUGHT; TOGETHER], count: 0, long: 0 }; 1 << SHORT];
    let mut at = 0;
    while at < all.len() {
        let own = &mut all[at];
        loop {
            // (What is after the bits is taken for noughts; codes that go beyond them are not taken.)
            let entry = table[(at << own.long) & ((1 << SHORT) - 1)];
            let long = own.long + (entry & ((1 << LONG) - 1)) as u16;
            let run = (entry >> LONG) as u16 & ((1 << RUN) - 1);
            let value = entry >> (LONG + RUN);
            let most = NOUGHT as i32;
            if entry == 0 || long > SHORT as u16 || value >= most || value <= -most {
                break;
            }
            let count = own.count + if value == 0 { run } else { 1 };
            if count as usize > TOGETHER && own.count > 0 {
                break;
            }
            if value != 0 {
                own.near[own.count as usize] = (NOUGHT as i32 + value) as u8;
            }
            own.count = count;
            own.long = long;
            if count as usize >= TOGETHER {
                break;
            }
        }
        at += 1;
    }
    all
}

/// The bits of a band, the highest of each byte first. What comes after its end is 0.
#[derive(Debug)]
struct Bits<'a> {
    rest: &'a [u8],
    /// The next bits, at the top; how many of these are of the band.
    own: u64,
    left: u32,
}

impl Bits<'_> {
    /// Makes sure that the next 32 bits are there.
    #[inline]
    fn fill(&mut self) {
        if self.left > 32 {
            return;
        }
        if let Some((four, rest)) = self.rest.split_first_chunk::<4>() {
            let four = u64::from(u32::from_be_bytes(*four));
            self.own |= four.wrapping_shl(32).wrapping_shr(self.left);
            self.left = self.left.wrapping_add(32);
            self.rest = rest;
        }
    }

    #[inline]
    fn skip(&mut self, bits: u32) -> bool {
        self.own = self.own.wrapping_shl(bits);
        let has = bits <= self.left;
        self.left = self.left.saturating_sub(bits);
        has
    }
}

/// How numbers that stand in codes become those of a band: `all[MOST + number]`.
pub(crate) type Steps = [i16; COUNT];

/// Which codes a band has, and how its numbers are spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Set {
    /// Of the first programs.
    Old,
    /// The standard's.
    Cubic,
    /// The same codes, but evenly spread.
    Even,
}

impl Set {
    /// How large a number is that stands for this one.
    pub(crate) fn spread(self, own: i32) -> i32 {
        match self {
            // From 40 on, and again from 54 on, each step is four times as large.
            Self::Old => {
                let far = own.wrapping_add(own.wrapping_sub(54).max(0).wrapping_mul(3));
                far.wrapping_add(far.wrapping_sub(40).max(0).wrapping_mul(3))
            }
            // (Annex F; 768 over 256 three times.)
            Self::Cubic => {
                let more = own.wrapping_mul(own).wrapping_mul(own).wrapping_mul(3);
                own.wrapping_add(more.wrapping_shr(16))
            }
            Self::Even => own,
        }
    }

    /// All numbers of a band whose step is so large.
    pub(crate) fn steps(self, step: i32) -> Steps {
        let mut all = [0; COUNT];
        for (own, number) in all.iter_mut().zip(MOST.wrapping_neg()..=MOST) {
            let far = self.spread(number.wrapping_abs()).saturating_mul(step);
            let far = if number < 0 { far.wrapping_neg() } else { far };
            *own = i16::try_from(far.clamp(i16::MIN.into(), i16::MAX.into())).unwrap_or(0);
        }
        all
    }
}

/// A longer code: how long it is with its sign, how many noughts it is for, and its number.
#[cold]
fn long(codes: &[Code], next: u64) -> (u32, usize, i32) {
    let next = u32::try_from(next.wrapping_shr(32)).unwrap_or(0);
    let top = |own: &Code| own.1.wrapping_shl(32u32.wrapping_sub(own.0));
    // (They are in order, and there is none that nothing begins with.)
    let after = codes.partition_point(|own| top(own) <= next);
    let Some(&(long, _, run, value)) = after.checked_sub(1).and_then(|own| codes.get(own)) else {
        return (0, 0, END);
    };
    let value = i32::from(value);
    if value == 0 || value == END {
        return (long, usize::from(run), value);
    }
    let is_less = next.wrapping_shl(long).wrapping_shr(31) > 0;
    (long.wrapping_add(1), usize::from(run), if is_less { value.wrapping_neg() } else { value })
}

/// Reads as many of a band's numbers as can be read several at a time, and gives what is left of `to`. It stops before anything that is not simply so.
fn fast<'a>(
    bits: &mut Bits<'_>,
    table: &[Several; 1 << SHORT],
    steps: &Steps,
    mut to: &'a mut [i16],
) -> &'a mut [i16] {
    let mut near = [0i16; NEAR];
    let from = usize::try_from(MOST).unwrap_or(0).saturating_sub(NOUGHT.into());
    for (own, step) in near.iter_mut().zip(steps.iter().skip(from)) {
        *own = *step;
    }
    loop {
        bits.fill();
        // (There are more than 32 bits now, unless it is the end: enough for two.)
        for _ in 0..2 {
            let place = usize::try_from(bits.own.wrapping_shr(64 - SHORT)).unwrap_or(0);
            let Some(own) = table.get(place) else { return to };
            let (long, count) = (u32::from(own.long), usize::from(own.count));
            if long == 0 || long > bits.left || count > to.len() {
                return to;
            }
            let Some(four) = to.first_chunk_mut::<TOGETHER>() else { return to };
            *four = own.near.map(|own| near.get(usize::from(own)).copied().unwrap_or(0));
            bits.skip(long);
            to = to.split_at_mut_checked(count).map_or(&mut [][..], |own| own.1);
        }
    }
}

/// Reads the numbers of a band into `to`, which has nothing but noughts; where a number is larger than the first of `large`, the next of the second
/// is meant. Whether all was there, and no more.
pub(crate) fn read(
    data: &[u8],
    set: Set,
    steps: &Steps,
    large: (i32, &[u8]),
    to: &mut [i16],
) -> bool {
    let (table, several, codes): (_, _, &[Code]) = if set == Set::Old {
        (&OLDER, &OLDER_SEVERAL, &OLD)
    } else {
        (&NEWER, &NEWER_SEVERAL, &NEW)
    };
    let mut bits = Bits { rest: data, own: 0, left: 0 };
    let mut large_ones = large.1.as_chunks::<2>().0.iter();
    // (Where a near number could be one of the large ones, each is looked at by itself.)
    let is_near = (1..NEAR / 2).zip(steps.iter().skip(COUNT / 2 + 1));
    let has_near = is_near.into_iter().all(|own| i32::from(*own.1) <= large.0);
    let mut rest = to;
    loop {
        if has_near {
            rest = fast(&mut bits, several, steps, rest);
        }
        bits.fill();
        let place = usize::try_from(bits.own.wrapping_shr(64 - SHORT)).unwrap_or(0);
        let entry = table.get(place).copied().unwrap_or(0);
        let (long, run, value) = if entry == 0 {
            long(codes, bits.own)
        } else {
            let run = entry.cast_unsigned().wrapping_shr(LONG) & ((1 << RUN) - 1);
            (
                entry.cast_unsigned() & ((1 << LONG) - 1),
                usize::try_from(run).unwrap_or(0),
                entry.wrapping_shr(LONG + RUN),
            )
        };
        if !bits.skip(long) {
            return false;
        }
        if value == 0 {
            // (That many, of which the last is passed by itself.)
            let Some((_, after)) = rest.split_at_mut_checked(run) else { return false };
            rest = after;
            continue;
        }
        if value == END {
            return rest.is_empty();
        }
        let Some((own, after)) = rest.split_first_mut() else { return false };
        rest = after;
        let place = usize::try_from(value.wrapping_add(MOST)).unwrap_or(0);
        *own = steps.get(place).copied().unwrap_or(0);
        if i32::from(*own).wrapping_abs() > large.0 {
            *own = large_ones.next().map_or(0, |own| i16::from_le_bytes(*own));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Code, Set, read};
    use crate::tables::{NEW, OLD};

    /// Each code begins where the one before it ends, and the last one ends where there is nothing more.
    #[test]
    fn there_is_a_code_for_all_bits() {
        for codes in [&NEW[..], &OLD[..]] {
            let mut at = 0u64;
            for &(long, code, _, _) in codes {
                assert_eq!(u64::from(code) << (32 - long), at);
                at += 1 << (32 - long);
            }
            assert_eq!(at, 1 << 32);
        }
    }

    /// Bits one after the other, in whole bytes.
    fn packed(all: &[(u32, u32)]) -> Vec<u8> {
        let mut bits: Vec<u8> = Vec::new();
        for &(long, code) in all {
            bits.extend((0..long).rev().map(|own| u8::from((code >> own) & 1 > 0)));
        }
        bits.resize(bits.len().next_multiple_of(32), 0);
        bits.chunks(8).map(|own| own.iter().fold(0, |all, bit| all << 1 | bit)).collect()
    }

    #[test]
    fn each_code_is_read_with_both_signs() {
        for (set, codes) in [(Set::Old, &OLD[..]), (Set::Cubic, &NEW[..]), (Set::Even, &NEW[..])] {
            let end: &Code = codes.iter().find(|own| own.3 == 256).unwrap();
            for &(long, code, run, value) in codes.iter().filter(|own| own.3 != 256) {
                let mut want = vec![0; usize::from(run)];
                let mut bits = vec![(long, code)];
                if value > 0 {
                    bits = vec![(long, code), (1, 0), (long, code), (1, 1)];
                    let large = i16::try_from(set.spread(value.into()) * 2).unwrap();
                    want = vec![large, -large];
                }
                bits.push((end.0, end.1));
                let mut got = vec![0; want.len()];
                let none = (i32::MAX, &[][..]);
                let data = packed(&bits);
                assert!(read(&data, set, &set.steps(2), none, &mut got), "{set:?} {long} {code}");
                assert_eq!(got, want);
                // One more, or one less, than there are.
                got.push(0);
                assert!(!read(&data, set, &set.steps(2), none, &mut got));
                got.truncate(want.len() - 1);
                got.fill(0);
                assert!(!read(&data, set, &set.steps(2), none, &mut got));
            }
        }
    }

    /// A band of near and far numbers, cut off anywhere: all numbers are there whose bits are, and no other.
    #[test]
    fn several_at_a_time_are_the_same() {
        let of = |number: i32| {
            NEW.iter().find(|own| own.2 <= 1 && i32::from(own.3) == number.abs()).unwrap()
        };
        let mut lot = 9u32;
        let (mut want, mut bits, mut ends) = (Vec::new(), Vec::new(), Vec::new());
        let mut at = 0;
        while want.len() < 3000 {
            lot = lot.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let far = [2, 4, 18, 300][usize::try_from(lot >> 30).unwrap()];
            let number = i32::try_from((lot >> 8) % far).unwrap() - i32::try_from(far / 2).unwrap();
            let own = of(number);
            bits.push((own.0, own.1));
            at += own.0;
            if number != 0 {
                bits.push((1, u32::from(number < 0)));
                at += 1;
            }
            want.push(i16::try_from(number).unwrap());
            ends.push(at);
        }
        let data = packed(&bits);
        let steps = Set::Even.steps(1);
        for cut in (0..data.len()).step_by(4) {
            let mut got = vec![0; want.len()];
            assert!(!read(&data[..cut], Set::Even, &steps, (i32::MAX, &[]), &mut got));
            let count = ends.iter().filter(|own| **own <= u32::try_from(cut * 8).unwrap()).count();
            assert_eq!(got[..count], want[..count], "{cut}");
            assert!(got[count..].iter().all(|own| *own == 0), "{cut}");
        }
    }

    #[test]
    fn what_is_too_large_for_a_code_comes_from_beside() {
        // 1, a 3 which is over 2 and so is not meant, and the end.
        let end = NEW.iter().find(|own| own.3 == 256).unwrap();
        // (And three more, so that they could be read several at a time.)
        let one = [(2, 2), (1, 0)];
        let three = [(5, 0x19), (1, 1)];
        let bits = packed(&[&one[..], &three, &one, &one, &one, &[(end.0, end.1)]].concat());
        let mut got = [0; 5];
        assert!(read(&bits, Set::Even, &Set::Even.steps(1), (2, &[0x39, 0x30]), &mut got));
        assert_eq!(got, [1, 12345, 1, 1, 1]);
    }

    #[test]
    fn numbers_are_spread_as_each_set_has_it() {
        assert_eq!([39, 40, 41, 54, 55].map(|own| Set::Old.spread(own)), [39, 40, 44, 96, 112]);
        assert_eq!([1, 27, 28, 255].map(|own| Set::Cubic.spread(own)), [1, 27, 29, 1014]);
        assert_eq!(Set::Even.spread(255), 255);
    }
}
