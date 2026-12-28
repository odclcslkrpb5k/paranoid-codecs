//! Frames from their slices, in two steps. First all is read but samples ([`Reading`]): of other frames that needs no more than the motion of
//! some. Then samples are made ([`Told`]), of those of other frames, a row at a time.

use crate::bits::{Bits, Units, plain};
use crate::cabac::{self, Cabac};
use crate::codes::{self, Codes, Plain};
use crate::direct::Beside;
use crate::edges;
use crate::frame::{Frame, Motions, Sample, Shape, Sheets, Way};
use crate::grid::{Block, Layout, Motion};
use crate::groups::groups;
use crate::header::{FIRST_SLICE, Kind, Lines, PART, SLICE, Slice};
use crate::order::{Choice, Held, List, Now};
use crate::rows::{self, Borders, Makers, Whole};
use crate::run::{MISSING, Table};
use crate::sets::{Parameters, Sequence};
use crate::slice::{ITSELF, Other, Place, Read, Setting, read};
use crate::tables::states;
use crate::transform::Scales;
use crate::{Error, split};
use paranoid_reel::crew::Went;
use std::sync::{Arc, PoisonError};

#[cfg(test)]
pub(crate) mod made;

/// What a frame, or one field of it, is made from, as far as it was known from headers.
#[derive(Clone, Copy)]
pub(crate) struct Head<'a> {
    pub(crate) sequence: &'a Sequence,
    pub(crate) now: Now,
    pub(crate) held: &'a [Held],
}

/// And its data.
#[derive(Clone, Copy)]
pub(crate) struct Stored<'a> {
    pub(crate) head: Head<'a>,
    pub(crate) data: &'a [u8],
    /// Where its first slice begins, and how units are told apart.
    pub(crate) at: usize,
    pub(crate) long: usize,
    /// Which parameters slices mean by a number, and all there are.
    pub(crate) table: &'a Table<256>,
    pub(crate) parameters: &'a [(Parameters, usize)],
}

impl<'a> Stored<'a> {
    /// The parameters that a slice says it has: which of all, and what they are.
    fn meant(&self, id: u8) -> Option<(usize, &'a Parameters)> {
        let at = self.table.get(usize::from(id)).copied().flatten()?.into();
        Some((at, self.parameter(at)?))
    }

    fn parameter(&self, at: usize) -> Option<&'a Parameters> {
        self.parameters.get(at).map(|own| &own.0)
    }
}

/// What a frame is read by, and made by.
pub(crate) struct By<'a> {
    /// Itself, or its fields in their order.
    pub(crate) parts: [Option<Stored<'a>>; 2],
    pub(crate) number: usize,
    pub(crate) frame: &'a Frame,
    /// Those that it is made of.
    pub(crate) uses: &'a [(usize, Arc<Frame>)],
}

impl<'a> By<'a> {
    /// Which of those a frame is: see [`Other::place`]. (Of any other it is not said whether it is there: what comes of a damaged picture would
    /// hang on which ones happen to be held.)
    fn place(&self, frame: usize) -> Option<u8> {
        if frame == self.number {
            return Some(ITSELF);
        }
        let shape = self.frame.shape;
        let mut uses = self.uses.iter();
        let place = uses.position(|own| own.0 == frame && own.1.shape == shape)?;
        u8::try_from(place).ok().filter(|own| *own != ITSELF)
    }

    /// The lines of the first field, if fields are pictures of their own.
    pub(crate) fn first(&self) -> Lines {
        self.parts[0].as_ref().map_or(Lines::All, |own| own.head.now.lines)
    }

    /// The samples of a frame that is chosen from; and which field of it is there, if only one is: of the frame itself, for its second field. (Its first
    /// can't be made of itself, whatever it says.)
    #[inline]
    pub(crate) fn sheets<T: Sample>(
        &self,
        own: &Other,
        is_second: bool,
    ) -> Option<(&'a Sheets<T>, Option<Lines>)> {
        if own.place == ITSELF {
            let own = T::sheets(&self.frame.planes).filter(|_| is_second)?;
            return Some((own, Some(self.first())));
        }
        let (_, frame) = self.uses.get(usize::from(own.place))?;
        Some((T::sheets(&frame.planes)?, None))
    }
}

/// A slice, without what is in it.
#[derive(Debug)]
pub(crate) struct Cut {
    pub(crate) slice: Slice,
    /// Which parameters it has.
    pub(crate) parameters: usize,
    /// The pictures it chooses from.
    pub(crate) lists: [Vec<Other>; 2],
    /// Where its unit lies in the sample.
    pub(crate) at: std::ops::Range<usize>,
}

pub(crate) type Cuts = Vec<(Cut, Vec<u8>)>;

/// The slices of a picture, with their data: up to one that is of another.
pub(crate) fn cuts(of: &Stored<'_>, most: usize) -> Result<(Cuts, bool), Error> {
    let mut all: Cuts = Vec::new();
    let mut is_sound = true;
    for unit in (Units { data: of.data, at: of.at, long: of.long }) {
        let Some((&head, body)) = unit.data.split_first() else { continue };
        match head & 31 {
            SLICE | FIRST_SLICE => {}
            PART => return Err(Error::Unsupported("slices in parts")),
            _ => continue,
        }
        let at = unit.at..unit.at.saturating_add(unit.data.len());
        let mut data = Vec::new();
        plain(body, &mut data)?;
        let parameters = Slice::whose(&data).ok().and_then(|own| of.meant(own));
        let Some((which, parameters)) = parameters else {
            is_sound = false;
            continue;
        };
        let Ok(slice) = Slice::read((head, &data, false), of.head.sequence, parameters) else {
            is_sound = false;
            continue;
        };
        if slice.is_spare {
            continue;
        }
        if all.first().is_some_and(|first| slice.is_other(&first.0.slice)) {
            break;
        }
        if all.len() >= most {
            return Err(Error::Corrupt("more slices than macroblocks"));
        }
        all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        all.push((Cut { slice, parameters: which, lists: [Vec::new(), Vec::new()], at }, data));
    }
    Ok((all, is_sound))
}

/// Those that a slice chooses from; `place` says of each where it is. One that is not there is replaced by another that is.
pub(crate) fn others(
    list: &List,
    held: &[Held],
    place: impl Fn(usize) -> Option<u8>,
) -> Result<Vec<Other>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(list.iter().count()).map_err(|_e| Error::OutOfMemory)?;
    let find = |own: Choice| {
        let frame = own.frame?;
        let place = place(frame)?;
        let order = held.iter().find(|own| own.frame == Some(frame)).map(|own| own.order);
        let order = order.unwrap_or_default();
        Some(Other { frame, lines: own.lines, is_long: own.is_long, order, place })
    };
    let spare = list.iter().flatten().find_map(find);
    for own in list.iter() {
        let Some(own) = own.and_then(find).or(spare) else { break };
        all.push(own);
    }
    Ok(all)
}

pub(crate) fn layout(shape: &Shape, head: &Head<'_>) -> Layout {
    let lines = head.now.lines;
    let is_mixed = head.sequence.is_mixed && lines == Lines::All;
    Layout { across: shape.across, down: shape.down, lines, is_mixed }
}

/// What a slice goes by, once it is known what that is.
pub(crate) fn setting<'a>(
    cut: &'a Cut,
    parameters: &'a Parameters,
    head: &Head<'a>,
    (shape, number): (&Shape, u32),
) -> Setting<'a> {
    Setting {
        sequence: head.sequence,
        parameters,
        slice: &cut.slice,
        layout: layout(shape, head),
        number,
        lists: [&cut.lists[0], &cut.lists[1]],
        order: head.now.order,
        beside: None,
    }
}

/// Memory that a frame was read with, for another.
#[derive(Default)]
pub(crate) struct Spare {
    reads: [Read; 3],
    borders: Option<Borders>,
}

/// How far a slice is read, by one kind of numbers or the other.
struct Kept {
    place: Place,
    by_chance: Option<cabac::Kept>,
    plain: Option<codes::Kept>,
}

/// A slice that is being read, with its data, and how far it is.
struct Open {
    cut: Cut,
    data: Vec<u8>,
    going: Option<Kept>,
}

/// What was read of a frame, or of a field of it.
#[derive(Default)]
struct Part {
    cuts: Vec<Cut>,
    /// The number of its first slice.
    first: u32,
}

/// The group of each macroblock, and how far they had grown.
struct Map {
    grown: u32,
    all: Option<Vec<u8>>,
}

/// A frame that is being read. That can be left at any time, and be gone on with by another thread.
pub(crate) struct Reading {
    reads: [Read; 3],
    parts: [Option<Part>; 2],
    borders: Option<Borders>,
    /// Which of its parts is read, whether that is begun, and the slices that are still to be read of it.
    which: usize,
    is_begun: bool,
    rest: std::vec::IntoIter<(Cut, Vec<u8>)>,
    open: Option<Open>,
    /// How many slices were read.
    number: u32,
    /// The second field may be made of the first, which is of the same frame.
    before: Option<Motions>,
    map: Option<Map>,
    /// Which fields there are.
    lines: u8,
    /// All of it was there and valid.
    is_whole: bool,
}

impl Reading {
    pub(crate) fn new(by: &By<'_>, spare: Spare) -> Result<Self, Error> {
        let Spare { mut reads, borders } = spare;
        let shape = by.frame.shape;
        let blocks = shape.across.saturating_mul(shape.down);
        let mut room = by.frame.room.lock().unwrap_or_else(PoisonError::into_inner);
        for (own, motion) in reads.iter_mut().zip(&mut *room).take(shape.apart()) {
            own.motion = std::mem::take(motion);
            renew(&mut own.blocks, blocks, Block::EMPTY)?;
            renew(&mut own.motion, blocks, Motion::NONE)?;
            renew(&mut own.steps, blocks, [[[0; 2]; 16]; 2])?;
            own.coefficients.clear();
        }
        Ok(Self {
            reads,
            parts: [None, None],
            borders,
            which: 0,
            is_begun: false,
            rest: Vec::new().into_iter(),
            open: None,
            number: 0,
            before: None,
            map: None,
            lines: 0,
            is_whole: true,
        })
    }

    /// Reads on, about a row of macroblocks, or until `is_over`.
    ///
    /// # Errors
    /// What it is that is not supported, [`Error::OutOfMemory`], and that there are more slices than there can be.
    pub(crate) fn go_on(&mut self, by: &By<'_>, is_over: &dyn Fn() -> bool) -> Result<Went, Error> {
        while let Some(part) = by.parts.get(self.which) {
            if let Some(part) = part {
                if is_over() {
                    return Ok(Went::On);
                }
                if !self.is_begun {
                    self.begin(by, part)?;
                }
                if self.open.is_none() {
                    self.open = self.next(by, part)?;
                }
                if let Some(open) = self.open.take() {
                    return self.slice(by, part, open);
                }
            }
            self.which = self.which.saturating_add(1);
            (self.is_begun, self.before, self.map) = (false, None, None);
        }
        Ok(Went::Ended)
    }

    /// Begins with the frame, or a field of it.
    fn begin(&mut self, by: &By<'_>, part: &Stored<'_>) -> Result<(), Error> {
        let head = &part.head;
        self.is_begun = true;
        self.lines |= head.now.lines.mask();
        let mut own = Part { cuts: Vec::new(), first: self.number };
        let shape = by.frame.shape;
        if Shape::of(head.sequence) == shape {
            let count = layout(&shape, head).count().saturating_mul(shape.apart());
            let (all, is_sound) = cuts(part, count)?;
            self.is_whole &= is_sound && !all.is_empty();
            own.cuts.try_reserve_exact(all.len()).map_err(|_e| Error::OutOfMemory)?;
            self.rest = all.into_iter();
        } else {
            self.is_whole = false;
        }
        if let Some(to) = self.parts.get_mut(self.which) {
            *to = Some(own);
        }
        Ok(())
    }

    /// The next slice, if there is one, and what it chooses from.
    fn next(&mut self, by: &By<'_>, part: &Stored<'_>) -> Result<Option<Open>, Error> {
        let Some((mut cut, data)) = self.rest.next() else { return Ok(None) };
        let head = &part.head;
        let [one, two] = head.now.lists(head.held, &cut.slice);
        let place = |own| by.place(own);
        cut.lists = [others(&one, head.held, place)?, others(&two, head.held, place)?];
        Ok(Some(Open { cut, data, going: None }))
    }

    /// Reads on in a slice.
    fn slice(&mut self, by: &By<'_>, part: &Stored<'_>, mut open: Open) -> Result<Went, Error> {
        let shape = by.frame.shape;
        let head = &part.head;
        let cut = &open.cut;
        let plane = if shape.is_apart { usize::from(cut.slice.plane) } else { 0 };
        let beside = cut.lists[1].first().filter(|_| cut.slice.kind == Kind::Two);
        let motion = match beside {
            Some(own) if own.place == ITSELF => {
                if self.before.is_none() {
                    self.before = Some(copy(&self.reads)?);
                }
                self.before.as_ref().map(|own| (own, true))
            }
            Some(own) => {
                let Some((_, frame)) = by.uses.get(usize::from(own.place)) else {
                    return Err(MISSING);
                };
                let Some(motion) = frame.motion.get() else {
                    self.open = Some(open);
                    // (All of it is wanted: so it is no matter which row that is.)
                    return Ok(Went::Waits(0));
                };
                Some((motion, frame.way == Way::Fields))
            }
            None => None,
        };
        let parameters = part.parameter(cut.parameters).ok_or(MISSING)?;
        let mut is_sound = false;
        if let Some(read) = self.reads.get_mut(plane) {
            let mut set = setting(cut, parameters, head, (&shape, self.number));
            set.beside = motion.and_then(|(motion, is_apart)| {
                Some(Beside { motion: motion.get(plane)?, is_apart })
            });
            // (They are the same for all slices of a picture, §7.4.3: made for each, they could take most of the time.)
            let map = match &mut self.map {
                Some(own) => own,
                none => none.insert(Map {
                    grown: cut.slice.growth,
                    all: groups(&parameters.groups, head.sequence, &cut.slice)?,
                }),
            };
            if map.grown == cut.slice.growth {
                let from = (&open.data[..], &mut open.going);
                match some(from, (&set, map.all.as_deref()), read)? {
                    More::Going => {
                        self.open = Some(open);
                        return Ok(Went::On);
                    }
                    More::Ended => is_sound = true,
                    More::Damaged => {}
                }
            }
        }
        self.is_whole &= is_sound;
        self.number = self.number.saturating_add(1);
        if let Some(Some(own)) = self.parts.get_mut(self.which) {
            own.cuts.push(open.cut);
        }
        Ok(Went::On)
    }

    /// What was read of the frame.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub(crate) fn end(self, by: &By<'_>) -> Result<Told, Error> {
        let Self { mut reads, mut parts, borders, lines, .. } = self;
        let (shape, way) = (by.frame.shape, by.frame.way);
        let mut is_whole = self.is_whole && lines == 3;
        let mut all = [None, None];
        for ((to, own), part) in all.iter_mut().zip(&mut parts).zip(&by.parts) {
            let (Some(own), Some(part)) = (own.take(), part) else { continue };
            let layout = layout(&shape, &part.head);
            for read in reads.iter().take(shape.apart()) {
                is_whole &= rows::is_all(read, layout, own.first);
            }
            *to = Some(Made::new(own, part)?);
        }
        let motion = reads.each_mut().map(|own| std::mem::take(&mut own.motion));
        let _it_is_empty = by.frame.motion.set(motion);
        let borders = Borders::new(&shape, way, borders)?;
        Ok(Told { reads, parts: all, borders, is_whole })
    }
}

/// How it went with a slice.
enum More {
    Going,
    Ended,
    Damaged,
}

/// Reads on in a slice, whose data this is.
fn some(
    (data, going): (&[u8], &mut Option<Kept>),
    (set, map): (&Setting<'_>, Option<&[u8]>),
    to: &mut Read,
) -> Result<More, Error> {
    let lacks = (0..set.slice.kind.lists())
        .any(|list| set.lists.get(list).is_none_or(|own| own.is_empty()));
    if lacks {
        return Ok(More::Damaged);
    }
    let long = set.slice.long;
    let kept = going.take();
    let mut place = kept.as_ref().map_or_else(|| Place::first(set), |own| own.place);
    let from = &mut (to, &mut place);
    let own = if set.parameters.is_arithmetic {
        let data = data.get(long.div_ceil(8)..).unwrap_or_default();
        let codes = kept.and_then(|own| own.by_chance).map_or_else(
            || Cabac::new(data, &states(set.slice.table.into(), set.slice.quantizer.into())),
            |own| Cabac::again(data, &own),
        );
        row(codes, (set, map), from).map(|own| (own.map(Cabac::kept), None))
    } else {
        let codes = kept.and_then(|own| own.plain).map_or_else(
            || {
                let mut bits = Bits::new(data);
                bits.skip(u32::try_from(long).unwrap_or(u32::MAX));
                Plain::new(bits)
            },
            |own| Plain::again(data, own),
        );
        row(codes, (set, map), from).map(|own| (None, own.map(|own| own.kept())))
    };
    match own {
        Ok((None, None)) => Ok(More::Ended),
        Ok((by_chance, plain)) => {
            *going = Some(Kept { place, by_chance, plain });
            Ok(More::Going)
        }
        Err(Error::OutOfMemory) => Err(Error::OutOfMemory),
        Err(_) => Ok(More::Damaged),
    }
}

/// Reads as many macroblocks as a row has, or pairs of them.
fn row<C: Codes>(
    codes: C,
    of: (&Setting<'_>, Option<&[u8]>),
    (to, place): &mut (&mut Read, &mut Place),
) -> Result<Option<C>, Error> {
    let most = of.0.layout.across.max(1);
    read(codes, of, place, most, to, &mut |_, _, _| {})
}

fn copy(reads: &[Read; 3]) -> Result<Motions, Error> {
    let mut motion = Motions::default();
    for (to, from) in motion.iter_mut().zip(reads) {
        to.try_reserve_exact(from.motion.len()).map_err(|_e| Error::OutOfMemory)?;
        to.extend_from_slice(&from.motion);
    }
    Ok(motion)
}

/// So many of one value, in memory that may have been used before: to have new memory for each frame takes as long as a good part of
/// the decoding.
fn renew<T: Clone>(own: &mut Vec<T>, count: usize, one: T) -> Result<(), Error> {
    own.clear();
    own.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    own.resize(count, one);
    Ok(())
}

/// A slice that was read, and what its samples are made by.
pub(crate) struct One {
    pub(crate) cut: Cut,
    pub(crate) way: edges::Way,
    /// Which of [`Made::scales`] it has.
    scales: usize,
}

/// A frame that was read, or a field of it.
pub(crate) struct Made {
    pub(crate) all: Vec<One>,
    /// Parameters differ by slice, but most do not: each has its scales once.
    scales: Vec<(usize, Scales)>,
    /// The number of its first slice.
    pub(crate) first: u32,
}

impl Made {
    fn new(own: Part, part: &Stored<'_>) -> Result<Self, Error> {
        let mut scales: Vec<(usize, Scales)> = Vec::new();
        let mut all = Vec::new();
        all.try_reserve_exact(own.cuts.len()).map_err(|_e| Error::OutOfMemory)?;
        for cut in own.cuts {
            let parameters = part.parameter(cut.parameters).ok_or(MISSING)?;
            let known = scales.iter().rposition(|own| own.0 == cut.parameters);
            let which = known.unwrap_or(scales.len());
            if known.is_none() {
                scales.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                scales.push((cut.parameters, Scales::new(&parameters.weights)));
            }
            let slice = &cut.slice;
            let way = edges::Way {
                smoothing: slice.smoothing,
                offsets: parameters.offsets,
                is_switching: matches!(slice.kind, Kind::SwitchOne | Kind::SwitchOwn),
                plane: slice.plane,
            };
            all.push(One { cut, way, scales: which });
        }
        Ok(Self { all, scales, first: own.first })
    }

    /// A slice by its number.
    pub(crate) fn slice(&self, number: u32) -> Option<(&One, &Scales)> {
        let which = usize::try_from(number.checked_sub(self.first)?).ok()?;
        let own = self.all.get(which)?;
        Some((own, &self.scales.get(own.scales)?.1))
    }
}

/// What was read of a frame: all but its samples, which are made of this.
pub(crate) struct Told {
    pub(crate) reads: [Read; 3],
    /// The frame, or each field.
    parts: [Option<Made>; 2],
    borders: Borders,
    /// All of it was there and valid.
    pub(crate) is_whole: bool,
}

impl Told {
    /// How many rows there are to make: those of the first field come before those of the second.
    pub(crate) fn rows(&self) -> u32 {
        u32::try_from(self.borders.rows).unwrap_or(0)
    }

    /// Makes a row. (Rows are begun in their order: so whatever this one waits for is done, or some thread is at it.)
    ///
    /// # Errors
    /// [`Error::OutOfMemory`]. The row is written all the same, so that no one waits for it; but nothing is in it.
    pub(crate) fn make(&self, by: &By<'_>, row: u32, makers: &mut Makers) -> Result<(), Error> {
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        let shape = by.frame.shape;
        let own = if by.frame.way == Way::Fields {
            split(row, shape.down.wrapping_div(2))
        } else {
            (row, 0)
        };
        let which = own.1;
        let first = by.first();
        let part = by.parts.get(which).and_then(Option::as_ref);
        let made = self.parts.get(which).and_then(Option::as_ref);
        // (A second field that is not there is as the first.)
        let part = part.filter(|own| which == 0 || own.head.now.lines == first.other());
        let whole = part.zip(made).map(|(part, made)| Whole {
            shape,
            layout: layout(&shape, &part.head),
            head: part.head,
            parameters: part.parameters,
            by,
            told: self,
            made,
            is_second: which > 0,
        });
        rows::make((by.frame, first), whole.as_ref(), (row, own.0), (&self.borders, makers))
    }

    /// Its memory, once it is made.
    pub(crate) fn spare(self) -> Spare {
        Spare { reads: self.reads, borders: Some(self.borders) }
    }
}
