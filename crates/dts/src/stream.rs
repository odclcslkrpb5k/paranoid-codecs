//! Where in a stream frames begin and end.

use crate::bits::Bits;
use crate::forms::Form;
use crate::head::{Head, MARK};
use crate::{OutOfMemory, aligned, substream};
use std::ops::Range;

/// Bytes that say how long a frame of any kind is, in every form.
const HEAD: usize = 24;

/// Bytes that were given, and where the next frame is looked for.
#[derive(Clone, Debug)]
pub(crate) struct Stream {
    bytes: Vec<u8>,
    from: usize,
    /// How many bytes came before those that are kept.
    before: u64,
    is_last: bool,
    /// A frame ended where the next one is looked for.
    is_known: bool,
}

/// A frame: where it is, how its bytes are stored, and how many came before it.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub(crate) bytes: Range<usize>,
    pub(crate) form: Form,
    pub(crate) at: u64,
}

/// Where a frame ends.
enum End {
    At(usize),
    /// Nowhere: it is none.
    None,
    /// That is told by bytes that are not there yet.
    Unknown,
}

/// The parts of a frame, which begin with a mark each.
#[derive(Clone, Copy)]
enum Kind {
    Core(usize),
    /// How long it is, and its number: those of a frame are in the order of theirs, and the first need not be 0.
    More(usize, u32),
}

/// What begins here, and how many bytes it has as they are given.
fn kind(data: &[u8], form: Form) -> Option<Kind> {
    let mut head = [0; HEAD];
    if form == Form::Plain {
        head = *data.first_chunk()?;
    } else {
        form.write(data.first_chunk::<HEAD>()?, &mut head);
    }
    let mut bits = Bits::new(&head);
    match bits.next() {
        MARK => Head::read(&mut bits).map(|own| Kind::Core(form.given(own.size))),
        substream::MARK => {
            let (size, number) = substream::size(&head)?;
            Some(Kind::More(form.given(size), number))
        }
        _ => None,
    }
}

impl Stream {
    pub(crate) const fn new() -> Self {
        Self { bytes: Vec::new(), from: 0, before: 0, is_last: false, is_known: false }
    }

    pub(crate) fn reset(&mut self) {
        self.bytes.clear();
        (self.from, self.before, self.is_last, self.is_known) = (0, 0, false, false);
    }

    pub(crate) fn finish(&mut self) {
        self.is_last = true;
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        let all = self.bytes.len();
        let from = self.from.min(all);
        self.bytes.copy_within(from.., 0);
        self.bytes.truncate(all.saturating_sub(from));
        self.before = self.before.saturating_add(u64::try_from(from).unwrap_or(u64::MAX));
        self.from = 0;
        self.bytes.try_reserve(bytes.len()).map_err(|_unavailable| OutOfMemory)?;
        self.bytes.extend_from_slice(bytes);
        self.is_last = false;
        Ok(())
    }

    pub(crate) fn of(&self, found: &Found) -> &[u8] {
        self.bytes.get(found.bytes.clone()).unwrap_or_default()
    }

    /// The next frame of which all bytes are there, or `None` if more are needed.
    pub(crate) fn next(&mut self) -> Option<Found> {
        loop {
            let rest = self.bytes.get(self.from..).unwrap_or_default();
            if rest.len() < HEAD {
                return None;
            }
            let own = Form::of(rest).and_then(|form| Some((form, kind(rest, form)?)));
            let Some((form, own)) = own else {
                self.skip();
                continue;
            };
            let end = match self.end(rest, form, own) {
                End::At(end) => end,
                End::None => {
                    self.skip();
                    continue;
                }
                End::Unknown => return None,
            };
            let at = self.before.saturating_add(u64::try_from(self.from).unwrap_or(u64::MAX));
            let bytes = self.from..self.from.saturating_add(end);
            self.from = bytes.end;
            self.is_known = true;
            return Some(Found { bytes, form, at });
        }
    }

    /// Goes to the next byte that a frame can begin at.
    fn skip(&mut self) {
        let rest = self.bytes.get(self.from..).unwrap_or_default();
        let next = rest.iter().skip(1).position(|own| Form::can_begin(*own));
        self.from = self.from.saturating_add(next.map_or(rest.len(), |own| own.saturating_add(1)));
        self.is_known = false;
    }

    /// Where the frame ends that begins with something. (What is cut off at the end of a stream is none.)
    fn end(&self, rest: &[u8], form: Form, first: Kind) -> End {
        let (mut end, mut last) = match first {
            Kind::Core(size) => (size, None),
            Kind::More(size, number) => (size, Some(number)),
        };
        let mut is_known = self.is_known;
        loop {
            if rest.len() < end {
                return if self.is_last { End::None } else { End::Unknown };
            }
            let next = aligned(end);
            let [now, after] = [end, next].map(|own| rest.get(own..).unwrap_or_default());
            if after.len() < HEAD && !self.is_last {
                return End::Unknown;
            }
            // (One whose number is no higher than that of the one before is of the next frame.)
            match kind(after, form) {
                Some(Kind::More(size, number)) if last.is_none_or(|last| number > last) => {
                    end = next.saturating_add(size);
                    (is_known, last) = (true, Some(number));
                }
                // Where none came before, what follows has to be one as well, as sound can look like one.
                own => {
                    let is_end = self.is_last && after.is_empty();
                    let is_one = is_known || is_end || own.is_some() || kind(now, form).is_some();
                    return if is_one { End::At(end) } else { End::None };
                }
            }
        }
    }
}
