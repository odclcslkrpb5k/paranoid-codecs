//! What is said of each macroblock with one bit, for all of them at once (§8.7).

use crate::bits::Bits;
use crate::tables::TILE;
use crate::{Error, many};

/// One bit for each macroblock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Plane {
    /// Nothing is said of it: as if all were 0.
    #[default]
    Unsaid,
    /// Each macroblock says its own.
    Apart,
    All(Vec<bool>),
}

/// How the bits are written (table 69).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Apart,
    Pairs,
    Tiles,
    Rows,
    Columns,
}

impl Way {
    /// It, and whether each bit is told as whether it differs from those before it.
    fn read(bits: &mut Bits<'_>) -> (Self, bool) {
        let (way, differs, long) = match bits.next().leading_zeros() {
            0 if bits.next() < 0b11 << 30 => (Self::Pairs, false, 2),
            0 => (Self::Tiles, false, 2),
            1 if bits.next() < 0b011 << 29 => (Self::Rows, false, 3),
            1 => (Self::Columns, false, 3),
            2 => (Self::Pairs, true, 3),
            3 => (Self::Tiles, true, 4),
            _ => (Self::Apart, false, 4),
        };
        bits.skip(long);
        (way, differs)
    }
}

/// Some bits of a plane: from a first on, each so far from the one before.
fn line(all: &mut [bool], (first, step, count): (usize, usize, usize), bits: &mut Bits<'_>) {
    if bits.flag() {
        let own = all.get_mut(first..).unwrap_or_default();
        for to in own.iter_mut().step_by(step.max(1)).take(count) {
            *to = bits.flag();
        }
    }
}

/// Six bits at a time, each time of a square of 3 by 2 macroblocks or of 2 by 3; and what is left of them at the left and at the top.
fn tiles(
    all: &mut [bool],
    (across, down): (usize, usize),
    bits: &mut Bits<'_>,
) -> Result<(), Error> {
    let stands = down.is_multiple_of(3) && !across.is_multiple_of(3);
    let (wide, high) = if stands { (2, 3) } else { (3, 2) };
    let left = across.checked_rem(wide).unwrap_or(0);
    let top = down.checked_rem(high).unwrap_or(0);
    let mut rows = all.chunks_mut(across.max(1)).skip(top);
    while let Some(first) = rows.next() {
        let mut own = [first, &mut [], &mut []];
        for to in own.iter_mut().take(high).skip(1) {
            *to = rows.next().unwrap_or_default();
        }
        let mut x = left;
        while x < across {
            let mut six = TILE.read(bits).ok_or(Error::Corrupt("a plane of bits"))?;
            for row in own.iter_mut().take(high) {
                for to in row.iter_mut().skip(x).take(wide) {
                    *to = six & 1 == 1;
                    six = six.wrapping_shr(1);
                }
            }
            x = x.saturating_add(wide);
        }
    }
    for x in 0..left {
        line(all, (x, across, down), bits);
    }
    if top > 0 {
        line(all, (left, 1, across.saturating_sub(left)), bits);
    }
    Ok(())
}

fn pairs(all: &mut [bool], bits: &mut Bits<'_>) {
    let mut all = all.iter_mut();
    if all.len() & 1 == 1
        && let Some(to) = all.next()
    {
        *to = bits.flag();
    }
    while let (Some(first), Some(second)) = (all.next(), all.next()) {
        // (Table 80.)
        if bits.flag() {
            (*first, *second) = (true, true);
            if !bits.flag() {
                *second = bits.flag();
                *first = !*second;
            }
        }
    }
}

impl Plane {
    pub(crate) fn read((across, down): (usize, usize), bits: &mut Bits<'_>) -> Result<Self, Error> {
        let turned = bits.flag();
        let (way, differs) = Way::read(bits);
        if way == Way::Apart {
            return Ok(Self::Apart);
        }
        let mut all = many(across.saturating_mul(down), false)?;
        match way {
            Way::Pairs => pairs(&mut all, bits),
            Way::Tiles => tiles(&mut all, (across, down), bits)?,
            Way::Rows => {
                for row in 0..down {
                    line(&mut all, (row.saturating_mul(across), 1, across), bits);
                }
            }
            Way::Columns => {
                for column in 0..across {
                    line(&mut all, (column, across, down), bits);
                }
            }
            Way::Apart => {}
        }
        if differs {
            undo(&mut all, across, turned);
        } else if turned {
            for own in &mut all {
                *own = !*own;
            }
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(Self::All(all)) }
    }

    /// That of a macroblock: of those that say it themselves, out of its own bits.
    #[inline]
    pub(crate) fn of(&self, at: usize, bits: &mut Bits<'_>) -> bool {
        match self {
            Self::Unsaid => false,
            Self::Apart => bits.flag(),
            Self::All(all) => all.get(at).copied().unwrap_or(false),
        }
    }
}

/// From whether each differs from what those before it lead one to expect to what it is (§8.7.3.8).
fn undo(all: &mut [bool], across: usize, first: bool) {
    let mut above: &[bool] = &[];
    for row in all.chunks_mut(across.max(1)) {
        let mut left = None;
        let mut up = above.iter().copied();
        for own in row.iter_mut() {
            let expected = match (left, up.next()) {
                (Some(one), other) if other.is_none_or(|other| other == one) => one,
                (None, Some(one)) => one,
                _ => first,
            };
            *own ^= expected;
            left = Some(*own);
        }
        above = row;
    }
}
