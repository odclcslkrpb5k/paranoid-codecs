//! Makes frames from their slices, in two steps. First all is read but samples ([`told`]): for that no other frame has to be made, only the
//! motion of some has to be read, so that many can be read at once. Then samples are made ([`made`]), of those of other frames.

use crate::Error;
use crate::between::Blend;
use crate::bits::{Bits, Units, plain};
use crate::cabac::Cabac;
use crate::codes::Plain;
use crate::direct::Beside;
use crate::edges::{Smooth, Way};
use crate::frame::{Frame, Planes, Sample, Shape, Three};
use crate::grid::{Block, Layout, Motion};
use crate::groups::groups;
use crate::header::{FIRST_SLICE, Kind, Lines, PART, SLICE, Slice};
use crate::make::Source;
use crate::order::{Choice, Held, List, Now};
use crate::rows::{self, is_all};
use crate::sets::{Parameters, Sequence};
use crate::slice::{Other, Read, Setting, read};
use crate::tables::states;
use crate::transform::Scales;
use std::sync::atomic::{AtomicBool, Ordering};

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
pub(crate) struct Stored<'a, M> {
    pub(crate) head: Head<'a>,
    pub(crate) data: &'a [u8],
    /// Where its first slice begins, and how units are told apart.
    pub(crate) at: usize,
    pub(crate) long: usize,
    /// Parameters by the number that slices have for them: which of all there are, and what they say.
    pub(crate) parameters: M,
}

pub(crate) trait Meant<'a>: Fn(u8) -> Option<(usize, &'a Parameters)> {}
impl<'a, M: Fn(u8) -> Option<(usize, &'a Parameters)>> Meant<'a> for M {}

/// A slice, without what is in it.
#[derive(Debug)]
pub(crate) struct Cut {
    pub(crate) slice: Slice,
    /// Which parameters it has.
    pub(crate) parameters: usize,
    /// The pictures it chooses from.
    lists: [Vec<Other>; 2],
    /// Where its unit lies in the sample.
    pub(crate) at: std::ops::Range<usize>,
}

/// What was read of a frame: all but its samples.
#[derive(Debug)]
pub(crate) struct Told {
    pub(crate) shape: Shape,
    /// One, or for planes that are stored apart one each.
    reads: [Read; 3],
    /// The slices of the frame, or of each field.
    cuts: [Vec<Cut>; 2],
    /// Its two fields are pictures of their own.
    is_apart: bool,
    /// All of it was there and valid.
    is_whole: bool,
}

impl Told {
    pub(crate) fn past(&self) -> Past<'_> {
        Past { motion: self.reads.each_ref().map(|own| &own.motion[..]), is_apart: self.is_apart }
    }
}

/// What is needed of another frame to read one.
#[derive(Clone, Copy)]
pub(crate) struct Past<'a> {
    pub(crate) motion: [&'a [Motion]; 3],
    pub(crate) is_apart: bool,
}

/// What came of a frame.
#[derive(Debug)]
pub(crate) struct Whole {
    pub(crate) frame: Frame,
    /// All of it was there and valid.
    pub(crate) is_whole: bool,
}

/// How frames are had that others are made of.
#[derive(Clone, Copy)]
pub(crate) struct Others<'a, 'b> {
    /// The number of the frame that is read.
    pub(crate) number: usize,
    /// The shape of one that it is made of by its headers: it is there, or will be by then. (Of any other it is not said whether it is
    /// there: what comes of a damaged picture would hang on which ones happen to be held.)
    pub(crate) shape: &'b dyn Fn(usize) -> Option<Shape>,
    /// Its motion, once it is read: this may have to wait for it.
    pub(crate) past: &'b dyn Fn(usize) -> Option<Past<'a>>,
    pub(crate) stop: &'b AtomicBool,
}

pub(crate) type Cuts = Vec<(Cut, Vec<u8>)>;

/// The slices of a picture, with their data: up to one that is of another.
pub(crate) fn cuts<'a, M: Meant<'a>>(
    of: &Stored<'a, M>,
    most: usize,
) -> Result<(Cuts, bool), Error> {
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
        let parameters = Slice::whose(&data).ok().and_then(&of.parameters);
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

/// Those that a slice chooses from. One that is not there is replaced by another that is.
pub(crate) fn others(
    list: &List,
    held: &[Held],
    is_there: impl Fn(usize) -> bool,
) -> Result<Vec<Other>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(list.iter().count()).map_err(|_e| Error::OutOfMemory)?;
    let find = |own: Choice| {
        let frame = own.frame.filter(|own| is_there(*own))?;
        let order = held.iter().find(|own| own.frame == Some(frame)).map(|own| own.order);
        let order = order.unwrap_or_default();
        Some(Other { frame, lines: own.lines, is_long: own.is_long, order })
    };
    let spare = list.iter().flatten().find_map(find);
    for own in list.iter() {
        let Some(own) = own.and_then(find).or(spare) else { break };
        all.push(own);
    }
    Ok(all)
}

/// Kinds of planes by their samples.
trait Kept: Smooth + Blend {
    fn of(planes: &Planes) -> Option<&Three<Self>>;
    fn of_mut(planes: &mut Planes) -> Option<&mut Three<Self>>;
}

impl Kept for u8 {
    fn of(planes: &Planes) -> Option<&Three<Self>> {
        match planes {
            Planes::Narrow(own) => Some(own),
            Planes::Wide(_) => None,
        }
    }
    fn of_mut(planes: &mut Planes) -> Option<&mut Three<Self>> {
        match planes {
            Planes::Narrow(own) => Some(own),
            Planes::Wide(_) => None,
        }
    }
}

impl Kept for u16 {
    fn of(planes: &Planes) -> Option<&Three<Self>> {
        match planes {
            Planes::Wide(own) => Some(own),
            Planes::Narrow(_) => None,
        }
    }
    fn of_mut(planes: &mut Planes) -> Option<&mut Three<Self>> {
        match planes {
            Planes::Wide(own) => Some(own),
            Planes::Narrow(_) => None,
        }
    }
}

fn layout(shape: &Shape, head: &Head<'_>) -> Layout {
    let lines = head.now.lines;
    let is_mixed = head.sequence.is_mixed && lines == Lines::All;
    Layout { across: shape.across, down: shape.down, lines, is_mixed }
}

/// What a slice goes by, once it is known what that is.
fn setting<'a>(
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

/// Reads a frame: itself, or its fields in their order.
pub(crate) fn told<'a, M: Meant<'a>>(
    parts: &[Option<Stored<'a, M>>; 2],
    of: Others<'_, '_>,
    spare: Read,
) -> Result<Told, Error> {
    let missing = Error::Corrupt("a frame that is not there");
    let first = parts[0].as_ref().ok_or(missing)?;
    let shape = Shape::of(first.head.sequence);
    let blocks = shape.across.saturating_mul(shape.down);
    let planes: usize = if shape.is_apart { 3 } else { 1 };
    let mut reads = [spare, Read::default(), Read::default()];
    for own in reads.iter_mut().take(planes) {
        renew(&mut own.blocks, blocks, Block::EMPTY)?;
        renew(&mut own.motion, blocks, Motion::NONE)?;
        renew(&mut own.steps, blocks, [[[0; 2]; 16]; 2])?;
        own.coefficients.clear();
    }
    let is_apart = first.head.now.lines != Lines::All;
    let cuts = [Vec::new(), Vec::new()];
    let mut own = Told { shape, reads, cuts, is_apart, is_whole: true };
    let mut lines = 0;
    let mut number = 0;
    for (which, part) in parts.iter().enumerate() {
        let Some(part) = part else { continue };
        lines |= part.head.now.lines.mask();
        if Shape::of(part.head.sequence) != shape {
            own.is_whole = false;
            continue;
        }
        own.part((which, part), of, &mut number)?;
    }
    own.is_whole &= lines == 3;
    Ok(own)
}

impl Told {
    /// Reads the frame, or a field of it. `number` is that of the next slice.
    fn part<'a, M: Meant<'a>>(
        &mut self,
        (which, part): (usize, &Stored<'a, M>),
        of: Others<'_, '_>,
        number: &mut u32,
    ) -> Result<(), Error> {
        let shape = self.shape;
        let head = &part.head;
        let layout = layout(&shape, head);
        let planes: usize = if shape.is_apart { 3 } else { 1 };
        let (all, is_sound) = cuts(part, layout.count().saturating_mul(planes))?;
        self.is_whole &= is_sound && !all.is_empty();
        // The second field may be made of the first, which is of the same frame.
        let mut before: Option<[Vec<Motion>; 3]> = None;
        let mut map: Option<Map> = None;
        let Some(to) = self.cuts.get_mut(which) else { return Ok(()) };
        to.try_reserve_exact(all.len()).map_err(|_e| Error::OutOfMemory)?;
        for (mut cut, data) in all {
            if of.stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let is_there = |own: usize| own == of.number || (of.shape)(own) == Some(shape);
            let [one, two] = head.now.lists(head.held, &cut.slice);
            cut.lists = [others(&one, head.held, is_there)?, others(&two, head.held, is_there)?];
            let plane = if shape.is_apart { usize::from(cut.slice.plane) } else { 0 };
            let beside = cut.lists[1].first().filter(|_| cut.slice.kind == Kind::Two);
            let motion = match beside {
                Some(own) if own.frame == of.number => {
                    if before.is_none() {
                        before = Some(copy(&self.reads)?);
                    }
                    let motion = before.as_ref().map(|own| own.each_ref().map(|own| &own[..]));
                    motion.map(|motion| Past { motion, is_apart: true })
                }
                Some(own) => (of.past)(own.frame),
                None => None,
            };
            let parameters = Slice::whose(&data).ok().and_then(&part.parameters);
            let read = self.reads.get_mut(plane);
            if let (Some((_, parameters)), Some(read)) = (parameters, read) {
                let mut set = setting(&cut, parameters, head, (&shape, *number));
                set.beside = motion.and_then(|own| {
                    Some(Beside { motion: own.motion.get(plane)?, is_apart: own.is_apart })
                });
                // (They are the same for all slices of a picture, §7.4.3: made for each, they could take most of the time.)
                let map = match &mut map {
                    Some(own) => own,
                    none => none.insert(Map {
                        grown: cut.slice.growth,
                        all: groups(&parameters.groups, head.sequence, &cut.slice)?,
                    }),
                };
                let is_same = map.grown == cut.slice.growth;
                self.is_whole &= is_same && read_one(read, &data, &set, map.all.as_deref())?;
            }
            *number = number.saturating_add(1);
            to.push(cut);
        }
        Ok(())
    }
}

fn copy(reads: &[Read; 3]) -> Result<[Vec<Motion>; 3], Error> {
    let mut motion = [Vec::new(), Vec::new(), Vec::new()];
    for (to, from) in motion.iter_mut().zip(reads) {
        to.try_reserve_exact(from.motion.len()).map_err(|_e| Error::OutOfMemory)?;
        to.extend_from_slice(&from.motion);
    }
    Ok(motion)
}

/// The group of each macroblock, and how far they had grown.
struct Map {
    grown: u32,
    all: Option<Vec<u8>>,
}

/// Reads a slice: whether it was sound.
fn read_one(
    to: &mut Read,
    data: &[u8],
    set: &Setting<'_>,
    map: Option<&[u8]>,
) -> Result<bool, Error> {
    let lacks = (0..set.slice.kind.lists())
        .any(|list| set.lists.get(list).is_none_or(|own| own.is_empty()));
    if lacks {
        return Ok(false);
    }
    let (slice, parameters) = (set.slice, set.parameters);
    let own = if parameters.is_arithmetic {
        let from = slice.long.div_ceil(8);
        let states = states(slice.table.into(), slice.quantizer.into());
        read(
            Cabac::new(data.get(from..).unwrap_or_default(), &states),
            set,
            map,
            to,
            &mut |_, _, _| {},
        )
    } else {
        let mut bits = Bits::new(data);
        bits.skip(u32::try_from(slice.long).unwrap_or(u32::MAX));
        read(Plain::new(bits), set, map, to, &mut |_, _, _| {})
    };
    match own {
        Ok(()) => Ok(true),
        Err(Error::OutOfMemory) => Err(Error::OutOfMemory),
        Err(_) => Ok(false),
    }
}

/// So many of one value, in memory that may have been used before: to have new memory for each frame takes as long as a good part of
/// the decoding.
fn renew<T: Clone>(own: &mut Vec<T>, count: usize, one: T) -> Result<(), Error> {
    own.clear();
    own.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    own.resize(count, one);
    Ok(())
}

/// Memory of frames that are of no use any more.
#[derive(Debug, Default)]
pub(crate) struct Spare {
    pub(crate) frame: Option<Frame>,
    pub(crate) reads: Vec<Read>,
}

/// What a frame is made with.
#[derive(Clone, Copy)]
pub(crate) struct Tools<'a> {
    pub(crate) number: usize,
    /// The frames that it is made of, by their numbers.
    pub(crate) get: &'a dyn Fn(usize) -> Option<&'a Frame>,
    /// Parameters, by which they are of all.
    pub(crate) parameters: &'a dyn Fn(usize) -> Option<&'a Parameters>,
    pub(crate) threads: usize,
    pub(crate) stop: &'a AtomicBool,
}

/// Makes the samples of a frame that was read.
pub(crate) fn made(
    told: Told,
    parts: &[Option<Head<'_>>; 2],
    tools: Tools<'_>,
    spare: &mut Spare,
) -> Result<Whole, Error> {
    let shape = told.shape;
    // (All its samples are written, whatever is missing.)
    let mut frame = match spare.frame.take().filter(|own| own.shape == shape) {
        Some(own) => own,
        None => Frame { shape, planes: Planes::new(&shape)?, ..Frame::default() },
    };
    frame.is_apart = told.is_apart;
    let mut first = 0;
    let mut lines = 0;
    let mut is_whole = told.is_whole;
    for (cuts, head) in told.cuts.iter().zip(parts) {
        let Some(head) = head else { continue };
        lines |= head.now.lines.mask();
        let of = (&told, &cuts[..], first);
        is_whole &= if shape.is_wide() {
            part::<u16>(&mut frame, of, head, tools)?
        } else {
            part::<u8>(&mut frame, of, head, tools)?
        };
        first = first.saturating_add(u32::try_from(cuts.len()).unwrap_or(u32::MAX));
    }
    if lines != 3 {
        match &mut frame.planes {
            Planes::Narrow(own) => double(own, &shape, lines == 2),
            Planes::Wide(own) => double(own, &shape, lines == 2),
        }
    }
    let mut reads = told.reads;
    for (own, read) in frame.motion.iter_mut().zip(&mut reads) {
        std::mem::swap(own, &mut read.motion);
    }
    let [read, ..] = reads;
    if spare.reads.try_reserve(1).is_ok() {
        spare.reads.push(read);
    }
    Ok(Whole { frame, is_whole })
}

/// Where one field is missing, its lines are those of the other.
fn double<T: Sample>(planes: &mut Three<T>, shape: &Shape, is_lower: bool) {
    for (plane, own) in planes.iter_mut().enumerate() {
        let line = shape.plane(plane).0.max(1);
        for pair in own.chunks_mut(line.saturating_mul(2).max(2)) {
            let Some((upper, lower)) = pair.split_at_mut_checked(line) else { return };
            let (to, from) = if is_lower { (upper, lower) } else { (lower, upper) };
            for (to, from) in to.iter_mut().zip(&*from) {
                *to = *from;
            }
        }
    }
}

/// Makes the frame, or a field of it: whether all of it was there. `first` is the number of its first slice.
fn part<T: Kept>(
    frame: &mut Frame,
    (told, cuts, first): (&Told, &[Cut], u32),
    head: &Head<'_>,
    tools: Tools<'_>,
) -> Result<bool, Error> {
    let shape = told.shape;
    // The second field may be made of the first, which is in the frame that is made.
    let uses_own = cuts.iter().flat_map(|own| &own.lists).flatten();
    let is_own = uses_own.into_iter().any(|own| own.frame == tools.number);
    let mut before = if is_own { T::of(&frame.planes).map(clone).transpose()? } else { None };
    if let Some(own) = &mut before {
        // (The lines of this field are of some other frame still, and what is missing must not be taken from there.)
        double(own, &shape, head.now.lines == Lines::Upper);
    }
    let find = |number: usize| {
        if number == tools.number {
            return before.as_ref();
        }
        let own = (tools.get)(number).filter(|own| own.shape == shape);
        own.and_then(|own| T::of(&own.planes))
    };
    // Parameters differ by slice, but most do not: each has its scales once.
    let mut scales: Vec<(usize, Scales)> = Vec::new();
    for cut in cuts {
        if !scales.iter().any(|own| own.0 == cut.parameters) {
            let Some(own) = (tools.parameters)(cut.parameters) else { return Ok(false) };
            scales.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            scales.push((cut.parameters, Scales::new(&own.weights)));
        }
    }
    let mut sets: Vec<Setting<'_>> = Vec::new();
    sets.try_reserve_exact(cuts.len()).map_err(|_e| Error::OutOfMemory)?;
    for (cut, number) in cuts.iter().zip(first..) {
        let Some(own) = (tools.parameters)(cut.parameters) else { return Ok(false) };
        sets.push(setting(cut, own, head, (&shape, number)));
    }
    let mut sources: Vec<Source<'_, T>> = Vec::new();
    let mut ways: Vec<Way> = Vec::new();
    sources.try_reserve_exact(sets.len()).map_err(|_e| Error::OutOfMemory)?;
    ways.try_reserve_exact(sets.len()).map_err(|_e| Error::OutOfMemory)?;
    for (set, cut) in sets.iter().zip(cuts) {
        let own = scales.iter().find(|own| own.0 == cut.parameters);
        let Some((_, scales)) = own else { return Ok(false) };
        let mut planes = [Vec::new(), Vec::new()];
        for (to, list) in planes.iter_mut().zip(&cut.lists) {
            to.try_reserve_exact(list.len()).map_err(|_e| Error::OutOfMemory)?;
            to.extend(list.iter().map(|own| find(own.frame)));
        }
        sources.push(Source { set, scales, planes });
        ways.push(Way {
            smoothing: set.slice.smoothing,
            offsets: set.parameters.offsets,
            is_switching: matches!(set.slice.kind, Kind::SwitchOne | Kind::SwitchOwn),
            plane: set.slice.plane,
        });
    }
    // What is missing is as it was in one that this is made of, if there is one.
    let spare = sources.iter().flat_map(|own| &own.planes).flatten().flatten().next().copied();
    let Some(planes) = T::of_mut(&mut frame.planes) else { return Ok(false) };
    let layout = layout(&shape, head);
    let count: usize = if shape.is_apart { 3 } else { 1 };
    let mut is_whole = true;
    for (plane, read) in told.reads.iter().enumerate().take(count) {
        let own = rows::Whole {
            shape,
            layout,
            read,
            sources: &sources,
            ways: &ways,
            first,
            spare,
            only: shape.is_apart.then_some(plane),
            stop: tools.stop,
        };
        rows::make(planes, &own, tools.threads)?;
        is_whole &= is_all(read, layout, first);
    }
    Ok(is_whole)
}

fn clone<T: Sample>(own: &Three<T>) -> Result<Three<T>, Error> {
    let one = |own: &Vec<T>| -> Result<Vec<T>, Error> {
        let mut to = Vec::new();
        to.try_reserve_exact(own.len()).map_err(|_e| Error::OutOfMemory)?;
        to.extend_from_slice(own);
        Ok(to)
    };
    Ok([one(&own[0])?, one(&own[1])?, one(&own[2])?])
}
