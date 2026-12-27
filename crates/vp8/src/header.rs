//! What a frame begins with (9), and what of those before it that needs.

use crate::bools::{Bools, Place};
use crate::tables::{CHANCES, CHANGES, COLOUR, Chances, LIGHT, VECTOR, VECTOR_CHANGES, VECTORS};
use crate::{Error, Limits};

/// How many frames are kept for others: the last, the golden, and the other one.
pub(crate) const KEPT: usize = 3;
/// The three bytes in a frame that is made of no others (9.1).
const SYNC: [u8; 3] = [0x9D, 0x01, 0x2A];
/// Bytes before the first part: of any frame, and of one that is made of no others.
const SHORT_HEAD: usize = 3;
const LONG_HEAD: usize = 10;
/// The last way there is of making frames of others; those after it were left for later (9.1).
const LAST_VERSION: u8 = 3;
/// So many changes of probabilities are done again for a frame at the most, before all are written down as they are: these are then a small
/// part of what is held.
const CHANGES_HELD: usize = 2048;

/// What is different in the four parts of a frame (9.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segments {
    /// How coarse steps are, and how strong the filter of edges is: instead of what is said of the frame, or more than that.
    pub steps: [i16; 4],
    pub levels: [i16; 4],
    pub absolute: bool,
    /// How likely each of the decisions is on which part a square is of; none, if that is as in the frame before.
    pub told: Option<[u8; 3]>,
}

/// What a frame begins with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// It is made of no others, and all after it begins with it.
    pub key: bool,
    pub shown: bool,
    /// How it is made of others: 0 with a filter of six samples, 1 and 2 with one of two; and 3 colours only by whole samples.
    pub version: u8,
    pub width: u32,
    pub height: u32,
    /// How much larger it is to be shown, across and down: 0 not at all, 1 by five quarters, 2 by five thirds, 3 twice.
    pub larger: (u8, u8),
    /// Which of the frames that are kept it takes the place of: the last, the golden, and the other one. (What else changes places before that is done when
    /// a [`crate::Run`] reads it.)
    pub takes: [bool; KEPT],
    /// Which of them come after it, so that vectors to them are turned round.
    pub later: [bool; KEPT],
    pub segments: Option<Segments>,
    /// The filter of edges: the simple one, or the usual; how strong; and how sharp all stays.
    pub simple: bool,
    pub level: u8,
    pub sharpness: u8,
    /// How much its level changes, if it does: by which frame a square is made of (none, and the three), and by how it is made (in small
    /// blocks; as it was; with a vector; with several).
    pub by_frame: Option<[i16; 4]>,
    pub by_way: [i16; 4],
    /// How coarse steps are; and how far other steps are off that of light: of the first number, of the first of the means and of their others, and
    /// of the first of colours and of their others.
    pub step: u8,
    pub off: [i16; 5],
    /// How likely it is that a square has numbers, if that is told; that it is made of another frame, and of which.
    pub(crate) filled: Option<u8>,
    pub(crate) other: u8,
    pub(crate) which: [u8; 2],
    /// Where the first part goes on after this, and where it ends in the sample; and into how many the numbers are parted that follow it.
    pub(crate) place: Place,
    pub(crate) first: (usize, usize),
    pub(crate) parts: usize,
}

impl Header {
    /// How many squares of 16 by 16 samples it has across and down.
    pub(crate) fn squares(&self) -> (usize, usize) {
        let one = |own: u32| crate::size(own.div_ceil(16));
        (one(self.width), one(self.height))
    }

    /// Those of all its squares. Some of these samples are not shown, but others are made of them.
    pub(crate) fn pixels(&self) -> u64 {
        let one = |own: u32| u64::from(own.div_ceil(16)).saturating_mul(16);
        one(self.width).saturating_mul(one(self.height))
    }
}

/// All that a frame is read with that those before it said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Set {
    pub(crate) chances: Chances,
    pub(crate) vectors: [[u8; VECTOR]; 2],
    pub(crate) light: [u8; 4],
    pub(crate) colour: [u8; 3],
}

const FIRST: Set = Set { chances: CHANCES, vectors: VECTORS, light: LIGHT, colour: COLOUR };

/// Which of them is another, and what it is.
type Change = (u16, u8);

impl Set {
    fn change(&mut self, (which, own): Change) {
        let mut which = usize::from(which);
        let all: [&mut [u8]; 4] = [
            self.chances.as_flattened_mut().as_flattened_mut().as_flattened_mut(),
            self.vectors.as_flattened_mut(),
            &mut self.light,
            &mut self.colour,
        ];
        for some in all {
            if let Some(slot) = some.get_mut(which) {
                *slot = own;
                return;
            }
            which = which.wrapping_sub(some.len());
        }
    }
}

/// Where the changes are that lead to what a frame is read with: from which of those that were written down, and which of those that stay and
/// of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Way {
    base: usize,
    stay: (usize, usize),
    own: (usize, usize),
}

/// All probabilities of a film. (Each whole for each frame would be a kilobyte; the changes are no more than some times what they are stored in.)
#[derive(Debug, Default)]
pub(crate) struct Sets {
    /// Those that are written down, but for the ones that all begin with: these are number 0.
    bases: Vec<Set>,
    stay: Vec<Change>,
    pass: Vec<Change>,
    /// Where the next frame begins.
    way: Way,
}

fn some(list: &[Change], (from, to): (usize, usize)) -> &[Change] {
    list.get(from..to).unwrap_or_default()
}

fn room<T>(list: &mut Vec<T>, more: usize) -> Result<(), Error> {
    list.try_reserve(more).map_err(|_e| Error::OutOfMemory)
}

impl Sets {
    /// What a frame is read with.
    pub(crate) fn get(&self, way: Way) -> Set {
        let base = way.base.checked_sub(1).and_then(|own| self.bases.get(own));
        let mut own = base.copied().unwrap_or(FIRST);
        for change in some(&self.stay, way.stay).iter().chain(some(&self.pass, way.own)) {
            own.change(*change);
        }
        own
    }

    /// The changes of the next frame, which stay for those after it or not.
    fn push(&mut self, own: &[Change], is_new: bool, stays: bool) -> Result<Way, Error> {
        room(&mut self.bases, 1)?;
        let list = if stays { &mut self.stay } else { &mut self.pass };
        room(list, own.len())?;
        let from = list.len();
        list.extend_from_slice(own);
        let to = list.len();
        if is_new {
            let from = if stays { from } else { self.stay.len() };
            self.way = Way { base: 0, stay: (from, from), own: (0, 0) };
        }
        if stays {
            self.way.stay.1 = to;
        }
        let way = Way { own: if stays { (0, 0) } else { (from, to) }, ..self.way };
        if self.way.stay.1.saturating_sub(self.way.stay.0) > CHANGES_HELD {
            let all = self.get(self.way);
            self.bases.push(all);
            self.way = Way { base: self.bases.len(), stay: (to, to), own: (0, 0) };
        }
        Ok(way)
    }
}

/// What headers leave for those after them, but for probabilities.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct State {
    size: Option<(u32, u32)>,
    larger: (u8, u8),
    segments: Segments,
    by_frame: [i16; 4],
    by_way: [i16; 4],
}

/// What a header says besides: which frame each of the places has before this one takes some.
pub(crate) type Moves = [usize; KEPT];

fn low(own: u32) -> u8 {
    own.to_le_bytes()[0]
}

impl State {
    /// Reads a frame's header. If that fails, nothing is as if it had been read.
    pub(crate) fn read(
        &mut self,
        data: &[u8],
        limits: Limits,
        sets: &mut Sets,
        changes: &mut Vec<Change>,
    ) -> Result<(Header, Moves, Way), Error> {
        let [a, b, c] = *data.first_chunk::<SHORT_HEAD>().ok_or(Error::Truncated)?;
        let tag = u32::from_le_bytes([a, b, c, 0]);
        let (key, version) = (tag & 1 == 0, low(tag.wrapping_shr(1) & 7));
        let mut state = *self;
        if version > LAST_VERSION {
            return Err(Error::Unsupported("a version that there was none of yet"));
        }
        let mut from = SHORT_HEAD;
        if key {
            let head = data.first_chunk::<LONG_HEAD>().ok_or(Error::Truncated)?;
            let [_, _, _, s0, s1, s2, w0, w1, h0, h1] = *head;
            if [s0, s1, s2] != SYNC {
                return Err(Error::Corrupt("no VP8 frame"));
            }
            let side = |low: u8, high: u8| {
                (u32::from(u16::from_le_bytes([low, high & 0x3F])), high.wrapping_shr(6))
            };
            let ((width, wide), (height, high)) = (side(w0, w1), side(h0, h1));
            if width == 0 || height == 0 {
                return Err(Error::Corrupt("a frame without samples"));
            }
            state = Self { size: Some((width, height)), larger: (wide, high), ..Self::default() };
            from = LONG_HEAD;
        }
        let (width, height) = state.size.ok_or(Error::Corrupt("a film that begins with none"))?;
        let long = crate::size(tag.wrapping_shr(5));
        let first = (from, from.saturating_add(long));
        let own = data.get(from..).unwrap_or_default();
        let mut bits = Bools::new(own.get(..long).unwrap_or(own));
        if key {
            // (What colours are, and whether samples have to be held within 8 bits: they are in any case.)
            let _ = bits.number(2);
        }
        let segments = state.segments(&mut bits);
        let simple = bits.flag();
        let (level, sharpness) = (low(bits.number(6)), low(bits.number(3)));
        let is_by = bits.flag();
        if is_by && bits.flag() {
            for slot in state.by_frame.iter_mut().chain(&mut state.by_way) {
                *slot = bits.maybe(6).unwrap_or(*slot);
            }
        }
        let parts = 1usize.wrapping_shl(bits.number(2));
        let step = low(bits.number(7));
        let off = [(); 5].map(|()| bits.maybe(4).unwrap_or(0));
        let (takes, later, moves, stays) = places(&mut bits, key);
        changes.clear();
        room(changes, size_of::<Set>())?;
        chances(&mut bits, changes);
        let filled = bits.flag().then(|| bits.byte());
        let (mut other, mut which) = (0, [0; 2]);
        if !key {
            other = bits.byte();
            which = [bits.byte(), bits.byte()];
            ways(&mut bits, changes);
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        let head = Header {
            key,
            shown: tag & 0x10 != 0,
            version,
            width,
            height,
            larger: state.larger,
            takes,
            later,
            segments,
            simple,
            level,
            sharpness,
            by_frame: is_by.then_some(state.by_frame),
            by_way: state.by_way,
            step,
            off,
            filled,
            other,
            which,
            place: bits.place(),
            first,
            parts,
        };
        if width.max(height) > limits.max_side || head.pixels() > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        let way = sets.push(changes, key, stays)?;
        *self = state;
        Ok((head, moves, way))
    }

    /// (9.3)
    fn segments(&mut self, bits: &mut Bools<'_>) -> Option<Segments> {
        if !bits.flag() {
            return None;
        }
        let is_told = bits.flag();
        if bits.flag() {
            self.segments.absolute = bits.flag();
            self.segments.steps = [(); 4].map(|()| bits.maybe(7).unwrap_or(0));
            self.segments.levels = [(); 4].map(|()| bits.maybe(6).unwrap_or(0));
        }
        let told =
            is_told.then(|| [(); 3].map(|()| if bits.flag() { bits.byte() } else { u8::MAX }));
        Some(Segments { told, ..self.segments })
    }
}

/// Which frames are kept from now on (9.7, 9.8): which places this one takes, which of them come after it, which frame is in each before that; and
/// whether the probabilities stay.
fn places(bits: &mut Bools<'_>, key: bool) -> ([bool; KEPT], [bool; KEPT], Moves, bool) {
    if key {
        return ([true; KEPT], [false; KEPT], [0, 1, 2], bits.flag());
    }
    let (golden, other) = (bits.flag(), bits.flag());
    let to_golden = if golden { 0 } else { bits.number(2) };
    let to_other = if other { 0 } else { bits.number(2) };
    let later = [false, bits.flag(), bits.flag()];
    let stays = bits.flag();
    // (The other one first, as in libvpx: where each is to take the place of the other, both are then the golden one.)
    let mut moves = [0, 1, 2];
    moves[2] = match to_other {
        1 => 0,
        2 => 1,
        _ => 2,
    };
    moves[1] = match to_golden {
        1 => 0,
        2 => moves[2],
        _ => 1,
    };
    ([bits.flag(), golden, other], later, moves, stays)
}

/// (13.4)
fn chances(bits: &mut Bools<'_>, to: &mut Vec<Change>) {
    let all = CHANGES.as_flattened().as_flattened().as_flattened();
    for (which, &change) in (0u16..).zip(all) {
        if bits.read(change) {
            to.push((which, bits.byte()));
        }
    }
}

/// How squares are made of others (16.2), and vectors (17.2).
fn ways(bits: &mut Bools<'_>, to: &mut Vec<Change>) {
    let after = |list: &[u8]| u16::try_from(list.len()).unwrap_or(u16::MAX);
    let vectors = after(CHANGES.as_flattened().as_flattened().as_flattened());
    let light = vectors.wrapping_add(after(VECTORS.as_flattened()));
    let colour = light.wrapping_add(after(&LIGHT));
    if bits.flag() {
        to.extend((light..colour).map(|which| (which, bits.byte())));
    }
    if bits.flag() {
        to.extend((colour..colour.wrapping_add(after(&COLOUR))).map(|which| (which, bits.byte())));
    }
    for (which, &change) in (vectors..).zip(VECTOR_CHANGES.as_flattened()) {
        if bits.read(change) {
            let own = low(bits.number(7));
            to.push((which, if own > 0 { own.wrapping_mul(2) } else { 1 }));
        }
    }
}
