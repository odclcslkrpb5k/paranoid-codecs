//! How samples differ from what was predicted (§7.3.8.11, §8.6).

use crate::cabac::{self, Cabac};
use crate::predict::{ACROSS, DOWN};
use crate::sets::EVEN;
use crate::transform::{Block, MOST, transform};
use crate::tree::Tree;
use crate::{Error, at, many, size};

/// Room for one square, and for what light was off by.
pub(crate) struct Numbers {
    pub(crate) block: Vec<i32>,
    light: Vec<i32>,
}

/// A square, and what is known of it.
#[derive(Clone, Copy)]
pub(crate) struct What {
    pub(crate) number: usize,
    pub(crate) log2: u32,
    pub(crate) mode: u8,
    pub(crate) exact: bool,
    pub(crate) step: u32,
}

/// Places in a square of eight, or of four or two in it, along rising lines (§6.5.3).
const ASLANT: [[(u8, u8); 64]; 4] = [aslant(1), aslant(2), aslant(4), aslant(8)];

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn aslant(side: u8) -> [(u8, u8); 64] {
    let mut out = [(0, 0); 64];
    let (mut count, mut line) = (0, 0);
    while line < 2 * side - 1 {
        let mut x = 0;
        while x <= line {
            let y = line - x;
            if x < side && y < side {
                out[count] = (x, y);
                count += 1;
            }
            x += 1;
        }
        line += 1;
    }
    out
}

/// Which state a place in a square of four has (`ctxIdxMap`, Table 9-50).
const SMALL_PLACES: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];

/// How steps grow within six of them, of 64ths; after six they are twice as large (`levelScale`, §8.6.3).
const STEPS: [u8; 6] = [40, 45, 51, 57, 64, 72];

/// More bits than this in the first part of a number are in no valid stream.
const LONGEST: u32 = 20;

/// The order in which places are stored: along rising lines, or row after row, or column after column.
#[derive(Clone, Copy, PartialEq)]
enum Order {
    Aslant,
    Rows,
    Columns,
}

impl Order {
    /// The place of number `i` in a square whose side is so many times two.
    fn place(self, log2: u32, i: usize) -> (u32, u32) {
        let by = |shift: u32| u32::try_from(i.wrapping_shr(shift)).unwrap_or(0);
        let least = by(0) & 1u32.wrapping_shl(log2).wrapping_sub(1);
        match self {
            Self::Aslant => {
                let (x, y) = ASLANT.get(size(log2)).map_or((0, 0), |own| at(own, i));
                (x.into(), y.into())
            }
            Self::Rows => (least, by(log2)),
            Self::Columns => (by(log2), least),
        }
    }
}

impl Numbers {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self { block: many(MOST, 0)?, light: many(MOST, 0)? })
    }

    /// Keeps how light was off, for colours.
    pub(crate) fn keep(&mut self, there: bool, count: usize) {
        for (slot, &own) in self.light.iter_mut().zip(&self.block).take(count) {
            *slot = if there { own } else { 0 };
        }
    }

    /// §8.6.6.
    pub(crate) fn add_light(&mut self, there: bool, count: usize, scale: i32, depths: (u8, u8)) {
        for (slot, &light) in self.block.iter_mut().zip(&self.light).take(count) {
            let light = light.wrapping_shl(depths.1.into()).wrapping_shr(depths.0.into());
            let own = if there { *slot } else { 0 };
            *slot = own.wrapping_add(scale.wrapping_mul(light).wrapping_shr(3));
        }
    }
}

/// How steps of a square's places are made.
struct Steps {
    list: Option<([u8; 64], Option<u8>)>,
    scale: i64,
    shift: u32,
    /// How often a place of the list stands for two, in a larger square.
    by: u32,
}

impl Steps {
    fn of(&self, v: i32, (x, y): (u32, u32), log2: u32) -> i32 {
        let much = match &self.list {
            None => EVEN,
            Some((_, Some(first))) if x == 0 && y == 0 => *first,
            Some((list, _)) => {
                let (x, y) = (x.wrapping_shr(self.by), y.wrapping_shr(self.by));
                at(list, number_of(x, y, log2.wrapping_sub(self.by)))
            }
        };
        let v = i64::from(v).wrapping_mul(much.into()).wrapping_mul(self.scale);
        let half = 1i64.wrapping_shl(self.shift).wrapping_shr(1);
        let v = v.wrapping_add(half).wrapping_shr(self.shift).clamp(-32_768, 32_767);
        i32::try_from(v).unwrap_or(0)
    }
}

/// Which place this is along rising lines.
fn number_of(x: u32, y: u32, log2: u32) -> usize {
    let side = 1u32.wrapping_shl(log2);
    let line = x.wrapping_add(y);
    let sum = |v: u32| v.wrapping_mul(v.wrapping_add(1)) / 2;
    let own = if line < side {
        sum(line).wrapping_add(x)
    } else {
        // (All but those from this line on, of which there are as many as before the line that is as far from the other end.)
        let rest = side.wrapping_mul(2).wrapping_sub(1).wrapping_sub(line);
        let x = x.wrapping_sub(line.wrapping_sub(side).wrapping_add(1));
        side.wrapping_mul(side).wrapping_sub(sum(rest)).wrapping_add(x)
    };
    size(own)
}

/// Where the last number is that is not nothing, along one side (§9.3.4.2.3).
fn last(cabac: &mut Cabac<'_>, first: usize, what: What) -> u32 {
    let log2 = what.log2;
    let (from, shift) = if what.number == 0 {
        let from = log2.wrapping_sub(2).wrapping_mul(3);
        (from.wrapping_add(log2.wrapping_sub(1) / 4), log2.wrapping_add(1) / 4)
    } else {
        (15, log2.wrapping_sub(2))
    };
    let most = log2.wrapping_mul(2).wrapping_sub(1);
    let mut v = 0u32;
    while v < most && cabac.yes(first.wrapping_add(size(from.wrapping_add(v.wrapping_shr(shift)))))
    {
        v = v.wrapping_add(1);
    }
    v
}

/// The rest of such a place.
fn whole(cabac: &mut Cabac<'_>, v: u32) -> u32 {
    if v <= 3 {
        return v;
    }
    let bits = v.wrapping_shr(1).wrapping_sub(1);
    let base = (v & 1).wrapping_add(2).wrapping_shl(bits);
    base.wrapping_add(cabac.bits(bits))
}

impl Tree<'_> {
    /// Reads one square, and makes it what is to be added to what was predicted.
    pub(crate) fn residual(&mut self, what: What) -> Result<(), &'static str> {
        let (range, format) = (self.sequence.range, self.sequence.format);
        let side = size(1u32.wrapping_shl(what.log2));
        let depth = if what.number == 0 { format.depth } else { format.colour_depth };
        let skipped = self.settings.skips
            && !what.exact
            && what.log2 <= self.settings.largest_skip
            && self.cabac.yes(cabac::SKIP.wrapping_add(usize::from(what.number > 0)));
        let Some(block) = self.numbers.block.first_chunk_mut::<MOST>() else { return Ok(()) };
        block.iter_mut().take(side.wrapping_mul(side)).for_each(|slot| *slot = 0);
        let list = self.settings.scaling.as_ref().filter(|_| self.sequence.scaling.is_some());
        let list = list.or(self.sequence.scaling.as_ref()).filter(|_| !(skipped && side > 4));
        let power = what.step.checked_div(6).unwrap_or(0);
        let own = at(&STEPS, size(what.step.checked_rem(6).unwrap_or(0)));
        let steps = Steps {
            list: list.map(|own| own.of(size(what.log2.wrapping_sub(2)), what.number)),
            scale: i64::from(own).wrapping_shl(power),
            shift: u32::from(depth).wrapping_add(what.log2).wrapping_sub(5),
            by: what.log2.saturating_sub(3),
        };
        let differences = range.differences
            && (skipped || what.exact)
            && (what.mode == ACROSS || what.mode == DOWN);
        let ways = Ways {
            skipped,
            hidden: self.settings.signs_hidden && !what.exact && !differences,
            skip_codes: range.skip_codes && (skipped || what.exact),
            sizes_kept: range.sizes_kept,
            whole: !format.halved.0 && !format.grey,
        };
        let far = numbers(&mut self.cabac, block, what, ways, |v, place| {
            if what.exact { v } else { steps.of(v, place, what.log2) }
        })?;
        let shift = 20u32.wrapping_sub(depth.into());
        if what.exact || skipped {
            if let Some(all) = block.get_mut(..16).filter(|_| range.rotate && side == 4) {
                all.reverse();
            }
            if skipped {
                let half = 1i32.wrapping_shl(shift.wrapping_sub(1));
                let up = what.log2.wrapping_add(5);
                for slot in block.iter_mut().take(side.wrapping_mul(side)) {
                    *slot = slot.wrapping_shl(up).wrapping_add(half).wrapping_shr(shift);
                }
            }
            if differences {
                add_up(block, side, what.mode == DOWN);
            }
            return Ok(());
        }
        transform(block, side, far, shift, what.number == 0 && side == 4);
        Ok(())
    }
}

/// Each sample says how it differs from the one before it (§8.6.5).
fn add_up(block: &mut Block, side: usize, down: bool) {
    let apart = if down { side } else { 1 };
    for i in 0..side.wrapping_mul(side) {
        let first = if down { i < side } else { i.checked_rem(side) == Some(0) };
        if first {
            continue;
        }
        let before = at(block, i.wrapping_sub(apart));
        if let Some(slot) = block.get_mut(i) {
            *slot = slot.wrapping_add(before);
        }
    }
}

/// What reading a square's numbers depends on.
#[derive(Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "tools that are used or not")]
struct Ways {
    skipped: bool,
    hidden: bool,
    skip_codes: bool,
    sizes_kept: bool,
    /// Colours have as many samples as light.
    whole: bool,
}

/// Reads the numbers of a square; how far across and down the last ones are.
fn numbers(
    cabac: &mut Cabac<'_>,
    block: &mut Block,
    what: What,
    ways: Ways,
    step: impl Fn(i32, (u32, u32)) -> i32,
) -> Result<(usize, usize), &'static str> {
    let log2 = what.log2;
    let straight = log2 == 2 || log2 == 3 && (what.number == 0 || ways.whole);
    let order = match what.mode {
        6..=14 if straight => Order::Columns,
        22..=30 if straight => Order::Rows,
        _ => Order::Aslant,
    };
    let (x, y) = (last(cabac, cabac::LAST_X, what), last(cabac, cabac::LAST_Y, what));
    let (x, y) = (whole(cabac, x), whole(cabac, y));
    let (x, y) = if order == Order::Columns { (y, x) } else { (x, y) };
    let parts = log2.wrapping_sub(2);
    // Which part of four by four the last is in, and which it is there.
    let find = |log2: u32, own: (u32, u32)| match order {
        Order::Aslant => number_of(own.0, own.1, log2),
        Order::Rows => size(own.1.wrapping_shl(log2).wrapping_add(own.0)),
        Order::Columns => size(own.0.wrapping_shl(log2).wrapping_add(own.1)),
    };
    let (last_part, last_place) = (find(parts, (x / 4, y / 4)), find(2, (x & 3, y & 3)));
    // Parts with something in them, with a row and a column more.
    let mut there = [[false; 9]; 9];
    let mut far = (0, 0);
    let mut above = 1u32;
    for part in (0..=last_part).rev() {
        let (part_x, part_y) = order.place(parts, part);
        let (col, row) = (size(part_x), size(part_y));
        let right = at(&at(&there, row), col.wrapping_add(1));
        let below = at(&at(&there, row.wrapping_add(1)), col);
        let some = if part == last_part || part == 0 {
            true
        } else {
            let which =
                usize::from(right || below).wrapping_add(if what.number > 0 { 2 } else { 0 });
            cabac.yes(cabac::PART_THERE.wrapping_add(which))
        };
        if let Some(slot) = there.get_mut(row).and_then(|own| own.get_mut(col)) {
            *slot = some;
        }
        if !some {
            continue;
        }
        let near = usize::from(right).wrapping_add(usize::from(below).wrapping_mul(2));
        let places = Places { what, ways, near, first: part == 0, aslant: order == Order::Aslant };
        let end = if part == last_part { Some(last_place) } else { None };
        let (list, count) = places.read(cabac, order, end);
        if count == 0 {
            continue;
        }
        far.0 = far.0.max(col.wrapping_mul(4).wrapping_add(3));
        far.1 = far.1.max(row.wrapping_mul(4).wrapping_add(3));
        let values = sizes(cabac, (&list, count), (what, ways), part == 0, &mut above)?;
        for (&place, &v) in list.iter().zip(&values).take(count) {
            let (x, y) = order.place(2, place.into());
            let (x, y) =
                (part_x.wrapping_mul(4).wrapping_add(x), part_y.wrapping_mul(4).wrapping_add(y));
            if let Some(slot) = block.get_mut(size(y.wrapping_shl(log2).wrapping_add(x))) {
                *slot = step(v, (x, y));
            }
        }
    }
    Ok(far)
}

/// A part of four by four, and what is known of those next to it.
struct Places {
    what: What,
    ways: Ways,
    near: usize,
    first: bool,
    aslant: bool,
}

impl Places {
    /// Which places have a number, from the last to the first, and how many these are; `end` is one that is known.
    fn read(&self, cabac: &mut Cabac<'_>, order: Order, end: Option<usize>) -> ([u8; 16], usize) {
        let mut list = [0u8; 16];
        let mut count = 0usize;
        let mut push = |place: usize| {
            if let Some(slot) = list.get_mut(count) {
                *slot = u8::try_from(place).unwrap_or(0);
            }
            count = count.wrapping_add(1);
        };
        if let Some(end) = end {
            push(end);
        }
        // Of a part that has something, which is said, the first place is known if the others have nothing.
        let mut known = end.is_none() && !self.first;
        for place in (0..end.unwrap_or(16)).rev() {
            if place == 0 && known {
                push(0);
                break;
            }
            let which = self.state(order.place(2, place));
            if cabac.yes(cabac::THERE.wrapping_add(which)) {
                known = false;
                push(place);
            }
        }
        (list, count)
    }

    /// §9.3.4.2.5.
    fn state(&self, (x, y): (u32, u32)) -> usize {
        let light = self.what.number == 0;
        if self.ways.skip_codes {
            return if light { 42 } else { 43 };
        }
        let base = if light { 0 } else { 27usize };
        if self.what.log2 == 2 {
            return base
                .wrapping_add(at(&SMALL_PLACES, size(y.wrapping_mul(4).wrapping_add(x))).into());
        }
        if self.first && x == 0 && y == 0 {
            return base;
        }
        let by = |v: u32| 2usize.saturating_sub(size(v));
        let own = match self.near {
            0 => match x.wrapping_add(y) {
                0 => 2,
                1 | 2 => 1,
                _ => 0,
            },
            1 => by(y),
            2 => by(x),
            _ => 2,
        };
        let small = self.what.log2 == 3;
        let more = match (light, small) {
            (true, true) if self.aslant => 9,
            (true, true) => 15,
            (true, false) => 21,
            (false, true) => 9,
            (false, false) => 12,
        };
        let part = if light && !self.first { 3 } else { 0 };
        base.wrapping_add(own).wrapping_add(more).wrapping_add(part)
    }
}

/// How large the numbers of a part are, with their signs. `above`: what the state for more than one was at the end of the
/// part before (`greater1Ctx`, §9.3.4.2.6).
fn sizes(
    cabac: &mut Cabac<'_>,
    (places, count): (&[u8; 16], usize),
    (what, ways): (What, Ways),
    first: bool,
    above: &mut u32,
) -> Result<[i32; 16], &'static str> {
    let light = what.number == 0;
    let mut set = if first || !light { 0usize } else { 2 };
    if *above == 0 {
        set = set.wrapping_add(1);
    }
    let mut state = 1u32;
    let mut sizes = [1i32; 16];
    let mut second = None;
    let more = if light { 0 } else { 16usize };
    for (i, slot) in sizes.iter_mut().enumerate().take(count.min(8)) {
        let which = set.wrapping_mul(4).wrapping_add(size(state.min(3))).wrapping_add(more);
        if cabac.yes(cabac::ABOVE_ONE.wrapping_add(which)) {
            *slot = 2;
            state = 0;
            second = second.or(Some(i));
        } else if state > 0 {
            state = state.wrapping_add(1);
        }
    }
    *above = state;
    if let Some(slot) = second.and_then(|i| sizes.get_mut(i)) {
        let which = set.wrapping_add(if light { 0 } else { 4 });
        if cabac.yes(cabac::ABOVE_TWO.wrapping_add(which)) {
            *slot = 3;
        }
    }
    let end = count.wrapping_sub(1);
    let hidden = ways.hidden && places[0].wrapping_sub(at(places, end)) > 3;
    let signs = if hidden { end } else { count };
    let mut less = cabac.bits(u32::try_from(signs).unwrap_or(0));
    less = less.wrapping_shl(16u32.wrapping_sub(u32::try_from(signs).unwrap_or(0)));
    let kind =
        usize::from(light).wrapping_mul(2).wrapping_add(usize::from(ways.skipped || what.exact));
    let kept = at(&cabac.codes.sizes, kind);
    let mut rice = if ways.sizes_kept { u32::from(kept / 4) } else { 0 };
    let (mut sum, mut any) = (0i32, false);
    for (i, slot) in sizes.iter_mut().enumerate().take(count) {
        let most = if i >= 8 {
            1
        } else if second == Some(i) {
            3
        } else {
            2
        };
        if *slot == most {
            let rest = remaining(cabac, rice)?;
            *slot = slot.wrapping_add(rest);
            if *slot > 3i32.wrapping_shl(rice) {
                rice = if ways.sizes_kept {
                    rice.wrapping_add(1)
                } else {
                    rice.wrapping_add(1).min(4)
                };
            }
            if !any && ways.sizes_kept {
                let kept_rice = u32::from(kept / 4);
                let new = if rest >= 3i32.wrapping_shl(kept_rice) {
                    kept.saturating_add(1)
                } else if rest.wrapping_mul(2) < 1i32.wrapping_shl(kept_rice) {
                    kept.saturating_sub(1)
                } else {
                    kept
                };
                if let Some(slot) = cabac.codes.sizes.get_mut(kind) {
                    *slot = new;
                }
            }
            any = true;
        }
        sum = sum.wrapping_add(*slot);
        let bit = 15u32.wrapping_sub(u32::try_from(i).unwrap_or(0));
        // The last sign is told by whether the sum is odd.
        let less = if hidden && i == end { sum & 1 == 1 } else { less.wrapping_shr(bit) & 1 == 1 };
        if less {
            *slot = slot.wrapping_neg();
        }
        // (§7.4.9.11: `CoeffMinY` to `CoeffMaxY`. What is larger is not what was meant.)
        if !(-32_768..=32_767).contains(slot) {
            return Err("a number that is too large");
        }
    }
    Ok(sizes)
}

/// §9.3.3.11.
fn remaining(cabac: &mut Cabac<'_>, rice: u32) -> Result<i32, &'static str> {
    let mut ones = 0u32;
    while cabac.bit() {
        ones = ones.wrapping_add(1);
        if ones > LONGEST {
            return Err("a number that is too long");
        }
    }
    let v = if let Some(more) = ones.checked_sub(3).filter(|more| *more > 0) {
        let base = 1u32.wrapping_shl(more).wrapping_add(2).wrapping_shl(rice);
        base.wrapping_add(cabac.bits(more.wrapping_add(rice).min(32)))
    } else {
        ones.wrapping_shl(rice).wrapping_add(cabac.bits(rice))
    };
    Ok(i32::try_from(v).unwrap_or(i32::MAX / 4).min(i32::MAX / 4))
}

#[cfg(test)]
mod tests {
    use super::remaining;
    use crate::cabac::Cabac;

    #[test]
    fn numbers_are_no_longer_than_any_stream_has_them() {
        // Ones, a zero, and then ones: as many as the number has, and more. Bits that are as likely as not are those of what is
        // read, divided by the range (510 at first, of 9 bits).
        let read = |ones: u32, rice: u32| {
            let bits = (u128::MAX >> 32) ^ (1 << (95 - ones));
            let data = (bits * 510) << (128 - 96 - 9);
            let data = data.to_be_bytes();
            let mut cabac = Cabac::new(&data);
            remaining(&mut cabac, rice)
        };
        // (9.3.3.11: up to 3 ones each is worth one, or as many as `rice` bits say; from there on twice as many each time.)
        for (ones, rice, wanted) in [
            (0, 0, 0),
            (3, 0, 3),
            (0, 2, 3),
            (3, 2, 15),
            (4, 0, 5),
            (5, 1, 19),
            (20, 0, (1 << 18) + 1),
            (20, 4, (1 << 22) + 31),
        ] {
            assert_eq!(read(ones, rice), Ok(wanted), "{ones} {rice}");
        }
        for ones in [21, 22, 40] {
            assert!(read(ones, 0).is_err(), "{ones}");
        }
    }
}
