//! What was read of blocks, kept until their samples are made: so that the two need not be done by the same thread, nor at the same time.

use crate::make::Piece;
use crate::tile::Block;
use crate::transform::COLUMN;

/// How many bits say where a number is in a transform: [`COLUMN`] squared. (The others hold the number: of samples of 12 bits it has 20.)
const PLACE_BITS: u32 = 10;
const _: () = assert!(COLUMN * COLUMN == 1 << PLACE_BITS);

/// What is left of a transform after prediction.
#[derive(Clone, Copy)]
pub(crate) struct Rest {
    pub(crate) kind: u8,
    /// How many rows and columns have numbers, and how many there are in the list.
    pub(crate) reach: (u8, u8),
    pub(crate) count: u16,
}

/// A transform, and what is to be done for it.
#[derive(Clone, Copy)]
pub(crate) struct Part {
    pub(crate) piece: Piece,
    /// It is predicted from the frame itself.
    pub(crate) is_predicted: bool,
    pub(crate) rest: Option<Rest>,
}

/// A block; and how long the lists were after it.
struct Told {
    block: Block,
    parts: usize,
    /// Where the colours of its palettes begin for each of its samples, of light and of colours.
    indices: [usize; 2],
}

/// How long the lists were after a square.
#[derive(Clone, Copy, Default)]
struct Ends {
    blocks: usize,
    parts: usize,
    numbers: usize,
}

/// Blocks in their order.
#[derive(Default)]
pub(crate) struct Record {
    blocks: Vec<Told>,
    parts: Vec<Part>,
    numbers: Vec<i32>,
    indices: Vec<u8>,
    ends: Vec<Ends>,
    /// Where those of the block begin that is being read.
    begun: [usize; 2],
    /// There was no memory for all of it.
    pub(crate) is_short: bool,
}

/// Adds one, or says that there is no memory.
fn add<T>(all: &mut Vec<T>, own: T, is_short: &mut bool) {
    // (Many at once, as this is asked for each.)
    if all.len() < all.capacity() || all.try_reserve(1).is_ok() {
        all.push(own);
    } else {
        *is_short = true;
    }
}

/// A number with its place in the list that it is made from.
pub(crate) fn placed(place: usize, v: i32) -> i32 {
    v.wrapping_shl(PLACE_BITS) | i32::try_from(place).unwrap_or(0)
}

impl Record {
    pub(crate) fn clear(&mut self) {
        self.blocks.clear();
        self.parts.clear();
        self.numbers.clear();
        self.indices.clear();
        self.ends.clear();
    }

    pub(crate) fn block(&mut self, block: Block) {
        let own = Told { block, parts: self.parts.len(), indices: self.begun };
        add(&mut self.blocks, own, &mut self.is_short);
    }

    pub(crate) fn part(&mut self, part: Part) {
        add(&mut self.parts, part, &mut self.is_short);
    }

    /// Room for the numbers of the transform that is being read, all 0; none if there is no memory for that.
    pub(crate) fn numbers(&mut self, count: usize) -> &mut [i32] {
        let from = self.numbers.len();
        if self.numbers.try_reserve(count).is_err() {
            self.is_short = true;
            return &mut [];
        }
        self.numbers.resize(from.saturating_add(count), 0);
        self.numbers.get_mut(from..).unwrap_or_default()
    }

    /// The transform is broken: it has none of the numbers there was room made for.
    pub(crate) fn no_numbers(&mut self, count: usize) {
        self.numbers.truncate(self.numbers.len().saturating_sub(count));
    }

    /// Which colour each sample of a block has.
    pub(crate) fn colours(&mut self, which: usize, all: &[u8]) {
        if self.indices.try_reserve(all.len()).is_err() {
            self.is_short = true;
            return;
        }
        if let Some(slot) = self.begun.get_mut(which) {
            *slot = self.indices.len();
        }
        self.indices.extend_from_slice(all);
    }

    /// What was read until now is a square: see [`Self::squares`].
    pub(crate) fn end_square(&mut self) {
        let own = Ends {
            blocks: self.blocks.len(),
            parts: self.parts.len(),
            numbers: self.numbers.len(),
        };
        add(&mut self.ends, own, &mut self.is_short);
    }

    /// About how much memory it takes.
    pub(crate) fn bytes(&self) -> usize {
        let of = |count: usize, each: usize| count.saturating_mul(each);
        of(self.blocks.len(), size_of::<Told>())
            .saturating_add(of(self.parts.len(), size_of::<Part>()))
            .saturating_add(of(self.numbers.len(), size_of::<i32>()))
            .saturating_add(self.indices.len())
    }

    /// All of it.
    pub(crate) fn whole(&self) -> Read<'_> {
        Read {
            blocks: &self.blocks,
            before: 0,
            parts: &self.parts,
            numbers: &self.numbers,
            indices: &self.indices,
        }
    }

    /// The squares, one after the other.
    pub(crate) fn squares(&self) -> impl Iterator<Item = Read<'_>> {
        let mut from = Ends::default();
        self.ends.iter().map(move |to| {
            let own = Read {
                blocks: self.blocks.get(from.blocks..to.blocks).unwrap_or_default(),
                before: from.parts,
                parts: self.parts.get(from.parts..to.parts).unwrap_or_default(),
                numbers: self.numbers.get(from.numbers..to.numbers).unwrap_or_default(),
                indices: &self.indices,
            };
            from = *to;
            own
        })
    }
}

/// Some blocks that were read.
#[derive(Clone, Copy)]
pub(crate) struct Read<'r> {
    blocks: &'r [Told],
    /// How many transforms the blocks before these have.
    before: usize,
    parts: &'r [Part],
    numbers: &'r [i32],
    indices: &'r [u8],
}

impl<'r> Read<'r> {
    /// Does something with each block and the transforms it has, in their order.
    pub(crate) fn each(self, mut act: impl FnMut(&'r Block, Parts<'r>)) {
        let (mut from, mut numbers) = (0, self.numbers);
        for own in self.blocks {
            let end = own.parts.wrapping_sub(self.before);
            let parts = self.parts.get(from..end).unwrap_or_default();
            from = end;
            let count = parts
                .iter()
                .filter_map(|own| own.rest)
                .fold(0usize, |sum, own| sum.wrapping_add(usize::from(own.count)));
            let (own_numbers, rest) = numbers.split_at_checked(count).unwrap_or_default();
            numbers = rest;
            let indices = own.indices.map(|from| self.indices.get(from..).unwrap_or_default());
            act(&own.block, Parts { all: parts, numbers: own_numbers, indices });
        }
    }
}

/// The transforms of a block, and what they are made from.
#[derive(Clone, Copy)]
pub(crate) struct Parts<'r> {
    pub(crate) all: &'r [Part],
    numbers: &'r [i32],
    pub(crate) indices: [&'r [u8]; 2],
}

impl Parts<'_> {
    /// Puts the numbers of the next transform where they belong.
    pub(crate) fn numbers(&mut self, count: u16, to: &mut [i32]) {
        let own = self.numbers.split_at_checked(count.into()).unwrap_or_default();
        self.numbers = own.1;
        // (Of a length that is known no place needs to be compared with it.)
        let Some(to) = to.first_chunk_mut::<{ COLUMN * COLUMN }>() else { return };
        for v in own.0 {
            let place = v & 1i32.wrapping_shl(PLACE_BITS).wrapping_sub(1);
            if let Some(slot) = to.get_mut(usize::try_from(place).unwrap_or(0)) {
                *slot = v.wrapping_shr(PLACE_BITS);
            }
        }
    }
}
