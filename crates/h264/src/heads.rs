//! The pictures of a stream by their headers alone: where each begins, when it is shown, and whether a film can be entered with it. For
//! containers, which keep no more of a film than that.

use crate::bits::{Units, plain};
use crate::header::{FIRST_SLICE, Kind, Lines, MESSAGE, PARAMETERS, PART, SEQUENCE, SLICE, Slice};
use crate::order::{Buffer, Placed};
use crate::run::{DELIMITER, HEADER, LAST_HEADER, PREFIX, Run, info, recovery, turn};
use crate::sets::Sequence;
use crate::{Error, Info, Limits};
use std::ops::Range;

/// The kind of unit that adds something to a sequence (Table 7-1).
const OTHER_SEQUENCE: u8 = 13;

/// After so many pictures, 10 seconds and more of most films, of which none said that the film can be entered there, each is believed to
/// that is made of itself alone: until one says so again. (Encoders tell of a place at each 250 at the least, and those between that are
/// made of themselves can be followed by some that are not made of them.)
const UNTOLD: usize = 300;

/// What a unit of a stream is to its pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Of the picture that is there, or of none.
    Within,
    /// It says something of the next picture, if a slice comes that is of another than the last.
    Before,
    /// A picture begins with it, and with what came before it: a frame, or the first of two fields. [`Heads::ended`] has the one before.
    Begins,
}

/// A picture, once all its headers were read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Head {
    /// Pictures are shown in this order.
    pub turn: i64,
    /// All that is shown from here on can be decoded without what came before: a key, or a picture made of no other of which
    /// the film says so, or which has all parameters before it; or, in a film that says so seldom, each made of no other.
    pub begins: bool,
    /// One field alone.
    pub is_field: bool,
    pub info: Info,
    /// The most pictures that come before one and are shown after it.
    pub late: u8,
}

/// The picture that is read.
#[derive(Clone, Copy, Debug)]
struct Open {
    slice: Slice,
    placed: Placed,
    /// Which sequence it is of.
    sequence: usize,
    turn: i64,
    is_pair: bool,
    /// No slice of it is made of another picture; and what was said before it.
    is_own: bool,
    is_told: bool,
}

/// Follows a stream from unit to unit.
#[derive(Debug)]
pub struct Heads {
    run: Run,
    buffer: Buffer,
    plains: Vec<u8>,
    /// The sequences that hold now, as they were told, by their numbers.
    sequences: Vec<(u8, Vec<u8>)>,
    epoch: u32,
    count: usize,
    open: Option<Open>,
    ended: Option<Head>,
    /// So many pictures ended since one said that the film can be entered with it.
    untold: usize,
    /// Before the picture that comes: a sequence, or that all is sound from it on.
    is_told: bool,
}

impl Default for Heads {
    fn default() -> Self {
        Self::new()
    }
}

impl Heads {
    /// So many bytes of a unit are enough, the one that says its kind among them.
    pub const WANTED: usize = HEADER + 1;

    #[must_use]
    pub fn new() -> Self {
        Self {
            run: Run::new(Limits::default()),
            buffer: Buffer::default(),
            plains: Vec::new(),
            sequences: Vec::new(),
            epoch: 0,
            count: 0,
            open: None,
            ended: None,
            untold: 0,
            is_told: false,
        }
    }

    /// For another place of the same stream: with the parameters that were told last.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn again(&self) -> Result<Self, Error> {
        let mut own = Self::new();
        for (_, data) in &self.sequences {
            own.plains.clear();
            own.plains.try_reserve(data.len()).map_err(|_e| Error::OutOfMemory)?;
            own.plains.extend_from_slice(data);
            own.sequence()?;
        }
        for data in self.run.told() {
            // (One that is damaged was not there before either.)
            if let Err(Error::OutOfMemory) = own.run.learn_more(data) {
                return Err(Error::OutOfMemory);
            }
        }
        Ok(own)
    }

    /// About how many bytes it takes by now: each change of the parameters adds some.
    #[must_use]
    pub fn held(&self) -> usize {
        self.run.held_told()
    }

    /// The next unit, without what tells where it begins: its first [`Self::WANTED`] bytes, or all if it has fewer (`is_cut` if there are
    /// more). What is damaged is of no picture.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn unit(&mut self, unit: &[u8], is_cut: bool) -> Result<Unit, Error> {
        match self.read(unit, is_cut) {
            Err(Error::OutOfMemory) => Err(Error::OutOfMemory),
            Err(_) => Ok(Unit::Within),
            own => own,
        }
    }

    fn read(&mut self, unit: &[u8], is_cut: bool) -> Result<Unit, Error> {
        let Some((&head, body)) = unit.split_first() else { return Ok(Unit::Within) };
        let kind = head & 31;
        match kind {
            SEQUENCE | PARAMETERS | MESSAGE => {
                plain(body, &mut self.plains)?;
                if kind == MESSAGE {
                    self.is_told |= recovery(&self.plains) == Some(0);
                } else {
                    self.is_told |= kind == SEQUENCE;
                    // (One that is damaged is not there; what comes after it begins a picture all the same.)
                    let own = if kind == SEQUENCE {
                        self.sequence()
                    } else {
                        self.run.learn_more(&self.plains)
                    };
                    if let Err(Error::OutOfMemory) = own {
                        return Err(Error::OutOfMemory);
                    }
                }
                Ok(Unit::Before)
            }
            // (What is said of the picture's transparency comes after its sequence.)
            DELIMITER | OTHER_SEQUENCE | PREFIX..=LAST_HEADER => Ok(Unit::Before),
            SLICE | PART | FIRST_SLICE => {
                plain(body, &mut self.plains)?;
                let (slice, _, sequence) = self.run.slice((head, &self.plains, is_cut))?;
                if slice.is_spare {
                    return Ok(Unit::Within);
                }
                self.slice(&slice, sequence)
            }
            _ => Ok(Unit::Within),
        }
    }

    /// A sequence is told, and kept.
    fn sequence(&mut self) -> Result<(), Error> {
        self.run.learn(&self.plains)?;
        let id = Sequence::read(&self.plains)?.id;
        let mut data = Vec::new();
        data.try_reserve_exact(self.plains.len()).map_err(|_e| Error::OutOfMemory)?;
        data.extend_from_slice(&self.plains);
        if let Some(own) = self.sequences.iter_mut().find(|own| own.0 == id) {
            own.1 = data;
        } else {
            self.sequences.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.sequences.push((id, data));
        }
        Ok(())
    }

    fn slice(&mut self, slice: &Slice, sequence: usize) -> Result<Unit, Error> {
        let is_own = matches!(slice.kind, Kind::Own | Kind::SwitchOwn);
        if let Some(own) = self.open.as_mut().filter(|own| !slice.is_other(&own.slice)) {
            own.is_own &= is_own || own.is_pair;
            return Ok(Unit::Within);
        }
        self.close()?;
        let missing = Error::Corrupt("a slice whose parameters are not there");
        let placed = self.buffer.begin(self.run.sequence_at(sequence).ok_or(missing)?, slice)?;
        if slice.begins && placed.other.is_none() {
            self.epoch = self.epoch.saturating_add(1);
        }
        let order = match slice.lines {
            Lines::Upper => placed.now.order[0],
            Lines::Lower => placed.now.order[1],
            Lines::All => placed.now.order[0].min(placed.now.order[1]),
        };
        let now = turn((self.epoch, order));
        if let Some(own) = self.open.as_mut().filter(|_| placed.other.is_some()) {
            // The second field: it may be made of the first one, and the film can begin with them all the same.
            (own.slice, own.placed, own.is_pair) = (*slice, placed, true);
            own.turn = own.turn.min(now);
            return Ok(Unit::Within);
        }
        self.end();
        self.count = self.count.saturating_add(1);
        let is_told = std::mem::replace(&mut self.is_told, false) || slice.begins;
        self.open = Some(Open {
            slice: *slice,
            placed,
            sequence,
            turn: now,
            is_pair: false,
            is_own,
            is_told,
        });
        Ok(Unit::Begins)
    }

    /// All slices of a frame or a field were there: what is held from now on for others, and if numbers begin anew with it.
    fn close(&mut self) -> Result<(), Error> {
        let Some(own) = &mut self.open else { return Ok(()) };
        let Some(sequence) = self.run.sequence_at(own.sequence) else { return Ok(()) };
        if let Some(order) = self.buffer.end(sequence, &own.slice, &own.placed, self.count)? {
            self.epoch = self.epoch.saturating_add(1);
            own.turn = turn((self.epoch, order[0].min(order[1])));
        }
        Ok(())
    }

    /// The picture that is read has ended, as the stream does.
    pub fn end(&mut self) {
        let Some(own) = self.open.take() else { return };
        let Some(sequence) = self.run.sequence_at(own.sequence) else { return };
        self.untold = self.untold.saturating_add(1);
        let is_told = own.is_own && own.is_told;
        if is_told {
            self.untold = 0;
        }
        self.ended = Some(Head {
            turn: own.turn,
            begins: is_told || own.is_own && self.untold > UNTOLD,
            is_field: own.slice.lines != Lines::All && !own.is_pair,
            info: info(sequence),
            late: late(sequence),
        });
    }

    /// The picture before the one that began last; or the last, after [`Self::end`]. It is given once.
    pub fn ended(&mut self) -> Option<Head> {
        self.ended.take()
    }
}

/// How many macroblocks the frames have that a decoder keeps, by the level of the film (Table A-1, `MaxDpbMbs`).
const KEPT: [(u8, u32); 20] = [
    (9, 396),
    (10, 396),
    (11, 900),
    (12, 2376),
    (13, 2376),
    (20, 2376),
    (21, 4752),
    (22, 8100),
    (30, 8100),
    (31, 18_000),
    (32, 20_480),
    (40, 32_768),
    (41, 32_768),
    (42, 34_816),
    (50, 110_400),
    (51, 184_320),
    (52, 184_320),
    (60, 696_320),
    (61, 696_320),
    (62, 696_320),
];

/// As many as it says; or as a decoder of its level keeps, at the most 16.
fn late(own: &Sequence) -> u8 {
    let kept = KEPT.iter().find(|(level, _)| *level >= own.level).map_or(696_320, |own| own.1);
    let most = kept.checked_div(own.across.saturating_mul(own.down)).unwrap_or(16).min(16);
    own.late.unwrap_or(u8::try_from(most).unwrap_or(16).max(own.frames))
}

/// Where the samples of a stream begin and end that has start codes, and no container that says so: each is a frame, or the two
/// fields of one, with what is said before it (§7.4.1.2.3).
///
/// # Errors
/// [`Error::OutOfMemory`]. What is damaged is of the picture before it.
pub fn cut(data: &[u8]) -> Result<Vec<Range<usize>>, Error> {
    let mut heads = Heads::new();
    let mut all: Vec<Range<usize>> = Vec::new();
    let (mut from, mut is_first) = (0, true);
    // (Where what is said before the next picture begins, if something was.)
    let mut said = None;
    for unit in (Units { data, at: 0, long: 0 }) {
        let few = unit.data.get(..Heads::WANTED).unwrap_or(unit.data);
        let begins = unit.at.saturating_sub(3);
        match heads.unit(few, few.len() < unit.data.len())? {
            Unit::Before => said = said.or(Some(begins)),
            Unit::Begins => {
                let to = said.take().unwrap_or(begins);
                if !std::mem::replace(&mut is_first, false) {
                    all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                    all.push(from..to);
                    from = to;
                }
            }
            Unit::Within => said = None,
        }
    }
    all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    all.push(from..data.len());
    Ok(all)
}
