//! Where the pictures of an MPEG-1 or MPEG-2 stream begin and end, and when each is shown (ITU-T H.262, §6).

use crate::packets::Piece;

/// Start codes (H.262, Table 6-1): of a picture, of the last slice, of a sequence, of what is added to a header, and of a group.
const PICTURE: u8 = 0x00;
const LAST_SLICE: u8 = 0xAF;
const SEQUENCE: u8 = 0xB3;
const EXTENSION: u8 = 0xB5;
const GROUP: u8 = 0xB8;

/// Pictures a second for each code (H.262, Table 6-4).
const RATES: [(u32, u32); 8] =
    [(24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1), (50, 1), (60000, 1001), (60, 1)];
/// Half as many as there are units of time in a second, 90,000: a field is half of a picture.
pub(crate) const HALF_SECOND: u64 = 45_000;
/// How many of the last pieces are known: a start code that ends in one can begin three before it, if they have a byte each.
const PIECES: usize = 5;

/// What a sample is, as the index has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Own {
    /// Where its first byte is in the file, and how many of its bytes come from there on without anything between.
    pub(crate) at: u64,
    pub(crate) left: u32,
    /// How many bytes it has, and over how many of the file they are strewn.
    pub(crate) long: u32,
    pub(crate) span: u32,
    pub(crate) shown: i64,
    pub(crate) begins: bool,
}

/// A picture that was found, which is of the group of the one before it, or not.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found {
    pub(crate) own: Own,
    /// Other pictures are made of it: so it is shown after those that follow it and are not.
    pub(crate) is_anchor: bool,
    /// When it is shown, as it says.
    pub(crate) time: Option<u64>,
    /// For how many fields' time, and how long two of them are: so many seconds, over so many.
    pub(crate) fields: u32,
    pub(crate) rate: (u32, u32),
}

/// What sequence headers say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Sequence {
    pub(crate) size: (u32, u32),
    pub(crate) rate: (u32, u32),
    pub(crate) is_two: bool,
    is_progressive: bool,
}

/// A piece of the stream: the place of its first byte in the stream and in the file, and its bytes.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    from: u64,
    at: u64,
    size: u64,
}

/// Where something begins: in the stream, and in the file, with how many bytes there are from there on in one piece; and where
/// in the file that ends which is before it.
#[derive(Debug, Clone, Copy)]
struct Mark {
    from: u64,
    at: u64,
    left: u64,
    before: u64,
}

/// The picture that is being read.
#[derive(Debug, Clone, Copy)]
struct Open {
    mark: Mark,
    /// I, P, B or D, as the header has it: 1 to 4; and which lines it has: 1, 2, or 3 for both.
    kind: u8,
    lines: u8,
    /// Both fields are there.
    is_pair: bool,
    /// The first field is shown again.
    is_repeated: bool,
    time: Option<u64>,
    /// What the last header before it says: one that comes later is of others.
    sequence: Option<Sequence>,
}

/// Looks for pictures in the bytes of a stream.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    /// How many bytes of the stream were seen, and the last four of them.
    seen: u64,
    last: u32,
    /// The start code after which bytes are wanted, and those that have come.
    code: u8,
    after: [u8; 8],
    count: usize,
    pieces: [Place; PIECES],
    /// The time of the last piece that has one, and where in the stream it begins; and of the one before.
    times: [Option<(u64, u64)>; 2],
    sequence: Option<Sequence>,
    /// Where the headers begin of the picture that comes, if some have.
    mark: Option<Mark>,
    /// One of a sequence or a group is among them.
    is_headed: bool,
    /// The picture whose slices are awaited, and the one that is read.
    next: Option<Open>,
    open: Option<Open>,
    /// It began anywhere: which of two fields comes first is not known yet.
    is_adrift: bool,
}

impl Scan {
    /// From anywhere on in a stream, of which this header is known.
    pub(crate) fn within(sequence: Option<Sequence>) -> Self {
        Self { sequence, is_adrift: true, ..Self::default() }
    }

    /// The next bytes are those of a piece.
    pub(crate) fn piece(&mut self, own: Piece) {
        let [_, others @ ..] = self.pieces;
        let last = Place { from: self.seen, at: own.at, size: own.size };
        let mut all = others.iter().copied().chain([last]);
        self.pieces = std::array::from_fn(|_| all.next().unwrap_or_default());
        if let Some(time) = own.time {
            self.times = [self.times[1], Some((self.seen, time))];
        }
    }

    /// Reads bytes, and tells of each picture that ends in them.
    pub(crate) fn bytes<E>(
        &mut self,
        bytes: &[u8],
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut rest = bytes;
        while let Some((&own, after)) = rest.split_first() {
            // (Within slices nothing is of use but start codes: whose third byte is 1, after two that are 0.)
            if self.count >= self.after.len() && self.last & 0xFF > 0 && self.last & 0xFF_FFFF > 1 {
                let skip = clear(rest);
                if skip > 0 {
                    let (own, after) = rest.split_at_checked(skip).unwrap_or((rest, &[]));
                    let last = own.last_chunk().copied().unwrap_or([1; 4]);
                    self.last = u32::from_be_bytes(last);
                    self.seen = self.seen.saturating_add(crate::distance(own, &[]));
                    rest = after;
                    continue;
                }
            }
            rest = after;
            self.seen = self.seen.saturating_add(1);
            self.last = self.last.wrapping_shl(8) | u32::from(own);
            if self.last.wrapping_shr(8) == 1 {
                self.header();
                self.start(own, found)?;
                continue;
            }
            if let Some(slot) = self.after.get_mut(self.count) {
                *slot = own;
                self.count = self.count.saturating_add(1);
                if self.count == self.after.len() {
                    self.header();
                }
            }
        }
        Ok(())
    }

    /// A start code was read, its last byte being `code`.
    fn start<E>(
        &mut self,
        code: u8,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        (self.code, self.count, self.after) = (code, 0, [0; 8]);
        match code {
            SEQUENCE | GROUP | PICTURE => {
                if self.mark.is_none() {
                    self.mark = self.mark(self.seen.saturating_sub(4));
                }
                if code != PICTURE {
                    self.is_headed = true;
                    self.next = None;
                }
            }
            1..=LAST_SLICE => {
                // (What follows is only looked through.)
                self.count = self.after.len();
                let Some(next) = self.next.take() else { return Ok(()) };
                self.mark = None;
                // (Where a group or a sequence begins, so does a picture.)
                let is_headed = std::mem::replace(&mut self.is_headed, false);
                self.is_adrift &= !is_headed && next.lines != 3;
                if self.is_adrift {
                    return Ok(());
                }
                if let Some(own) = self.open.as_mut().filter(|own| {
                    !is_headed && !own.is_pair && matches!((own.lines, next.lines), (1, 2) | (2, 1))
                }) {
                    own.is_pair = true;
                    return Ok(());
                }
                self.close(next.mark.from, next.mark.before, found)?;
                self.open = Some(next);
            }
            _ => {}
        }
        Ok(())
    }

    /// Where the byte of the stream is with this number: one of the last few.
    fn mark(&self, from: u64) -> Option<Mark> {
        let mut before = None;
        for own in &self.pieces {
            let into = from.checked_sub(own.from)?;
            if let Some(left) = own.size.checked_sub(into).filter(|left| *left > 0) {
                let at = own.at.saturating_add(into);
                let before = before.filter(|_| into == 0).unwrap_or(at);
                return Some(Mark { from, at, left, before });
            }
            before = Some(own.at.saturating_add(own.size));
        }
        None
    }

    /// Looks at what came after the last start code: all that is wanted of it, or fewer bytes, up to the next.
    fn header(&mut self) {
        let [first, own @ ..] = self.after;
        let [a, b, c, _, d, ..] = own;
        let code = std::mem::replace(&mut self.code, 1);
        match code {
            SEQUENCE if self.count >= 4 => {
                let wide = u32::from(first).wrapping_shl(4) | u32::from(a.wrapping_shr(4));
                let high = u32::from(a & 15).wrapping_shl(8) | u32::from(b);
                let rate = usize::from(c & 15).checked_sub(1).and_then(|code| RATES.get(code));
                self.sequence = Some(Sequence {
                    size: (wide, high),
                    rate: rate.copied().unwrap_or((25, 1)),
                    is_two: false,
                    is_progressive: true,
                });
            }
            PICTURE if self.count >= 2 => {
                let Some(mark) = self.mark else { return };
                // (That of the last piece that began before it: and none is of use to a later one.)
                let mut time = None;
                for own in &mut self.times {
                    if let Some((_, own)) = own.take_if(|own| own.0 <= mark.from) {
                        time = Some(own);
                    }
                }
                self.next = Some(Open {
                    mark,
                    kind: a.wrapping_shr(3) & 7,
                    lines: 3,
                    is_pair: false,
                    is_repeated: false,
                    time,
                    sequence: self.sequence,
                });
            }
            EXTENSION if first.wrapping_shr(4) == 1 && self.count >= 6 => {
                let Some(own) = &mut self.sequence else { return };
                own.is_two = true;
                own.is_progressive = a & 8 != 0;
                let more = [(a & 1).wrapping_shl(1) | b.wrapping_shr(7), b.wrapping_shr(5) & 3];
                let [wide, high] = more.map(|own| u32::from(own).wrapping_shl(12));
                own.size = (own.size.0 & 0xFFF | wide, own.size.1 & 0xFFF | high);
                let by = (d.wrapping_shr(5) & 3).wrapping_add(1);
                let over = (d & 31).wrapping_add(1);
                own.rate.0 = own.rate.0.saturating_mul(by.into());
                own.rate.1 = own.rate.1.saturating_mul(over.into());
            }
            EXTENSION if first.wrapping_shr(4) == 8 && self.count >= 4 => {
                let Some(own) = &mut self.next else { return };
                own.lines = if matches!(b & 3, 0) { 3 } else { b & 3 };
                own.is_repeated = c & 2 != 0;
            }
            _ => {}
        }
    }

    /// The picture that is read ends before this byte of the stream, and there in the file.
    fn close<E>(
        &mut self,
        to: u64,
        end: u64,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        let Some(own) = self.open.take() else { return Ok(()) };
        let Some(sequence) = own.sequence else { return Ok(()) };
        let fields = match (own.lines, sequence.is_progressive, own.is_repeated) {
            (3, _, false) => 2,
            // (Of films that have no fields all of it is shown again. How often, if more than once, is not looked at.)
            (3, true, true) => 4,
            (3, false, true) => 3,
            _ if own.is_pair => 2,
            _ => 1,
        };
        let small = |own: u64| u32::try_from(own).unwrap_or(u32::MAX);
        let long = to.saturating_sub(own.mark.from);
        let one = Own {
            at: own.mark.at,
            left: small(own.mark.left.min(long)),
            long: small(long),
            span: small(end.saturating_sub(own.mark.at)),
            shown: 0,
            begins: own.kind == 1 || own.kind == 4,
        };
        let is_anchor = own.kind != 3;
        found(Found { own: one, is_anchor, time: own.time, fields, rate: sequence.rate }, sequence)
    }

    /// The stream ends.
    pub(crate) fn end<E>(
        &mut self,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        // (Not where a piece ends that is cut off with the file.)
        let last =
            self.pieces.last().map(|own| own.at.saturating_add(self.seen.saturating_sub(own.from)));
        self.close(self.seen, last.unwrap_or(0), found)
    }
}

/// How many bytes can be passed over, as no start code ends in them or in the three after them.
fn clear(bytes: &[u8]) -> usize {
    let mut at = 0usize;
    while let Some(&[_, _, third, _]) = bytes.get(at..).and_then(|own| own.first_chunk()) {
        if third <= 1 {
            break;
        }
        at = at.saturating_add(3);
    }
    at
}
