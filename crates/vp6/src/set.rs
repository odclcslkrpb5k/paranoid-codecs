//! What a frame is read with: how likely all things are. Frames change some, which stays until one begins anew.

use crate::tables::{FIELD_GROUPS, KINDS, LONG, ORDER, RUNS, SHORT, SIGNS, SIZES};
use crate::{Error, at};

/// Where each part begins: how often each kind of square comes, 20 numbers for each of three ways.
const KINDS_AT: usize = 0;
/// Whether a vector is long, across and down.
pub(crate) const LONG_AT: usize = 60;
/// Its sign.
pub(crate) const SIGN_AT: usize = 62;
/// Choices for short ones: 7 for each direction.
pub(crate) const SHORT_AT: usize = 64;
/// Bits of long ones: 8 for each.
pub(crate) const SIZE_AT: usize = 78;
/// Choices for the first number of a block: 11 for how light it is, and for colours.
pub(crate) const FIRST_AT: usize = 94;
/// Runs of zeros: 14 for those that begin early, and late.
pub(crate) const RUNS_AT: usize = 116;
/// Choices for all other numbers: 11 for each of 6 bands, of 3 kinds of the number before, of 2 kinds of planes.
pub(crate) const OTHERS_AT: usize = 144;
/// The group that each number of a block is in.
pub(crate) const GROUPS_AT: usize = 540;
/// All of them.
const ALL: usize = 604;

/// The groups at first (table 16): the last number in the usual order that is in each.
const GROUPS: [u8; 16] = [1, 4, 10, 12, 15, 19, 21, 26, 28, 34, 36, 42, 48, 53, 57, 63];

/// So many changes are kept before all is written down again.
const CHANGES_HELD: usize = 1200;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Set {
    all: [u8; ALL],
}

impl Set {
    /// What a frame begins with that begins anew, of two fields or not. (Its choices are all told, as far as they are not even.)
    pub(crate) fn new(has_fields: bool) -> Self {
        let mut own = Self { all: [128; ALL] };
        own.put(KINDS_AT, KINDS.as_flattened());
        own.put(LONG_AT, &LONG);
        own.put(SIGN_AT, &SIGNS);
        own.put(SHORT_AT, SHORT.as_flattened());
        own.put(SIZE_AT, SIZES.as_flattened());
        own.put(RUNS_AT, RUNS.as_flattened());
        if has_fields {
            own.put(GROUPS_AT, &FIELD_GROUPS);
            return own;
        }
        let mut group = 0u8;
        for (to, number) in own.all.iter_mut().skip(GROUPS_AT).zip(0u8..64) {
            *to = group;
            if number > 0 && GROUPS.get(usize::from(group)) == Some(&number) {
                group = group.wrapping_add(1);
            }
        }
        own
    }

    fn put(&mut self, from: usize, own: &[u8]) {
        for (to, own) in self.all.iter_mut().skip(from).zip(own) {
            *to = *own;
        }
    }

    pub(crate) fn get(&self, number: usize) -> u8 {
        at(&self.all, number)
    }

    pub(crate) fn set(&mut self, number: usize, own: u8) {
        if let Some(to) = self.all.get_mut(number) {
            *to = own;
        }
    }

    /// Some of them, from a place on.
    #[inline]
    pub(crate) fn some<const N: usize>(&self, from: usize) -> [u8; N] {
        self.all.get(from..).and_then(<[u8]>::first_chunk).copied().unwrap_or([128; N])
    }

    pub(crate) fn kinds(&self, way: usize) -> [u8; 20] {
        self.some(KINDS_AT.wrapping_add(way.wrapping_mul(20)))
    }

    pub(crate) fn put_kinds(&mut self, way: usize, own: &[u8; 20]) {
        self.put(KINDS_AT.wrapping_add(way.wrapping_mul(20)), own);
    }

    /// Which number of the usual order each is, in the order in which they come. (Within a group they are in the usual order.)
    fn places(&self) -> [u8; 64] {
        let mut own = [0; 64];
        let groups = self.some::<64>(GROUPS_AT);
        let mut to = own.iter_mut().skip(1);
        for group in 0..16 {
            for (number, _) in (0u8..64).zip(groups).skip(1).filter(|one| one.1 == group) {
                if let Some(to) = to.next() {
                    *to = number;
                }
            }
        }
        own
    }

    /// Where each number of a block goes, in the order in which they come: column by column.
    pub(crate) fn order(&self) -> [u8; 64] {
        self.places().map(|own| {
            let place = at(&ORDER, own.into());
            place.wrapping_shr(3) | (place & 7).wrapping_shl(3)
        })
    }

    /// The furthest in the usual order that any number is until then.
    pub(crate) fn reach(&self) -> [u8; 64] {
        let mut most = 0;
        self.places().map(|own| {
            most = own.max(most);
            most
        })
    }
}

/// Where what a frame is read with is written down: from which whole one on, and which changes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Way {
    whole: usize,
    from: usize,
    to: usize,
}

/// All that frames are read with. (Each whole would be 600 bytes a frame; most frames change next to nothing.)
#[derive(Debug, Default)]
pub(crate) struct Sets {
    whole: Vec<Set>,
    changes: Vec<(u16, u8)>,
    way: Way,
}

impl Sets {
    pub(crate) fn get(&self, way: Way) -> Set {
        let mut own = self.whole.get(way.whole).copied().unwrap_or_else(|| Set::new(false));
        for (number, to) in self.changes.get(way.from..way.to).unwrap_or_default() {
            own.set((*number).into(), *to);
        }
        own
    }

    /// What the last frame was read with.
    pub(crate) fn last(&self) -> Set {
        self.get(self.way)
    }

    /// Writes down what the next one is.
    pub(crate) fn push(&mut self, own: &Set, is_new: bool) -> Result<Way, Error> {
        let last = self.last();
        let changes =
            last.all.iter().zip(&own.all).zip(0u16..u16::MAX).filter(|((was, own), _)| was != own);
        let count = changes.clone().fold(0usize, |all, _| all.wrapping_add(1));
        let held = self.way.to.saturating_sub(self.way.from).saturating_add(count);
        if is_new || held > CHANGES_HELD {
            self.whole.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.way =
                Way { whole: self.whole.len(), from: self.changes.len(), to: self.changes.len() };
            self.whole.push(*own);
            return Ok(self.way);
        }
        self.changes.try_reserve(count).map_err(|_e| Error::OutOfMemory)?;
        self.changes.extend(changes.map(|((_, own), number)| (number, *own)).take(count));
        self.way.to = self.changes.len();
        Ok(self.way)
    }
}
