//! `RealAudio` in Matroska: each block has one packet of those that belong together, as they lie in `RealMedia`. They are given as one sample, from the first
//! block on to the last, with what lies between them.

use crate::ebml::{header, long};
use crate::line::One;
use crate::real_heads::{Order, Voice};
use crate::{Error, id};

/// The most bytes from the first of them to the last, with all pictures between: as in `RealMedia`.
const LARGEST: u64 = 1 << 28;

/// The rows of a track, as far as they have come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Woven {
    order: Order,
    /// Of those that are not all there yet: where the first lies, when it is heard, and how many there are.
    now: Option<(u64, i64, usize)>,
    /// Whether the film marks where some begin: known from its second block on. (Others mark all blocks of sound, or none.)
    is_marked: Option<bool>,
    /// Which row comes next is not known. It is waited for a mark.
    is_waiting: bool,
    /// When the last one was heard that was passed over.
    passed: Option<i64>,
}

impl Woven {
    /// By what sets up the codec: `None` if each block is a sample.
    pub(crate) fn new(setup: &[u8]) -> Option<Self> {
        let order = Voice::new(setup)?.order;
        matches!(order, Order::Woven { .. }).then_some(Self {
            order,
            now: None,
            is_marked: None,
            is_waiting: false,
            passed: None,
        })
    }

    /// The same track, from the film's beginning on or from elsewhere.
    pub(crate) fn again(self, is_elsewhere: bool) -> Self {
        Self { now: None, is_waiting: is_elsewhere, passed: None, ..self }
    }

    /// Whether what is heard then was passed over, as far as is known.
    pub(crate) fn is_after(&self, time: i64) -> bool {
        self.passed.is_some_and(|own| own > time)
    }

    /// The next block, from `at` to `end`: a sample, if it is the last of its rows.
    pub(crate) fn next(&mut self, (at, end): (u64, u64), shown: i64, is_mark: bool) -> Option<One> {
        if self.is_marked.is_none() && self.now.is_some() {
            self.is_marked = Some(!is_mark);
        }
        let is_first = is_mark && self.is_marked == Some(true);
        if self.is_waiting && !is_first {
            self.passed = Some(shown);
            return None;
        }
        self.is_waiting = false;
        // (If a mark comes too early, some are missing: those that are there are left out.)
        let (from, first, count) = self.now.filter(|_| !is_first).unwrap_or((at, shown, 0));
        let count = count.saturating_add(1);
        if count < self.order.rows().0 {
            self.now = Some((from, first, count));
            return None;
        }
        self.now = None;
        let size = end.checked_sub(from).filter(|own| *own <= LARGEST)?;
        let size = u32::try_from(size).ok()?;
        Some(One { at: from, size, shown: first, long: 0, begins: true })
    }

    /// Puts the rows of a sample of the track with this number together.
    pub(crate) fn unpack(&self, track: u64, own: &[u8], to: &mut Vec<u8>) -> Result<(), Error> {
        let (rows, row) = self.order.rows();
        let from = to.len();
        to.try_reserve(self.order.all()).map_err(|_unavailable| Error::OutOfMemory)?;
        to.resize(from.saturating_add(self.order.all()), 0);
        let to = to.get_mut(from..).unwrap_or_default();
        let (mut rest, mut count, mut is_cut) = (own, 0usize, false);
        while count < rows
            && let Some(head) = header(rest)
        {
            let inside = rest.get(head.before..).unwrap_or_default();
            if matches!(head.id, id::CLUSTER | id::GROUP) {
                rest = inside;
                continue;
            }
            let Some(size) = head.length.and_then(|own| usize::try_from(own).ok()) else { break };
            // (After the number of its track come a time and the flags, in three bytes.)
            if matches!(head.id, id::SIMPLE_BLOCK | id::BLOCK)
                && let Some((used, Some(number))) = long(inside)
                && number == track
            {
                is_cut = inside.len() < size;
                let own = inside.get(..size).unwrap_or(inside);
                let own = own.get(used.saturating_add(3)..).unwrap_or_default();
                self.order.put(count, own.get(..row).unwrap_or(own), to);
                count = count.saturating_add(1);
            }
            rest = inside.get(size..).unwrap_or_default();
        }
        self.order.finish(to);
        if count < rows || is_cut { Err(Error::Truncated) } else { Ok(()) }
    }
}
