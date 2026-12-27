//! One picture from its slices, of itself or of others.

use crate::bits::{Bits, plain};
use crate::cabac::Cabac;
use crate::frame::{Frame, Olds, Planes, Shape};
use crate::grid::{Map, Square};
use crate::make::{Frames, Lists, Whole};
use crate::run::Listed;
use crate::sets::{Sequence, Settings};
use crate::slice::{self, Between, kind};
use crate::tree::{self, Carried};
use crate::vectors::Made;
use crate::works::Works;
use crate::{Error, rows};
use std::sync::atomic::AtomicBool;

/// Other pictures, by what is said of all.
pub(crate) struct Others<'a> {
    pub(crate) listed: &'a Listed,
    pub(crate) order: i32,
    /// The vectors of one, by its number, and what shape it has.
    pub(crate) old: &'a dyn Fn(usize) -> Option<(Shape, &'a Olds)>,
}

/// Where it is told what a picture is, for others that are read at the same time; and by whom it can be stopped.
#[derive(Clone, Copy)]
pub(crate) struct Ways<'a> {
    pub(crate) old: &'a Olds,
    pub(crate) stop: &'a AtomicBool,
}

/// What was read of a picture; or memory for that.
#[derive(Default)]
pub(crate) struct Read {
    map: Option<Map>,
    works: Works,
    lists: Vec<Lists>,
}

/// A picture that is being read.
pub(crate) struct Making<'a> {
    sequence: &'a Sequence,
    settings: &'a Settings,
    /// The number of these.
    number: usize,
    others: Option<Others<'a>>,
    map: Map,
    works: Works,
    lists: Vec<Lists>,
    carried: Carried,
    between: Between,
    some: bool,
    /// What was wrong first.
    wrong: Option<Error>,
    ways: Ways<'a>,
}

/// All that was read of a picture, from which its samples are made.
pub(crate) struct Told {
    pub(crate) shape: Shape,
    map: Map,
    works: Works,
    lists: Vec<Lists>,
    /// All of it was there.
    pub(crate) is_whole: bool,
}

impl<'a> Making<'a> {
    pub(crate) fn new(
        (sequence, settings, number): (&'a Sequence, &'a Settings, usize),
        others: Option<Others<'a>>,
        Read { map, mut works, mut lists }: Read,
        ways: Ways<'a>,
    ) -> Result<Self, Error> {
        works.clear();
        lists.clear();
        Ok(Self {
            sequence,
            settings,
            number,
            others,
            map: Map::new(sequence, settings, map)?,
            works,
            lists,
            carried: Carried::default(),
            between: Between::default(),
            some: false,
            wrong: None,
            ways,
        })
    }

    /// Reads one unit more: whether there may be more of this picture. What is wrong with a slice is kept, and those after it are read all the same.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`], and [`Error::Stopped`].
    pub(crate) fn unit(&mut self, unit: u8, data: &[u8]) -> Result<bool, Error> {
        if unit >= kind::NO_SLICE {
            return Ok(true);
        }
        match self.slice(unit, data) {
            Ok(more) => Ok(more),
            Err(own @ (Error::OutOfMemory | Error::Stopped)) => Err(own),
            Err(why) => {
                // (Those that depend on it have nothing to go on from.)
                self.carried = Carried::default();
                self.wrong = self.wrong.or(Some(why));
                Ok(true)
            }
        }
    }

    fn slice(&mut self, unit: u8, data: &[u8]) -> Result<bool, Error> {
        let data = plain(data)?;
        let mut bits = Bits::new(&data);
        let (first, number) = slice::begin(&mut bits, unit)?;
        // (What begins now is another picture.)
        if first && (self.some || self.wrong.is_some()) {
            return Ok(false);
        }
        if number != self.number {
            return Err(Error::Corrupt("a slice with other settings"));
        }
        let sets = (self.sequence, self.settings);
        let (from, dependent, mut own) = slice::read(
            &mut bits,
            (unit, first),
            (sets.0, sets.1, self.map.grid.count()),
            self.carried.slice,
            &mut self.between,
        )?;
        let mut made = None;
        if self.between.lists > 0 {
            let others = self.others.as_ref();
            let others = others.ok_or(Error::Unsupported("pictures made of others"))?;
            let lists = others.listed.lists(&self.between);
            if !dependent {
                own.lists = self
                    .map
                    .begin_lists(lists.map(|own| own.map(|own| (own.order, own.is_long))))?;
            }
            let old = self.between.old.and_then(|(list, which)| {
                let (shape, old) = (others.old)(lists.get(list)?.get(which)?.number?)?;
                // (One that is another way is none that it can be made of.)
                shape.is_like(&Shape::of(sets.0)).then_some(old)
            });
            if !dependent {
                self.lists.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                self.lists.push(Lists {
                    numbers: lists.map(|own| own.map(|own| own.number)),
                    weights: self.between.weights.clone(),
                });
            }
            let size = sets.0.size;
            made = Some(Made { own: &self.between, lists, old, order: others.order, size });
        }
        self.carried.slice = Some(own);
        self.some = true;
        let rest = data.get(bits.next_byte()..).unwrap_or_default();
        tree::slice(
            sets,
            (own, from, dependent, made.as_ref()),
            Cabac::new(rest),
            (&mut self.map, &mut self.works),
            (&mut self.carried, self.ways.old, self.ways.stop),
        )?;
        Ok(true)
    }

    /// What was read of the picture.
    ///
    /// # Errors
    /// What was wrong, if there is no slice of it; and [`Error::OutOfMemory`].
    pub(crate) fn end(self) -> Result<Told, Error> {
        if !self.some {
            return Err(self.wrong.unwrap_or(Error::Truncated));
        }
        let is_whole = self.wrong.is_none() && self.map.squares.iter().all(Square::is_there);
        let shape = Shape::of(self.sequence);
        self.ways.old.end(Some(&self.map))?;
        let Self { map, works, lists, .. } = self;
        Ok(Told { shape, map, works, lists, is_whole })
    }
}

/// What the samples of a picture are made with.
pub(crate) struct With<'a, 'b> {
    pub(crate) sets: (&'a Sequence, &'a Settings),
    /// Another picture, by its number.
    pub(crate) get: &'b dyn Fn(usize) -> Option<&'a Frame>,
    /// One that is in the place of what is missing.
    pub(crate) spare: Option<&'a Frame>,
    pub(crate) threads: usize,
    pub(crate) stop: &'a AtomicBool,
}

/// Memory for pictures to come.
#[derive(Default)]
pub(crate) struct Spare {
    pub(crate) frame: Option<Frame>,
    pub(crate) reads: Vec<Read>,
}

/// Makes a picture from what was read of it.
///
/// # Errors
/// [`Error::OutOfMemory`], and [`Error::Stopped`].
pub(crate) fn make(
    (told, old): (Told, Olds),
    with: &With<'_, '_>,
    room: &mut Spare,
) -> Result<Frame, Error> {
    let Told { shape, map, works, lists, is_whole } = told;
    // (One that is another way is none that it can be made of.)
    let like = |own: &&Frame| own.shape.is_like(&shape);
    let spare = with.spare.filter(like);
    let mut frames: Vec<Frames<'_>> = Vec::new();
    frames.try_reserve_exact(lists.len()).map_err(|_e| Error::OutOfMemory)?;
    for own in &lists {
        // (In the place of one that is missing there is another: it is more like what was meant than grey is.)
        frames.push(own.numbers.map(|own| own.map(|own| (with.get)(own?).filter(like).or(spare))));
    }
    let whole = Whole {
        shape,
        sequence: with.sets.0,
        settings: with.sets.1,
        map: &map,
        works: &works,
        lists: &lists,
        frames: &frames,
        is_all: is_whole,
        spare,
        stop: with.stop,
    };
    // (All samples are written, whatever is missing: nothing of what was in that memory is left.)
    let frame = room.frame.take().filter(|own| own.shape == shape);
    let mut planes = match frame {
        Some(own) => own.planes,
        None => Planes::new(&shape)?,
    };
    match &mut planes {
        Planes::Narrow(own) => rows::make(own, &whole, with.threads)?,
        Planes::Wide(own) => rows::make(own, &whole, with.threads)?,
    }
    drop(frames);
    if room.reads.try_reserve(1).is_ok() {
        room.reads.push(Read { map: Some(map), works, lists });
    }
    Ok(Frame { shape, planes, old, is_whole })
}
