//! Files of subtitles: SRT, `WebVTT`, and ASS or SSA.

use crate::ass::{Line, Script};
use crate::cut::{after, cut, lines, number, times};
use crate::{Cue, Error, Form, Letters, Limits, Place, Text, letters, reserve, tags};

/// The subtitles of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct File {
    pub form: Form,
    /// By when they begin.
    pub cues: Vec<Cue>,
    /// How its letters were read, and whether that was guessed: then someone who sees that they are wrong can name others.
    pub letters: Letters,
    pub is_guess: bool,
    /// Cues that make no sense, end before they begin, or are more than are allowed.
    pub left_out: usize,
}

/// Where a cue of `WebVTT` is shown, by its settings: `line:0`, `line:-1` or `line:10%`.
pub(crate) fn settings(own: &str) -> Place {
    let mut rest = Some(own);
    while let Some(own) = rest {
        let (one, more) = cut(own, b' ');
        rest = more;
        let Some(own) = after(one.trim(), "line:") else { continue };
        let Some((all, _, more)) = number(own, 4) else { return Place::Bottom };
        let more = number(more.strip_prefix('.').unwrap_or(more), 9).map_or(more, |own| own.2);
        // (There are some 15 lines.)
        let part =
            if more.starts_with('%') { all } else { all.saturating_mul(100).wrapping_div(15) };
        return match part {
            0..34 => Place::Top,
            34..67 => Place::Middle,
            _ => Place::Bottom,
        };
    }
    Place::Bottom
}

impl File {
    fn push(
        &mut self,
        from: u64,
        until: u64,
        text: Option<Text>,
        limits: &mut Limits,
    ) -> Result<(), Error> {
        let Some(text) = text else { return Ok(()) };
        let marks = text.marks.capacity().saturating_mul(size_of::<crate::Mark>());
        let size = text.text.capacity().saturating_add(marks).saturating_add(size_of::<Cue>());
        let left = limits
            .memory
            .checked_sub(size)
            .filter(|_| until > from && self.cues.len() < limits.cues);
        let Some(left) = left else {
            self.left_out = self.left_out.saturating_add(1);
            return Ok(());
        };
        limits.memory = left;
        reserve(&mut self.cues)?;
        self.cues.push(Cue { from, until, text });
        Ok(())
    }

    /// Reads a file: which kind it is, is seen by what is in it. `named` says which letters it has, unless it says so itself.
    ///
    /// # Errors
    ///
    /// If there are no subtitles in it that are known here, if it is larger than allowed, or if there is no memory.
    pub fn read(bytes: &[u8], named: Option<Letters>, mut limits: Limits) -> Result<Self, Error> {
        if bytes.len() > limits.bytes {
            return Err(Error::TooLarge);
        }
        let (text, letters, is_guess) = letters::read(bytes, named)?;
        let mut own = Self { form: Form::Srt, cues: Vec::new(), letters, is_guess, left_out: 0 };
        let first = lines(&text).find(|own| !own.trim().is_empty()).unwrap_or("").trim_start();
        let is_ass = first.starts_with('[')
            && lines(&text).any(|own| after(own.trim_start(), "dialogue:").is_some());
        if first.starts_with("WEBVTT") {
            own.form = Form::WebVtt;
            own.blocks(&text, &mut limits)?;
        } else if is_ass {
            own.form = Form::Ass;
            own.script(&text, &mut limits)?;
        } else {
            own.blocks(&text, &mut limits)?;
        }
        if own.cues.is_empty() && own.form == Form::Srt {
            return Err(Error::Unknown);
        }
        own.sort()?;
        Ok(own)
    }

    fn script(&mut self, text: &str, limits: &mut Limits) -> Result<(), Error> {
        let mut script = Script::new();
        script.styles(text)?;
        for line in lines(text) {
            match script.line(line) {
                Line::Event(from, until, style, text) => {
                    self.push(from, until, script.text(style, text)?, limits)?;
                }
                Line::Broken => self.left_out = self.left_out.saturating_add(1),
                Line::Other => {}
            }
        }
        Ok(())
    }

    /// SRT and `WebVTT`: a line with times, and lines of text. In `WebVTT` they end with an empty line; in SRT, whose writers care less, with the number
    /// before the next times.
    fn blocks(&mut self, text: &str, limits: &mut Limits) -> Result<(), Error> {
        let is_srt = self.form == Form::Srt;
        // The cue that is read, and where its text begins and ends.
        let mut open: Option<(u64, u64, Place, usize)> = None;
        let mut end = 0usize;
        // The last line, if it may be the number of the next: where it began, and whether one is before it that is not empty.
        let mut last: Option<usize> = None;
        let mut was_empty = true;
        let all = text.len();
        let begin = text.as_ptr().addr();
        for line in lines(text) {
            // (Lines are parts of the text, so this is where it lies.)
            let at = line.as_ptr().addr().saturating_sub(begin);
            let after = at.saturating_add(line.len()).min(all);
            if let Some((from, until, more)) = line.contains("->").then(|| times(line)).flatten() {
                let end = last.unwrap_or(end);
                self.close(text, open.take(), end, limits)?;
                let place = if is_srt { Place::Bottom } else { settings(more) };
                open = Some((from, until, place, after));
                (last, was_empty) = (None, false);
            } else if line.trim().is_empty() {
                if !is_srt {
                    self.close(text, open.take(), at, limits)?;
                }
                (last, was_empty) = (None, true);
            } else {
                let is_number = line.trim().bytes().all(|own| own.is_ascii_digit());
                last = (is_number && was_empty).then_some(at);
                was_empty = false;
            }
            end = after;
        }
        self.close(text, open.take(), end, limits)
    }

    fn close(
        &mut self,
        text: &str,
        open: Option<(u64, u64, Place, usize)>,
        end: usize,
        limits: &mut Limits,
    ) -> Result<(), Error> {
        let Some((from, until, place, begin)) = open else { return Ok(()) };
        let own = tags::read(lines(text.get(begin..end).unwrap_or("")), place)?;
        self.push(from, until, own, limits)
    }

    /// Puts them in the order in which they begin; those that begin together stay as they were.
    fn sort(&mut self) -> Result<(), Error> {
        let count = self.cues.len();
        if self.cues.is_sorted_by_key(|own| own.from) {
            return Ok(());
        }
        // Runs that are in order, of 1, then 2, 4 and so on, are put together two by two.
        let (mut one, mut other) = (Vec::new(), Vec::new());
        for own in [&mut one, &mut other] {
            own.try_reserve_exact(count).map_err(|_unavailable| Error::OutOfMemory)?;
        }
        one.extend(self.cues.drain(..).map(Some));
        let mut long = 1usize;
        while long < count {
            for own in one.chunks_mut(long.saturating_mul(2).max(1)) {
                // (The last run may have no other, and go on by itself.)
                let middle = long.min(own.len());
                let (left, right) = own.split_at_mut_checked(middle).unwrap_or_default();
                let (mut left, mut right) =
                    (left.iter_mut().peekable(), right.iter_mut().peekable());
                loop {
                    let from = |own: Option<&&mut Option<Cue>>| {
                        own.and_then(|own| own.as_ref()).map(|own| own.from)
                    };
                    let next = match (from(left.peek()), from(right.peek())) {
                        (Some(one), Some(other)) if other < one => right.next(),
                        (Some(_), _) => left.next(),
                        (None, _) => right.next(),
                    };
                    let Some(next) = next else { break };
                    other.push(next.take());
                }
            }
            one.clear();
            std::mem::swap(&mut one, &mut other);
            long = long.saturating_mul(2);
        }
        self.cues.extend(one.into_iter().flatten());
        Ok(())
    }
}
