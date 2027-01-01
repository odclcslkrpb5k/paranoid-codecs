//! An index of MXF (SMPTE ST 377-1, 11): where each edit unit begins within the stream of its essence, and where the elements in it do.

use crate::Error;
use crate::line::reserve;

/// An edit unit: where it begins in the stream; how many units later the one is stored that is shown at this one's place; and whether decoding can begin here.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unit {
    pub(crate) from: u64,
    pub(crate) moved: i8,
    pub(crate) begins: bool,
}

/// Where an element begins: after the beginning of a slice, and whether units are stored in another order than they are shown in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Delta {
    pub(crate) is_moved: bool,
    pub(crate) slice: u8,
    pub(crate) after: u32,
}

/// The index of one stream, as far as it was read.
#[derive(Debug, Default)]
pub(crate) struct Index {
    pub(crate) body: u32,
    pub(crate) second: Option<(u32, u32)>,
    /// How many bytes each unit has, if all have as many; and how many there are, if that is said.
    pub(crate) each: u32,
    pub(crate) long: u64,
    pub(crate) deltas: Vec<Delta>,
    pub(crate) units: Vec<Unit>,
    /// For each unit, where its slices begin but for the first.
    slices: Vec<u32>,
    count: u8,
    /// It has gaps, or is not what it seems.
    pub(crate) is_broken: bool,
}

/// An array of things of the same size: these, one after the other.
fn array(own: &[u8]) -> Option<(usize, &[u8])> {
    let (head, own) = own.split_first_chunk::<8>()?;
    let size = usize::try_from(u32::from_be_bytes([head[4], head[5], head[6], head[7]])).ok()?;
    (size > 0).then_some((size, own))
}

impl Index {
    /// Which index a segment belongs to.
    pub(crate) fn number(own: &[u8]) -> u32 {
        let mut rest = own;
        while let Some((head, more)) = rest.split_first_chunk::<4>() {
            let size = usize::from(u16::from_be_bytes([head[2], head[3]]));
            let Some((own, after)) = more.split_at_checked(size) else { break };
            if head[..2] == [0x3F, 6] {
                return own.first_chunk().map_or(0, |own| u32::from_be_bytes(*own));
            }
            rest = after;
        }
        0
    }

    /// Adds what a segment says: its items, each with a number, how many bytes it has, and these.
    pub(crate) fn add(&mut self, own: &[u8], room: &mut usize) -> Result<(), Error> {
        let (mut start, mut long, mut each, mut count) = (0u64, 0u64, 0u32, 0u8);
        let (mut deltas, mut entries) = (None, None);
        let mut rest = own;
        while let Some((head, more)) = rest.split_first_chunk::<4>() {
            let size = usize::from(u16::from_be_bytes([head[2], head[3]]));
            let Some((own, after)) = more.split_at_checked(size) else { break };
            rest = after;
            let four = || own.first_chunk().map_or(0, |own| u32::from_be_bytes(*own));
            let eight = || own.first_chunk().map_or(0, |own| u64::from_be_bytes(*own));
            match u16::from_be_bytes([head[0], head[1]]) {
                0x3F0B => {
                    let by = own.get(4..).and_then(<[u8]>::first_chunk);
                    let second = (four(), by.map_or(0, |own| u32::from_be_bytes(*own)));
                    self.second = Some(second).filter(|own| own.0 > 0 && own.1 > 0);
                }
                0x3F0C => start = eight(),
                0x3F0D => long = eight(),
                0x3F05 => each = four(),
                0x3F07 => self.body = four(),
                0x3F08 => count = own.first().copied().unwrap_or(0),
                0x3F09 => deltas = array(own),
                0x3F0A => entries = array(own),
                _ => {}
            }
        }
        // (All of an index have the same, and are often said again.)
        if let Some((size, mut rest)) = deltas.filter(|_| self.deltas.is_empty()) {
            while let Some((own, more)) = rest.split_at_checked(size) {
                rest = more;
                let Some(&[place, slice, a, b, c, d]) = own.first_chunk() else { break };
                reserve(&mut self.deltas, room)?;
                let after = u32::from_be_bytes([a, b, c, d]);
                self.deltas.push(Delta { is_moved: place == 0xFF, slice, after });
            }
        }
        if each > 0 {
            self.is_broken |= (self.each > 0 && self.each != each) || !self.units.is_empty();
            self.each = each;
            // (None said: then it is for all that come.)
            let end = if long > 0 { start.saturating_add(long) } else { 0 };
            self.long = self.long.max(end);
            return Ok(());
        }
        let Some((size, mut rest)) = entries else { return Ok(()) };
        let known = u64::try_from(self.units.len()).unwrap_or(u64::MAX);
        if start < known {
            return Ok(());
        }
        self.is_broken |= start > known || self.each > 0 || (known > 0 && self.count != count);
        self.count = count;
        while let Some((own, more)) = rest.split_at_checked(size) {
            rest = more;
            let Some((head, slices)) = own.split_first_chunk::<11>() else { break };
            let [moved, _, flags, from @ ..] = *head;
            reserve(&mut self.units, room)?;
            let (from, moved) = (u64::from_be_bytes(from), moved.cast_signed());
            // (Or a picture that needs no other, with a head before it: the next ones may need the one before it, and are shown before it.)
            let begins = flags & 0x80 > 0 || flags & 0x70 == 0x40;
            self.units.push(Unit { from, moved, begins });
            let slices = slices.as_chunks::<4>().0.iter().take(count.into());
            self.is_broken |= slices.len() < usize::from(count);
            for own in slices {
                reserve(&mut self.slices, room)?;
                self.slices.push(u32::from_be_bytes(*own));
            }
        }
        Ok(())
    }

    /// Where a unit begins in the stream.
    pub(crate) fn unit(&self, number: usize) -> Option<u64> {
        if self.each > 0 {
            let number = u64::try_from(number).ok()?;
            return number.checked_mul(self.each.into());
        }
        self.units.get(number).map(|own| own.from)
    }

    /// Where an element of a unit begins in it.
    pub(crate) fn element(&self, unit: usize, own: Delta) -> Option<u64> {
        let Some(slice) = usize::from(own.slice).checked_sub(1) else {
            return Some(own.after.into());
        };
        let count = usize::from(self.count);
        let at = unit.checked_mul(count)?.checked_add(slice).filter(|_| slice < count)?;
        Some(u64::from(*self.slices.get(at)?).saturating_add(own.after.into()))
    }
}
