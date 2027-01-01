//! What is to be done for the samples of a picture, once all is read that is stored of it.

use crate::Error;

/// How the samples of a square differ from what is predicted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rest {
    /// Not at all.
    None,
    /// By a sum of waves.
    Waves,
    /// By what is told of each, in steps.
    Steps,
    /// By what is told of each.
    Exact,
}

/// A square of one plane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct One {
    /// Where it is, from the corner of the largest square that it is in.
    pub(crate) x: u8,
    pub(crate) y: u8,
    pub(crate) plane: u8,
    /// Its side, as a power of two.
    pub(crate) log2: u8,
    /// How it is predicted from its own picture, unless its block is made of others.
    pub(crate) mode: Option<u8>,
    pub(crate) rest: Rest,
    /// Its block is stored without loss.
    pub(crate) is_exact: bool,
    /// Each sample tells how its difference differs from that of the one before it: of the one above it, or else at its left.
    pub(crate) differences: Option<bool>,
    /// So many 8ths of what light is off by are added.
    pub(crate) scale: i8,
    /// How far across and down there are numbers.
    pub(crate) far: (u8, u8),
    pub(crate) count: u16,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Work {
    /// A part is made of other pictures: [`crate::grid::Map::motion`] says of which.
    Take {
        x: u8,
        y: u8,
        wide: u8,
        high: u8,
    },
    One(One),
    /// The samples of a square are told as they are.
    Stored {
        x: u8,
        y: u8,
        side: u8,
    },
}

/// Where what there is to do for a square begins, and where it ends.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mark {
    pub(crate) all: usize,
    pub(crate) numbers: usize,
    pub(crate) stored: usize,
}

impl Mark {
    /// The same once there is so much before it.
    pub(crate) fn after(self, before: Self) -> Self {
        Self {
            all: self.all.saturating_add(before.all),
            numbers: self.numbers.saturating_add(before.numbers),
            stored: self.stored.saturating_add(before.stored),
        }
    }
}

#[derive(Default)]
pub(crate) struct Works {
    all: Vec<Work>,
    /// Places in a square, row after row, with the number that is there.
    pub(crate) numbers: Vec<(u16, i16)>,
    pub(crate) stored: Vec<u16>,
    /// There was no memory for some.
    pub(crate) is_short: bool,
}

/// Room is made for so many at once.
const MANY: usize = 1024;

impl Works {
    /// Nothing is left but the memory.
    pub(crate) fn clear(&mut self) {
        self.all.clear();
        self.numbers.clear();
        self.stored.clear();
        self.is_short = false;
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark { all: self.all.len(), numbers: self.numbers.len(), stored: self.stored.len() }
    }

    /// Takes over all of another: how much there was before.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub(crate) fn append(&mut self, own: &Self) -> Result<Mark, Error> {
        let before = self.mark();
        self.all.try_reserve(own.all.len()).map_err(|_e| Error::OutOfMemory)?;
        self.all.extend_from_slice(&own.all);
        self.numbers.try_reserve(own.numbers.len()).map_err(|_e| Error::OutOfMemory)?;
        self.numbers.extend_from_slice(&own.numbers);
        self.stored.try_reserve(own.stored.len()).map_err(|_e| Error::OutOfMemory)?;
        self.stored.extend_from_slice(&own.stored);
        Ok(before)
    }

    pub(crate) fn push(&mut self, own: Work) {
        if self.all.len() == self.all.capacity() && self.all.try_reserve(MANY).is_err() {
            self.is_short = true;
            return;
        }
        self.all.push(own);
    }

    /// There is room for the numbers of the largest square.
    pub(crate) fn make_room(&mut self) -> bool {
        let is_there = self.numbers.try_reserve(MANY).is_ok();
        self.is_short |= !is_there;
        is_there
    }

    pub(crate) fn store(&mut self, count: usize) -> Result<(), Error> {
        self.stored.try_reserve(count).map_err(|_e| Error::OutOfMemory)
    }

    pub(crate) fn between(&self, from: Mark, to: Mark) -> &[Work] {
        self.all.get(from.all..to.all).unwrap_or_default()
    }
}
