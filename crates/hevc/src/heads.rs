//! The pictures of a stream by their headers alone: where each begins, when it is shown, and whether a film can be entered with it. For
//! containers, which keep no more of a film than that.

use crate::bits::plain;
use crate::run::{HEADER, Run, turn};
use crate::slice::kind;
use crate::{Error, Info, Limits, info, open};

/// What a unit of a stream is to its pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Of the picture that is there, or of none.
    Within,
    /// It says something of the next picture, if one comes.
    Before,
    /// A picture begins with it, and with what came before it. [`Heads::ended`] has the one before.
    Begins,
}

/// A picture, by its headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Head {
    /// Pictures are shown in this order.
    pub turn: i64,
    /// All that is shown from here on can be decoded without what came before. (What comes after it, but is shown before it, may not.)
    pub begins: bool,
    /// It is one of the two fields of a frame.
    pub is_field: bool,
    pub info: Info,
    /// The most pictures that come before one and are shown after it.
    pub late: u8,
}

/// Follows a stream from unit to unit.
#[derive(Debug)]
pub struct Heads {
    run: Run,
    open: Option<Head>,
    ended: Option<Head>,
}

impl Default for Heads {
    fn default() -> Self {
        Self::new()
    }
}

impl Heads {
    /// So many bytes of a unit are enough, the two that say its kind among them.
    pub const WANTED: usize = HEADER + 2;

    #[must_use]
    pub fn new() -> Self {
        Self { run: Run::new(Limits::default()), open: None, ended: None }
    }

    /// For another place of the same stream: with the parameters that were told last.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn again(&self) -> Result<Self, Error> {
        let mut own = Self::new();
        for (kind, data) in self.run.told() {
            let mut plains = Vec::new();
            plains.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
            plains.extend_from_slice(data);
            own.run.learn_plain(kind, plains)?;
        }
        Ok(own)
    }

    /// About how many bytes it takes by now: each change of the parameters adds some.
    #[must_use]
    pub fn held(&self) -> usize {
        self.run.held_told()
    }

    /// The next unit, without what tells where it begins: its first [`Self::WANTED`] bytes, or all if it has fewer. What is damaged is of
    /// no picture.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn unit(&mut self, unit: &[u8]) -> Result<Unit, Error> {
        let Some((kind, body)) = open(&unit) else { return Ok(Unit::Within) };
        let own = match kind {
            _ if kind < kind::NO_SLICE => self.slice(unit, kind, body),
            _ if kind::BEFORE.contains(&kind) => {
                // (One that is damaged is not there; what comes after it begins a picture all the same.)
                if self.run.learn(kind, body) == Err(Error::OutOfMemory) {
                    return Err(Error::OutOfMemory);
                }
                Ok(Unit::Before)
            }
            _ => {
                self.run.ends(kind);
                Ok(Unit::Within)
            }
        };
        match own {
            Err(Error::OutOfMemory) => Err(Error::OutOfMemory),
            Err(_) => Ok(Unit::Within),
            own => own,
        }
    }

    fn slice(&mut self, unit: &[u8], kind: u8, body: &[u8]) -> Result<Unit, Error> {
        // (Whether it is the first is its first bit, §7.3.6.1.)
        if body.first().is_none_or(|own| own & 0x80 == 0) {
            return Ok(Unit::Within);
        }
        let layer = unit.get(1).copied().unwrap_or(0) & 7;
        let head = plain(body.get(..HEADER).unwrap_or(body))?;
        let (own, sequence) = self.run.first((kind, layer), &head)?;
        let head = Head {
            turn: turn(own),
            begins: kind::BEGINS.contains(&kind),
            is_field: sequence.screen.is_fields,
            info: info(sequence),
            late: sequence.late,
        };
        self.end();
        self.open = Some(head);
        Ok(Unit::Begins)
    }

    /// The picture that is read has ended, as the stream does.
    pub fn end(&mut self) {
        if let Some(own) = self.open.take() {
            self.ended = Some(own);
        }
    }

    /// The picture before the one that began last; or the last, after [`Self::end`]. It is given once.
    pub fn ended(&mut self) -> Option<Head> {
        self.ended.take()
    }
}
