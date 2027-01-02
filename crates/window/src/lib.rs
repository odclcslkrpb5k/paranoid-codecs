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
//! What was unpacked, and copies within it: what all formats of the family of Lempel and Ziv have in common.

use std::fmt;

/// Why something is not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// A copy from before the beginning, or from farther back than is allowed.
    TooFar,
    /// More than is allowed until the end that was set.
    TooMuch,
    /// More than the limit.
    Limit,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooFar => "a copy from before the beginning",
            Self::TooMuch => "more than there may be",
            Self::Limit => "more than the limit",
            Self::OutOfMemory => "out of memory",
        })
    }
}

impl std::error::Error for Error {}

/// How many bytes are copied at once where there is room behind them.
const AT_ONCE: usize = 16;
/// Room that is made behind a block, so that copies of [`AT_ONCE`] bytes seldom have to look for the end.
const SLACK: usize = 64;
/// How many bytes the last copy of a piece may reach over its end: LZMA has copies of 273 bytes at most.
const OVER: usize = 300;
/// How much more than what is packed is taken on trust, where a frame says how large it is: times so many.
const TRUSTED: usize = 32;

/// What was unpacked. It is in frames, which do not refer to each other, and is written in blocks, for each of which room is
/// made before.
#[derive(Debug)]
pub struct Out {
    /// Larger than what is written: what is behind [`Out::at`] is zeros, or was written over the end.
    data: Vec<u8>,
    at: usize,
    limit: usize,
    /// Where the frame begins.
    frame: usize,
    /// How far back copies may be from, in this frame.
    window: usize,
    /// How much may be written until the end of the block.
    end: usize,
    /// And until the piece is there.
    enough: usize,
}

impl Out {
    /// Nothing, that may become `limit` bytes.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self { data: Vec::new(), at: 0, limit, frame: 0, window: 0, end: 0, enough: 0 }
    }

    /// Begins a frame that refers as far back as `window`, and perhaps says its size; with so many packed bytes at most.
    pub fn begin_frame(&mut self, window: u64, size: Option<u64>, packed: usize) {
        self.frame = self.at;
        self.window = usize::try_from(window).unwrap_or(usize::MAX);
        let size = size.and_then(|size| usize::try_from(size).ok()).unwrap_or(0);
        let size = size.min(packed.saturating_mul(TRUSTED)).min(self.limit.saturating_sub(self.at));
        // (If there is no memory for it, it is found out later, when it is needed.)
        let more =
            self.at.saturating_add(size).saturating_add(SLACK).saturating_sub(self.data.len());
        drop(self.data.try_reserve(more));
    }

    /// Makes room for a block of at most `most` bytes.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn begin_block(&mut self, most: usize) -> Result<(), Error> {
        self.end = self.at.saturating_add(most);
        self.enough = self.end;
        let needed = self.end.min(self.limit).saturating_add(SLACK);
        let more = needed.saturating_sub(self.data.len());
        if more > 0 {
            self.data.try_reserve(more).map_err(|_e| Error::OutOfMemory)?;
            self.data.resize(needed, 0);
        }
        Ok(())
    }

    /// As [`Out::begin_block`], of a block that has `left` bytes in all and is written piece by piece: [`Out::is_enough`] says
    /// when `most` of them are there, and the last thing written may reach over that, by less than 300 bytes.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn begin_piece(&mut self, most: usize, left: usize) -> Result<(), Error> {
        self.begin_block(most.saturating_add(OVER).min(left))?;
        self.enough = self.at.saturating_add(most);
        Ok(())
    }

    /// Whether the block is full, or the piece is there.
    #[inline]
    #[must_use]
    pub fn is_enough(&self) -> bool {
        self.at >= self.enough
    }

    /// How many bytes were written, of all frames.
    #[must_use]
    pub fn len(&self) -> usize {
        self.at
    }

    /// Whether nothing was written.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.at == 0
    }

    /// How many bytes were written of this frame.
    #[inline]
    #[must_use]
    pub fn in_frame(&self) -> usize {
        self.at.wrapping_sub(self.frame)
    }

    /// How many more may be written in this block.
    #[inline]
    #[must_use]
    pub fn left(&self) -> usize {
        self.end.saturating_sub(self.at)
    }

    /// The byte that was written `back` bytes ago, 1 being the last; 0 if there is none.
    #[inline]
    #[must_use]
    pub fn last(&self, back: usize) -> u8 {
        if back > self.in_frame() {
            return 0;
        }
        self.at.checked_sub(back).and_then(|at| self.data.get(at)).copied().unwrap_or(0)
    }

    /// Writes one byte.
    ///
    /// # Errors
    /// [`Error::TooMuch`], [`Error::Limit`].
    #[inline]
    pub fn push_byte(&mut self, byte: u8) -> Result<(), Error> {
        let end = self.check(1)?;
        if let Some(to) = self.data.get_mut(self.at) {
            *to = byte;
        }
        self.at = end;
        Ok(())
    }

    /// What was written from byte `at` on, of all frames, to be changed in place.
    pub fn from_mut(&mut self, at: usize) -> &mut [u8] {
        self.data.get_mut(at..self.at).unwrap_or_default()
    }

    /// What was written from byte `at` on, of all frames.
    #[must_use]
    pub fn from(&self, at: usize) -> &[u8] {
        self.data.get(at..self.at).unwrap_or_default()
    }

    /// What was written of this frame.
    #[must_use]
    pub fn frame(&self) -> &[u8] {
        self.data.get(self.frame..self.at).unwrap_or_default()
    }

    /// All that was written.
    #[must_use]
    pub fn into_data(mut self) -> Vec<u8> {
        self.data.truncate(self.at);
        self.data
    }

    /// Why `count` more bytes cannot be written, if they cannot.
    #[inline]
    fn check(&self, count: usize) -> Result<usize, Error> {
        let end = self.at.saturating_add(count);
        if end > self.end {
            return Err(Error::TooMuch);
        }
        if end > self.limit { Err(Error::Limit) } else { Ok(end) }
    }

    /// Writes these bytes.
    ///
    /// # Errors
    /// [`Error::TooMuch`], [`Error::Limit`].
    #[inline]
    pub fn push(&mut self, from: &[u8]) -> Result<(), Error> {
        let end = self.check(from.len())?;
        for (to, from) in self.data.get_mut(self.at..end).unwrap_or_default().iter_mut().zip(from) {
            *to = *from;
        }
        self.at = end;
        Ok(())
    }

    /// Writes the first `count` bytes of `from`, which may have more behind them.
    ///
    /// # Errors
    /// [`Error::TooMuch`], [`Error::Limit`].
    #[inline]
    pub fn push_first(&mut self, from: &[u8], count: usize) -> Result<(), Error> {
        if count <= AT_ONCE
            && let Some(own) = from.first_chunk::<AT_ONCE>()
            && let Some(to) =
                self.data.get_mut(self.at..).and_then(<[u8]>::first_chunk_mut::<AT_ONCE>)
        {
            let end = self.at.wrapping_add(count);
            if end <= self.end.min(self.limit) {
                *to = *own;
                self.at = end;
                return Ok(());
            }
        }
        self.push(from.get(..count).ok_or(Error::TooMuch)?)
    }

    /// Writes one byte `count` times.
    ///
    /// # Errors
    /// [`Error::TooMuch`], [`Error::Limit`].
    pub fn fill(&mut self, byte: u8, count: usize) -> Result<(), Error> {
        let end = self.check(count)?;
        self.data.get_mut(self.at..end).unwrap_or_default().fill(byte);
        self.at = end;
        Ok(())
    }

    /// Writes `count` bytes that were written before, from `back` bytes before the end on.
    ///
    /// # Errors
    /// [`Error::TooMuch`], [`Error::Limit`], [`Error::TooFar`].
    #[inline]
    pub fn copy(&mut self, back: usize, count: usize) -> Result<(), Error> {
        let written = self.at.wrapping_sub(self.frame);
        if back == 0 || back > written || back > self.window {
            return Err(Error::TooFar);
        }
        let end = self.check(count)?;
        let (before, after) = self.data.split_at_mut_checked(self.at).unwrap_or_default();
        let from = before.get(before.len().wrapping_sub(back)..).unwrap_or_default();
        self.at = end;
        if count <= AT_ONCE
            && let (Some(to), Some(from)) =
                (after.first_chunk_mut::<AT_ONCE>(), from.first_chunk::<AT_ONCE>())
        {
            *to = *from;
            return Ok(());
        }
        // What is copied may reach into itself: then it repeats, and twice as much is there after each turn.
        let own = after.get_mut(..count).unwrap_or_default();
        for (to, from) in own.iter_mut().zip(from) {
            *to = *from;
        }
        let mut done = back;
        while done < count {
            let (from, to) = own.split_at_mut_checked(done).unwrap_or_default();
            for (to, from) in to.iter_mut().zip(from) {
                *to = *from;
            }
            done = done.saturating_mul(2);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Out};

    /// The plain way: byte by byte.
    fn plain(all: &mut Vec<u8>, back: usize, count: usize) {
        for _ in 0..count {
            let own = all.len().checked_sub(back).and_then(|at| all.get(at)).copied();
            all.extend(own);
        }
    }

    #[test]
    fn copies_are_as_byte_by_byte() {
        let mut out = Out::new(1 << 20);
        out.begin_frame(1 << 20, None, 0);
        out.begin_block(1 << 20).unwrap();
        let mut wanted: Vec<u8> = (0..40).collect();
        out.push(&wanted).unwrap();
        for back in 1..=40 {
            for count in 0..=70 {
                out.copy(back, count).unwrap();
                plain(&mut wanted, back, count);
                assert_eq!(out.last(1), *wanted.last().unwrap(), "{back} {count}");
            }
        }
        assert_eq!((out.frame(), out.last(40)), (wanted.as_slice(), wanted[wanted.len() - 40]));
    }

    #[test]
    fn nothing_from_before_the_frame_and_nothing_behind_the_end() {
        let mut out = Out::new(100);
        out.begin_frame(10, Some(1 << 60), 3);
        out.begin_block(30).unwrap();
        out.fill(7, 20).unwrap();
        assert_eq!(
            (out.copy(11, 1), out.copy(0, 1), out.copy(10, 11)),
            (Err(Error::TooFar), Err(Error::TooFar), Err(Error::TooMuch))
        );
        out.begin_frame(50, None, 0);
        assert_eq!((out.copy(1, 1), out.last(1), out.in_frame()), (Err(Error::TooFar), 0, 0));
        out.push_first(&[1, 2, 3], 2).unwrap();
        assert_eq!(
            (out.push_first(&[1], 2), out.push_byte(9), out.copy(3, 7)),
            (Err(Error::TooMuch), Ok(()), Ok(()))
        );
        assert_eq!(
            (out.left(), out.push_byte(1), out.copy(1, 1)),
            (0, Err(Error::TooMuch), Err(Error::TooMuch))
        );
        out.begin_block(200).unwrap();
        assert_eq!(
            (out.fill(1, 71), out.fill(1, 70), out.push_byte(1)),
            (Err(Error::Limit), Ok(()), Err(Error::Limit))
        );
        assert_eq!(out.into_data()[18..32], [7, 7, 1, 2, 9, 1, 2, 9, 1, 2, 9, 1, 1, 1]);
    }
}
