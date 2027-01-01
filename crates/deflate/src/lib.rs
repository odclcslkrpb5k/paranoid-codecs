#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Makes bytes smaller with deflate (RFC 1951), as PNG, zip and gzip have it, alone or in the wrapper of zlib (RFC 1950).
//!
//! - All can be given in pieces, and what is done with each is made at once: [`Deflate::push`].
//! - It takes some 330 KiB of memory, however much is given, and time in proportion to that.
//! - What was made is read by any reader of deflate, `paranoid-inflate` among them.

mod codes;
mod find;
mod ways;

pub use codes::code_lengths;
use find::Finder;
use std::fmt;
use ways::{Block, Writer};

/// Why nothing can be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Memory could not be reserved.
    AllocationFailed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AllocationFailed => f.write_str("memory could not be reserved"),
        }
    }
}

impl std::error::Error for Error {}

/// How long to look for what was there before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Effort {
    /// As fast as it can be.
    Fast,
    #[default]
    Normal,
    /// As small as it can be, which takes several times as long.
    Small,
}

/// Makes room for so many more.
pub(crate) fn reserve<T>(to: &mut Vec<T>, more: usize) -> Result<(), Error> {
    to.try_reserve(more).map_err(|_e| Error::AllocationFailed)
}

/// Makes a stream of deflate.
pub struct Deflate {
    finder: Finder,
    block: Block,
    bits: Writer,
}

impl fmt::Debug for Deflate {
    /// (What it is made of is long, and says nothing.)
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Deflate").finish_non_exhaustive()
    }
}

impl Deflate {
    /// # Errors
    ///
    /// If there is no memory.
    pub fn new(effort: Effort) -> Result<Self, Error> {
        let (finder, block) = (Finder::new(effort)?, Block::new()?);
        Ok(Self { finder, block, bits: Writer::default() })
    }

    /// Puts what comes of these bytes, and of those that were given before, behind what is in `to`. Some of it only comes with later ones.
    ///
    /// # Errors
    ///
    /// If there is no memory. The stream is of no use then.
    pub fn push(&mut self, data: &[u8], to: &mut Vec<u8>) -> Result<(), Error> {
        let mut rest = data;
        while !rest.is_empty() {
            let taken = self.finder.fill(rest);
            rest = rest.get(taken..).unwrap_or_default();
            self.steps(false, to)?;
        }
        Ok(())
    }

    /// Puts all that is left behind what is in `to`, and the end of the stream.
    ///
    /// # Errors
    ///
    /// If there is no memory. The stream is of no use then.
    pub fn finish(mut self, to: &mut Vec<u8>) -> Result<(), Error> {
        self.steps(true, to)?;
        self.block.write(true, to, &mut self.bits)?;
        reserve(to, 8)?;
        self.bits.align(to);
        Ok(())
    }

    fn steps(&mut self, is_last: bool, to: &mut Vec<u8>) -> Result<(), Error> {
        while self.finder.steps(is_last, &mut self.block) {
            self.block.write(false, to, &mut self.bits)?;
        }
        Ok(())
    }
}

/// Makes a stream of zlib: deflate with two bytes before it, and a sum of all that was given after it.
pub struct Zlib {
    own: Deflate,
    sum: Adler,
    is_begun: bool,
    effort: Effort,
}

impl fmt::Debug for Zlib {
    /// (What it is made of is long, and says nothing.)
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Zlib").finish_non_exhaustive()
    }
}

impl Zlib {
    /// # Errors
    ///
    /// If there is no memory.
    pub fn new(effort: Effort) -> Result<Self, Error> {
        let sum = Adler { one: 1, two: 0 };
        Ok(Self { own: Deflate::new(effort)?, sum, is_begun: false, effort })
    }

    /// See [`Deflate::push`].
    ///
    /// # Errors
    ///
    /// If there is no memory. The stream is of no use then.
    pub fn push(&mut self, data: &[u8], to: &mut Vec<u8>) -> Result<(), Error> {
        self.begin(to)?;
        self.sum.add(data);
        self.own.push(data, to)
    }

    /// See [`Deflate::finish`].
    ///
    /// # Errors
    ///
    /// If there is no memory. The stream is of no use then.
    pub fn finish(mut self, to: &mut Vec<u8>) -> Result<(), Error> {
        self.begin(to)?;
        self.own.finish(to)?;
        reserve(to, 4)?;
        to.extend_from_slice(&(self.sum.two.wrapping_shl(16) | self.sum.one).to_be_bytes());
        Ok(())
    }

    fn begin(&mut self, to: &mut Vec<u8>) -> Result<(), Error> {
        if !self.is_begun {
            self.is_begun = true;
            reserve(to, 2)?;
            // Deflate that looks back by 32 KiB; and how long was looked, with what makes both a multiple of 31 (RFC 1950, 2.2).
            to.extend_from_slice(match self.effort {
                Effort::Fast => &[0x78, 0x01],
                Effort::Normal => &[0x78, 0x9C],
                Effort::Small => &[0x78, 0xDA],
            });
        }
        Ok(())
    }
}

/// The sum that zlib has (RFC 1950, 8.2).
struct Adler {
    one: u32,
    two: u32,
}

impl Adler {
    fn add(&mut self, data: &[u8]) {
        /// The largest prime below 65,536.
        const PRIME: u32 = 65_521;
        /// How many bytes can be added before a sum is larger than 32 bits.
        const PIECE: usize = 5552;
        for piece in data.chunks(PIECE) {
            for own in piece {
                self.one = self.one.wrapping_add((*own).into());
                self.two = self.two.wrapping_add(self.one);
            }
            self.one %= PRIME;
            self.two %= PRIME;
        }
    }
}

/// All at once, in the wrapper of zlib.
///
/// # Errors
///
/// If there is no memory.
pub fn zlib(data: &[u8], effort: Effort) -> Result<Vec<u8>, Error> {
    let mut own = Zlib::new(effort)?;
    let mut to = Vec::new();
    own.push(data, &mut to)?;
    own.finish(&mut to)?;
    Ok(to)
}

/// All at once, with nothing around it.
///
/// # Errors
///
/// If there is no memory.
pub fn deflate(data: &[u8], effort: Effort) -> Result<Vec<u8>, Error> {
    let mut own = Deflate::new(effort)?;
    let mut to = Vec::new();
    own.push(data, &mut to)?;
    own.finish(&mut to)?;
    Ok(to)
}
