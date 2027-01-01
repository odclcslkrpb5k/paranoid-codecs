//! One picture from its slices, of itself or of others.

use crate::bits::{Bits, plain};
use crate::cabac::Cabac;
use crate::frame::{Frame, Olds, Shape};
use crate::grid::{Map, Square};
use crate::make::{Frames, Lists, Whole};
use crate::rows::{self, Borders, Makers};
use crate::run::{Listed, Other, Units};
use crate::sets::{Sequence, Settings};
use crate::slice::{self, Between, MOST, kind};
use crate::tree::{self, Carried, Slicing};
use crate::vectors::Made;
use crate::wave::{self, Piece};
use crate::works::Works;
use crate::{Error, many, open, size};
use paranoid_reel::crew::{Went, shared};
use std::sync::Arc;

/// Pictures that one is made of, by their numbers.
pub(crate) type Uses = [(usize, Arc<Frame>)];

/// Other pictures, by what is said of all.
pub(crate) struct Others<'a> {
    pub(crate) listed: &'a Listed,
    pub(crate) order: i32,
    pub(crate) uses: &'a Uses,
}

/// By what a picture is read.
pub(crate) struct By<'a> {
    pub(crate) sequence: &'a Sequence,
    pub(crate) settings: &'a Settings,
    /// The number of these.
    pub(crate) number: usize,
    pub(crate) others: Option<Others<'a>>,
    /// Where it is told what it is made of, for others that are read at the same time.
    pub(crate) old: &'a Olds,
}

impl<'a> By<'a> {
    /// (Of one that a picture is not made of by its headers it is not said whether it is there: what comes of a damaged picture would hang on
    /// which ones happen to be held.)
    fn get(&self, number: usize) -> Option<&'a Arc<Frame>> {
        let uses = self.others.as_ref()?.uses;
        uses.iter().find(|own| own.0 == number).map(|own| &own.1)
    }
}

/// Memory for a picture that is to be read.
#[derive(Default)]
pub(crate) struct Spare {
    map: Option<Map>,
    works: Works,
    lists: Vec<Lists>,
    frames: Vec<Frames>,
    borders: Option<Borders>,
    strips: Vec<wave::Spare>,
}

/// Rows are read apart if a slice has at least so many bytes for each of the largest squares: with fewer, threads would wait for each other about as long as they
/// read.
const DENSE: usize = 1;

/// A slice that is being read.
struct Open {
    /// What it holds after its header.
    data: Arc<Vec<u8>>,
    slicing: Slicing,
    lists: [[Other; MOST]; 2],
    /// The number of the picture that vectors are taken from.
    old: Option<usize>,
}

/// A picture that is being read. That can be left at any time, and be gone on with by another thread.
pub(crate) struct Reading {
    map: Map,
    works: Works,
    lists: Vec<Lists>,
    frames: Vec<Frames>,
    borders: Option<Borders>,
    carried: Carried,
    between: Between,
    open: Option<Open>,
    /// So many threads may read at once: if several, the rows of a slice may be read apart; and memory for them.
    threads: usize,
    pieces: Vec<Option<Piece>>,
    is_apart: bool,
    strips: Vec<wave::Spare>,
    some: bool,
    /// What was wrong first.
    wrong: Option<Error>,
}

/// All that was read of a picture, from which its samples are made.
pub(crate) struct Told {
    map: Map,
    works: Works,
    lists: Vec<Lists>,
    frames: Vec<Frames>,
    borders: Borders,
    strips: Vec<wave::Spare>,
    /// All of it was there.
    pub(crate) is_whole: bool,
}

impl Reading {
    pub(crate) fn new(by: &By<'_>, spare: Spare, threads: usize) -> Result<Self, Error> {
        let Spare { map, mut works, mut lists, mut frames, borders, strips } = spare;
        works.clear();
        lists.clear();
        frames.clear();
        Ok(Self {
            map: Map::new(by.sequence, by.settings, map)?,
            works,
            lists,
            frames,
            borders,
            carried: Carried::default(),
            between: Between::default(),
            open: None,
            threads,
            pieces: Vec::new(),
            is_apart: false,
            strips,
            some: false,
            wrong: None,
        })
    }

    /// Reads on, about a row of the largest squares, or until `is_over`. The picture's units are in `sample`, of which `at` bytes were taken.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub(crate) fn go_on(
        &mut self,
        by: &By<'_>,
        (sample, at, long): (&[u8], &mut usize, usize),
        is_over: &dyn Fn() -> bool,
    ) -> Result<Went, Error> {
        loop {
            if !self.pieces.is_empty() {
                if !self.is_apart {
                    self.is_apart = true;
                    let count = u32::try_from(self.pieces.len());
                    return count.map(Went::Apart).map_err(|_e| Error::OutOfMemory);
                }
                self.join(by)?;
            }
            if self.open.is_some() {
                let went = self.squares(by, is_over)?;
                if went != Went::Ended {
                    return Ok(went);
                }
            }
            if is_over() {
                return Ok(Went::On);
            }
            let mut units = Units { data: sample.get(*at..).unwrap_or_default(), long };
            let Some(unit) = units.next() else { return Ok(Went::Ended) };
            *at = sample.len().saturating_sub(units.data.len());
            let Some((kind, body)) = open(&unit) else { continue };
            if !self.unit(by, kind, body)? {
                return Ok(Went::Ended);
            }
        }
    }

    /// Reads all of one unit more: whether there may be more of this picture.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub(crate) fn whole_unit(&mut self, by: &By<'_>, kind: u8, data: &[u8]) -> Result<bool, Error> {
        let more = self.unit(by, kind, data)?;
        while self.open.is_some() {
            self.squares(by, &|| false)?;
        }
        Ok(more)
    }

    /// Begins with one unit more: whether there may be more of this picture. What is wrong with a slice is kept, and those after it are read
    /// all the same.
    fn unit(&mut self, by: &By<'_>, unit: u8, data: &[u8]) -> Result<bool, Error> {
        if unit >= kind::NO_SLICE {
            return Ok(true);
        }
        let own = self.slice(by, unit, data);
        self.keep(own, true)
    }

    /// Reads on in a slice.
    fn squares(&mut self, by: &By<'_>, is_over: &dyn Fn() -> bool) -> Result<Went, Error> {
        let Some(Open { data, slicing, lists, old }) = self.open.take() else {
            return Ok(Went::Ended);
        };
        let made = (self.between.lists > 0).then(|| Made {
            own: &self.between,
            lists,
            // (One that is another way is none that it can be made of.)
            old: old
                .and_then(|own| by.get(own))
                .filter(|own| own.shape.is_like(&Shape::of(by.sequence)))
                .map(|own| &own.old),
            order: by.others.as_ref().map_or(0, |own| own.order),
            size: by.sequence.size,
        });
        let own = tree::go_on(
            (by.sequence, by.settings),
            slicing,
            (&data, made.as_ref()),
            (&mut self.map, &mut self.works),
            (&mut self.carried, Some(by.old), is_over),
            None,
        );
        let own = own.map(|(went, slicing)| {
            self.open = slicing.map(|slicing| Open { data, slicing, lists, old });
            went
        });
        self.keep(own, Went::Ended)
    }

    /// Gets the rows of a slice ready to be read apart, if they can be, and if that is worth it.
    fn part(
        &mut self,
        by: &By<'_>,
        (unit, head): (&[u8], usize),
        plain: &[u8],
    ) -> Result<(), Error> {
        let Some(Open { data, slicing, .. }) = &self.open else { return Ok(()) };
        let (count, long, at) = self.between.marks.parts;
        let squares = size(self.map.grid.count());
        if self.threads < 2
            || !by.settings.rows_apart
            || by.settings.tiles.is_some()
            || self.between.lists > 0
            || self.carried.slice.is_none_or(|own| own.some_colour_steps)
            || count == 0
            || data.len() < squares.saturating_mul(DENSE)
        {
            return Ok(());
        }
        let starts = wave::starts((unit, plain, head), (count, long, at))?;
        let all = (&self.map, &self.carried);
        self.pieces = wave::pieces(all, slicing, (data, &starts), &mut self.strips)?;
        Ok(())
    }

    /// Reads all of one unit more, and rows that can be read apart a few squares at a time, whichever `below` says of so many: as threads may, whatever
    /// else they do. If it `is_lie`, one begins where another does. Whether there may be more of this picture; and, if there were such rows, whether all were taken.
    #[cfg(test)]
    pub(crate) fn in_turns(
        &mut self,
        by: &By<'_>,
        (kind, data): (u8, &[u8]),
        is_lie: bool,
        mut below: impl FnMut(usize) -> usize,
    ) -> Result<(bool, Option<bool>), Error> {
        let more = self.unit(by, kind, data)?;
        let mut apart = None;
        if !self.pieces.is_empty() {
            let count = self.pieces.len();
            if is_lie && count > 2 {
                let from = self.pieces[below(count.saturating_sub(1)).saturating_add(1)]
                    .as_ref()
                    .map(Piece::begins);
                let to = below(count.saturating_sub(1)).saturating_add(1);
                if let (Some(from), Some(to)) = (from, &mut self.pieces[to]) {
                    to.begin_as(&from);
                }
            }
            // (First each is left at once: so none waits for one that nobody is at.)
            for piece in self.pieces.iter_mut().flatten() {
                let _nothing = piece.go_on(by, &|| true)?;
            }
            let mut rows: Vec<&mut Piece> = self.pieces.iter_mut().flatten().collect();
            while !rows.is_empty() {
                let which = below(rows.len());
                let left = std::cell::Cell::new(below(8));
                let is_over = || left.replace(left.get().saturating_sub(1)) == 0;
                if rows[which].go_on(by, &is_over)? {
                    rows.remove(which);
                }
            }
            self.join(by)?;
            apart = Some(self.open.is_none());
        }
        while self.open.is_some() {
            self.squares(by, &|| false)?;
        }
        Ok((more, apart))
    }

    /// A row by its number: none while it is read.
    pub(crate) fn piece(&mut self, which: u32) -> Option<&mut Option<Piece>> {
        self.pieces.get_mut(size(which))
    }

    /// Puts together what was read apart.
    fn join(&mut self, by: &By<'_>) -> Result<(), Error> {
        self.is_apart = false;
        let pieces = std::mem::take(&mut self.pieces);
        let Some(Open { data, slicing, lists, old }) = self.open.take() else { return Ok(()) };
        let all = (&mut self.map, &mut self.works, &mut self.carried);
        let tell = |row: u32, map: &Map| by.old.tell(row, map);
        let slicing = wave::join(pieces, slicing, all, &mut self.strips, tell)?;
        self.open = slicing.map(|slicing| Open { data, slicing, lists, old });
        Ok(())
    }

    /// Notes what is wrong with a slice.
    fn keep<T>(&mut self, own: Result<T, Error>, other: T) -> Result<T, Error> {
        own.or_else(|why| {
            if why == Error::OutOfMemory {
                return Err(why);
            }
            // (Those that depend on it have nothing to go on from.)
            self.carried = Carried::default();
            self.wrong = self.wrong.or(Some(why));
            Ok(other)
        })
    }

    fn slice(&mut self, by: &By<'_>, unit: u8, data: &[u8]) -> Result<bool, Error> {
        let whole = plain(data)?;
        let mut bits = Bits::new(&whole);
        let (first, number) = slice::begin(&mut bits, unit)?;
        // (What begins now is another picture.)
        if first && (self.some || self.wrong.is_some()) {
            return Ok(false);
        }
        if number != by.number {
            return Err(Error::Corrupt("a slice with other settings"));
        }
        let (from, dependent, mut own) = slice::read(
            &mut bits,
            (unit, first),
            (by.sequence, by.settings, self.map.grid.count()),
            self.carried.slice,
            &mut self.between,
        )?;
        let head = bits.next_byte();
        let (mut lists, mut old) = ([[Other::default(); MOST]; 2], None);
        let mut made = None;
        if self.between.lists > 0 {
            let others = by.others.as_ref();
            let others = others.ok_or(Error::Unsupported("pictures made of others"))?;
            lists = others.listed.lists(&self.between);
            if !dependent {
                own.lists = self
                    .map
                    .begin_lists(lists.map(|own| own.map(|own| (own.order, own.is_long))))?;
                self.lists.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                self.lists.push(Lists {
                    numbers: lists.map(|own| own.map(|own| own.number)),
                    weights: self.between.weights.clone(),
                });
            }
            old = self.between.old.and_then(|(list, which)| lists.get(list)?.get(which)?.number);
            let (order, size) = (others.order, by.sequence.size);
            // (Where vectors come from is of no matter yet.)
            made = Some(Made { own: &self.between, lists, old: None, order, size });
        }
        self.carried.slice = Some(own);
        self.some = true;
        let mut rest = many(0, 0u8)?;
        let body = whole.get(head..).unwrap_or_default();
        rest.try_reserve_exact(body.len()).map_err(|_e| Error::OutOfMemory)?;
        rest.extend_from_slice(body);
        let rest = shared(rest).map_err(|_e| Error::OutOfMemory)?;
        let slicing = tree::begin(
            (own, from, dependent, made.as_ref()),
            Cabac::new(&rest),
            &mut self.map,
            &self.carried,
        )?;
        self.open = Some(Open { data: rest, slicing, lists, old });
        self.part(by, (data, head), &whole)?;
        Ok(true)
    }

    /// What was read of the picture.
    ///
    /// # Errors
    /// What was wrong, if there is no slice of it; and [`Error::OutOfMemory`].
    pub(crate) fn end(self, by: &By<'_>) -> Result<Told, Error> {
        let Self { map, works, lists, mut frames, borders, strips, .. } = self;
        if !self.some {
            return Err(self.wrong.unwrap_or(Error::Truncated));
        }
        by.old.end(&map)?;
        let shape = Shape::of(by.sequence);
        let borders = Borders::new(&shape, &map.grid, borders)?;
        // (One that is another way is none that it can be made of. In the place of one that is missing there is another: it is more like what was
        // meant than grey is.)
        let spare = by.spare(&shape);
        frames.try_reserve_exact(lists.len()).map_err(|_e| Error::OutOfMemory)?;
        for own in &lists {
            frames.push(own.numbers.map(|own| {
                own.map(|own| {
                    let own = by.get(own?).filter(|own| own.shape.is_like(&shape));
                    own.or(spare).cloned()
                })
            }));
        }
        let is_whole = self.wrong.is_none() && map.squares.iter().all(Square::is_there);
        Ok(Told { map, works, lists, frames, borders, strips, is_whole })
    }
}

impl<'a> By<'a> {
    /// The picture that is in the place of what is missing.
    fn spare(&self, shape: &Shape) -> Option<&'a Arc<Frame>> {
        let first = self.others.as_ref()?.uses.first();
        first.map(|own| &own.1).filter(|own| own.shape.is_like(shape))
    }
}

impl Told {
    /// How many rows of the largest squares there are to make.
    pub(crate) fn rows(&self) -> u32 {
        self.map.grid.down
    }

    /// Makes a row of the picture: see [`rows::make`].
    pub(crate) fn make(
        &self,
        by: &By<'_>,
        frame: &Frame,
        row: u32,
        makers: &mut Makers,
    ) -> Result<(), Error> {
        let whole = Whole {
            shape: frame.shape,
            sequence: by.sequence,
            settings: by.settings,
            map: &self.map,
            works: &self.works,
            lists: &self.lists,
            frames: &self.frames,
            is_all: self.is_whole,
            spare: by.spare(&frame.shape).map(|own| &**own),
        };
        rows::make(&whole, (&frame.planes, &self.borders), row, makers)
    }

    /// Its memory, once it is made.
    pub(crate) fn spare(self) -> Spare {
        let Self { map, works, mut lists, mut frames, borders, strips, .. } = self;
        lists.clear();
        // (These would hold on to other pictures.)
        frames.clear();
        Spare { map: Some(map), works, lists, frames, borders: Some(borders), strips }
    }
}
