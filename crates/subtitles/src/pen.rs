//! Writes a text and how it looks, within bounds.

use crate::{Error, Mark, Place, Style, Text};

/// Bytes of one text at the most: more than any screen shows.
const LONGEST: usize = 1 << 14;
/// Marks of one text at the most. (Karaoke has one for each syllable.)
const MARKS: usize = 1 << 10;

#[derive(Debug, Default)]
pub(crate) struct Pen {
    own: Text,
    pub(crate) style: Style,
}

impl Pen {
    pub(crate) fn new(style: Style, place: Place) -> Self {
        Self { own: Text { place, ..Text::default() }, style }
    }

    pub(crate) const fn place(&mut self, place: Place) {
        self.own.place = place;
    }

    pub(crate) fn push(&mut self, letter: char) -> Result<(), Error> {
        // (Bytes that steer old machines are no letters.)
        if letter.is_control() && letter != '\n' {
            return if letter == '\t' { self.push(' ') } else { Ok(()) };
        }
        let from = self.own.text.len();
        let until = from.saturating_add(letter.len_utf8());
        if until > LONGEST {
            self.own.is_cut = true;
            return Ok(());
        }
        // (No line is empty before the first that is not.)
        if letter == '\n' && from == 0 {
            return Ok(());
        }
        self.own.text.try_reserve(4).map_err(|_unavailable| Error::OutOfMemory)?;
        self.own.text.push(letter);
        if self.style == Style::default() || letter == '\n' {
            return Ok(());
        }
        let last = self.own.marks.last_mut();
        if let Some(last) = last.filter(|own| own.until == from && own.style == self.style) {
            last.until = until;
        } else if self.own.marks.len() < MARKS {
            self.own.marks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.own.marks.push(Mark { from, until, style: self.style });
        }
        Ok(())
    }

    /// The text, without what is empty at its end; `None` if nothing is left.
    pub(crate) fn done(mut self) -> Option<Text> {
        let long = self.own.text.trim_end().len();
        while self.own.text.len() > long {
            self.own.text.pop();
        }
        while self.own.marks.last().is_some_and(|own| own.from >= long) {
            self.own.marks.pop();
        }
        if let Some(last) = self.own.marks.last_mut() {
            last.until = last.until.min(long);
        }
        (!self.own.text.trim_start().is_empty()).then_some(self.own)
    }
}
