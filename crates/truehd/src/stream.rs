//! Where in a stream access units begin and end.

use crate::bits::Bits;
use crate::head::{self, Head, PARTS, UNIT};
use crate::{OutOfMemory, sums};
use std::ops::Range;

/// Bytes that say whether something can be an access unit: how long it is, and what a head begins with.
const LEAST: usize = UNIT + 4;

/// Bytes that were given, and where the next access unit is looked for.
#[derive(Clone, Debug)]
pub(crate) struct Stream {
    bytes: Vec<u8>,
    from: usize,
    /// How many bytes came before those that are kept.
    before: u64,
    is_last: bool,
    /// What the stream said of itself last. An access unit ended where the next one is looked for if there is one.
    head: Option<Head>,
}

/// Where a substream is, and whether its sum comes after it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Place {
    pub(crate) bytes: Range<usize>,
    pub(crate) has_sum: bool,
}

/// An access unit.
#[derive(Clone, Debug)]
pub(crate) struct Unit {
    pub(crate) bytes: Range<usize>,
    /// How many bytes came before it.
    pub(crate) at: u64,
    pub(crate) head: Head,
    /// The stream says of itself what it is here, and all begins anew.
    pub(crate) is_start: bool,
    pub(crate) parts: [Place; PARTS],
}

/// Reads where the substreams are. `None` if that is not what it was.
fn parts(data: &[u8], head: &Head, is_start: bool) -> Option<[Place; PARTS]> {
    let from = if is_start { UNIT.checked_add(head.size)? } else { UNIT };
    let mut bits = Bits::new(data);
    bits.at = from.checked_mul(8)?;
    let mut all: [Place; PARTS] = Default::default();
    let mut ends = [0; PARTS];
    for (to, end) in all.iter_mut().zip(&mut ends).take(head.parts) {
        let has_more = bits.flag();
        if bits.flag() == is_start || has_more && head.is_old {
            return None;
        }
        to.has_sum = bits.flag();
        bits.skip(1);
        *end = bits.count(12).checked_mul(2)?;
        // (How loud sudden sounds are to be made.)
        bits.skip(if has_more { 16 } else { 0 });
    }
    let first = bits.at.wrapping_shr(3);
    let odd = sums::odd(data.get(..UNIT)?) ^ sums::odd(data.get(from..first)?);
    if (odd ^ odd.wrapping_shr(4)) & 0xF != 0xF {
        return None;
    }
    let mut from = first;
    for (to, end) in all.iter_mut().zip(ends).take(head.parts) {
        let end = first.checked_add(end).filter(|own| *own >= from && *own <= data.len())?;
        to.bytes = from..end;
        from = end;
    }
    Some(all)
}

impl Stream {
    pub(crate) const fn new() -> Self {
        Self { bytes: Vec::new(), from: 0, before: 0, is_last: false, head: None }
    }

    pub(crate) fn reset(&mut self) {
        self.bytes.clear();
        (self.from, self.before, self.is_last, self.head) = (0, 0, false, None);
    }

    pub(crate) fn finish(&mut self) {
        self.is_last = true;
    }

    /// The stream ended: another can only begin with a head.
    pub(crate) fn end(&mut self) {
        self.head = None;
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        let all = self.bytes.len();
        let from = self.from.min(all);
        self.bytes.copy_within(from.., 0);
        self.bytes.truncate(all.saturating_sub(from));
        self.before = self.before.saturating_add(u64::try_from(from).unwrap_or(u64::MAX));
        self.from = 0;
        self.bytes.try_reserve(bytes.len()).map_err(|_unavailable| OutOfMemory)?;
        self.bytes.extend_from_slice(bytes);
        self.is_last = false;
        Ok(())
    }

    pub(crate) fn of(&self, bytes: &Range<usize>) -> &[u8] {
        self.bytes.get(bytes.clone()).unwrap_or_default()
    }

    /// The next access unit of which all bytes are there, or `None` if more are needed.
    pub(crate) fn next(&mut self) -> Option<Unit> {
        loop {
            let rest = self.bytes.get(self.from..).unwrap_or_default();
            let first = rest.first_chunk::<LEAST>()?;
            let size = usize::from(u16::from_be_bytes([first[0] & 0xF, first[1]])).wrapping_mul(2);
            let is_start = first.get(UNIT..).is_some_and(head::begins);
            if size < LEAST && self.head.is_none()
                || size <= UNIT
                || !is_start && self.head.is_none()
            {
                self.skip();
                continue;
            }
            let Some(data) = rest.get(..size) else {
                if !self.is_last {
                    return None;
                }
                self.skip();
                continue;
            };
            let head = if is_start { data.get(UNIT..).and_then(Head::read) } else { self.head };
            let own = head.and_then(|own| Some((own, parts(data, &own, is_start)?)));
            let Some((head, parts)) = own else {
                self.skip();
                continue;
            };
            let at = self.before.saturating_add(u64::try_from(self.from).unwrap_or(u64::MAX));
            let bytes = self.from..self.from.saturating_add(size);
            self.from = bytes.end;
            self.head = Some(head);
            return Some(Unit { bytes, at, head, is_start, parts });
        }
    }

    /// Goes on to where a head can be.
    fn skip(&mut self) {
        self.head = None;
        let from = self.from.saturating_add(1);
        let rest = self.bytes.get(from..).unwrap_or_default();
        // (Where fewer bytes are left than tell, more are needed.)
        let next = rest.windows(LEAST).position(|own| own.get(UNIT..).is_some_and(head::begins));
        let left = rest.len().saturating_sub(LEAST.saturating_sub(1));
        self.from = from.saturating_add(next.unwrap_or(left)).min(self.bytes.len());
    }
}
