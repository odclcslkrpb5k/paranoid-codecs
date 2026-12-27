//! What is heard, but for how loud it is (8, `residue`).

use crate::bits::Bits;
use crate::book::Book;
use crate::{Error, room};

/// How often each value can be added to.
const TIMES: usize = 8;

/// Bits of a code at the most.
const LONGEST: usize = 32;

/// How the parts of all lines are read.
#[derive(Clone, Debug)]
pub(crate) struct Fine {
    kind: u32,
    begin: usize,
    end: usize,
    /// Lines of a part.
    wide: usize,
    /// With which books each class of parts is read, one time after the other.
    classes: Vec<[Option<u8>; TIMES]>,
    /// The book that says which class some parts are of.
    main: usize,
    /// How often anything is added at all.
    times: usize,
}

/// Room to read in.
#[derive(Clone, Debug, Default)]
pub(crate) struct Work {
    /// The lines of all channels, one after the other or by turns.
    pub(crate) lines: Vec<f32>,
    /// The classes of all parts, those of a channel after those of another.
    pub(crate) classes: Vec<u8>,
}

impl Fine {
    pub(crate) fn read(bits: &mut Bits<'_>, books: &[Book]) -> Result<Self, Error> {
        let kind = bits.get(16);
        let (begin, end) = (bits.place(24), bits.place(24));
        let wide = bits.place(24).wrapping_add(1);
        let count = bits.place(6).wrapping_add(1);
        let main = bits.place(8);
        let mut own = Self { kind, begin, end, wide, classes: Vec::new(), main, times: 0 };
        room(&mut own.classes, count)?;
        let mut which = [0; 64];
        for to in which.iter_mut().take(count) {
            let low = bits.get(3);
            *to = if bits.flag() { bits.get(5).wrapping_shl(3) | low } else { low };
        }
        for which in which.iter().take(count) {
            let mut class = [None; TIMES];
            for (to, time) in class.iter_mut().zip(0..u32::MAX) {
                if which.wrapping_shr(time) & 1 == 1 {
                    let book = u8::try_from(bits.get(8)).unwrap_or(0);
                    if !books.get(usize::from(book)).is_some_and(Book::has_values) {
                        return Err(Error::Unknown);
                    }
                    *to = Some(book);
                    own.times = own.times.max(usize::try_from(time).unwrap_or(0).wrapping_add(1));
                }
            }
            own.classes.push(class);
        }
        // All classes of as many parts as the book has values have to have a code.
        let book = books.get(main).ok_or(Error::Unknown)?;
        let times = u32::try_from(book.wide).unwrap_or(u32::MAX);
        let is_all = count.checked_pow(times).is_some_and(|own| own <= book.count);
        if kind > 2 || !is_all || bits.is_over() { Err(Error::Unknown) } else { Ok(own) }
    }

    /// Whether the channels come by turns, so that all are read if one is.
    pub(crate) fn is_mixed(&self) -> bool {
        self.kind == 2
    }

    /// Reads the lines of so many channels, that have `size` each, as far as they go. They have to be 0 before.
    ///
    /// In channels by turns, all are as one that is as much longer.
    pub(crate) fn lines(
        &self,
        bits: &mut Bits<'_>,
        books: &[Book],
        (channels, size): (usize, usize),
        work: &mut Work,
    ) -> Option<()> {
        let (channels, size) =
            if self.is_mixed() { (1, channels.wrapping_mul(size)) } else { (channels, size) };
        let (begin, end) = (self.begin.min(size), self.end.min(size));
        let parts = end.saturating_sub(begin).checked_div(self.wide)?;
        let main = books.get(self.main)?;
        let classes = work.classes.get_mut(..parts.checked_mul(channels)?)?;
        for time in 0..self.times {
            let mut at = 0;
            while at < parts {
                let next = at.saturating_add(main.wide).min(parts);
                if time == 0 {
                    for own in classes.chunks_exact_mut(parts.max(1)) {
                        let own = own.get_mut(at..next)?;
                        self.classes(main.code(bits)?, main.wide, own)?;
                    }
                }
                for at in at..next {
                    let from = begin.wrapping_add(at.wrapping_mul(self.wide));
                    let own = classes.chunks_exact(parts.max(1));
                    for (own, lines) in own.zip(work.lines.chunks_exact_mut(size.max(1))) {
                        let class = self.classes.get(usize::from(*own.get(at)?))?;
                        let Some(book) = class.get(time)? else { continue };
                        let lines = lines.get_mut(from..)?.get_mut(..self.wide)?;
                        self.part(bits, books.get(usize::from(*book))?, lines)?;
                    }
                }
                at = next;
            }
        }
        Some(())
    }

    /// The classes of some parts, of one number for all; the first is what is most of it.
    fn classes(&self, own: usize, wide: usize, to: &mut [u8]) -> Option<()> {
        let count = self.classes.len();
        let mut own = own;
        for at in (0..wide).rev() {
            if let Some(to) = to.get_mut(at) {
                *to = u8::try_from(own.checked_rem(count)?).ok()?;
            }
            own = own.checked_div(count)?;
        }
        // (A code can be more than all of them.)
        (own == 0).then_some(())
    }

    /// Adds to the lines of a part.
    fn part(&self, bits: &mut Bits<'_>, book: &Book, lines: &mut [f32]) -> Option<()> {
        if self.kind == 0 {
            let every = lines.len().checked_div(book.wide)?;
            // (A part that the packet ends in is not there at all, as `libvorbis` has it; of the other kinds, what came before counts.)
            if bits.left() < every.saturating_mul(LONGEST) {
                let mut ahead = bits.clone();
                for _ in 0..every {
                    if book.code(&mut ahead).is_none() {
                        // (Its bits are gone all the same: nothing else is to be read in them.)
                        *bits = ahead;
                        return None;
                    }
                }
            }
            for at in 0..every {
                let own = book.some(bits)?;
                for (to, own) in lines.iter_mut().skip(at).step_by(every.max(1)).zip(own) {
                    *to += own;
                }
            }
        } else {
            for lines in lines.chunks_mut(book.wide.max(1)) {
                for (to, own) in lines.iter_mut().zip(book.some(bits)?) {
                    *to += own;
                }
            }
        }
        Some(())
    }
}
