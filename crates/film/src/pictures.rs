//! Where the pictures of an MPEG-1 or MPEG-2 stream begin and end, and when each is shown (ITU-T H.262, §6); and those of MPEG-4 Part 2 and VC-1.

use crate::older::{Part, Told, WANTED, What};
use crate::packets::Piece;
use crate::tape::{Mark, Tape, clear};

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

impl Own {
    /// What begins there, and ends before `to` in the stream, and at `end` in the file.
    pub(crate) fn new(mark: Mark, (to, end): (u64, u64), begins: bool) -> Self {
        let small = |own: u64| u32::try_from(own).unwrap_or(u32::MAX);
        let long = to.saturating_sub(mark.from);
        Self {
            at: mark.at,
            left: small(mark.left.min(long)),
            long: small(long),
            span: small(end.saturating_sub(mark.at)),
            shown: 0,
            begins,
        }
    }
}

/// What tells when a picture is shown among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Other pictures are made of it: so it is shown after those that follow it and are not.
    Anchor,
    /// It is not such a one, and shown as it comes.
    Within,
    /// They are shown in the order of these numbers; so many can come before one, and be shown after it.
    #[cfg_attr(
        not(any(feature = "h264", feature = "hevc")),
        expect(dead_code, reason = "only H.264 and HEVC have it")
    )]
    Told { turn: i64, late: usize },
}

/// A picture that was found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found {
    pub(crate) own: Own,
    pub(crate) turn: Turn,
    /// [`Own::shown`] is known.
    pub(crate) is_timed: bool,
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
    pub(crate) is_progressive: bool,
    /// Of VC-1: what its pictures' headers have.
    pub(crate) marks: u8,
}

impl Sequence {
    /// What a stream of H.264 or HEVC says of itself.
    #[cfg_attr(
        not(any(feature = "h264", feature = "hevc")),
        expect(dead_code, reason = "only H.264 and HEVC have it")
    )]
    pub(crate) fn coded(size: (u32, u32), rate: (u32, u32)) -> Self {
        Self { size, rate, is_two: false, is_progressive: true, marks: 0 }
    }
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
    /// Of the codecs that say it in other words.
    told: Option<Told>,
    time: Option<u64>,
    /// What the last header before it says: one that comes later is of others.
    sequence: Option<Sequence>,
}

/// Headers that are longer are not kept: what MPEG-2 has with four tables of weights and a few words of the maker's is not 400 bytes long.
const LONGEST: usize = 1024;

/// The first headers of a stream, with which a codec can be set up that begins further on.
#[derive(Debug, Default)]
enum Heads {
    /// None has come yet.
    #[default]
    Awaited,
    /// They are being read.
    Coming(Vec<u8>),
    /// There are no more, or none that are kept.
    All(Vec<u8>),
}

impl Heads {
    /// Adds bytes to those that are being read. (Without memory for them there are none, and the film is read all the same.)
    fn add(&mut self, own: &[u8]) {
        let Self::Coming(all) = self else { return };
        let long = all.len().saturating_add(own.len());
        if long > LONGEST || all.try_reserve(own.len()).is_err() {
            *self = Self::All(Vec::new());
            return;
        }
        all.extend_from_slice(own);
    }

    /// A start code has come, whose bytes are the last that were added: of a header, of a picture, or of something else.
    fn start(&mut self, code: u8, is_head: bool, is_picture: bool) {
        match self {
            Self::Awaited if is_head => {
                *self = Self::Coming(Vec::new());
                self.add(&[0, 0, 1, code]);
            }
            Self::Coming(all) if is_picture => {
                all.truncate(all.len().saturating_sub(4));
                *self = Self::All(std::mem::take(all));
            }
            Self::Awaited | Self::Coming(_) | Self::All(_) => {}
        }
    }
}

/// Looks for pictures in the bytes of a stream.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    what: What,
    tape: Tape,
    /// The last four bytes.
    last: u32,
    /// The start code after which bytes are wanted, and those that have come.
    code: u8,
    after: [u8; WANTED],
    count: usize,
    sequence: Option<Sequence>,
    heads: Heads,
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
    pub(crate) fn within(what: What, sequence: Option<Sequence>) -> Self {
        let heads = Heads::All(Vec::new());
        Self { what, sequence, heads, is_adrift: true, ..Self::default() }
    }

    pub(crate) fn new(what: What) -> Self {
        Self { what, ..Self::default() }
    }

    /// The first headers, from a sequence's on and up to the first picture: none if there were none before it.
    pub(crate) fn heads(&self) -> &[u8] {
        if let Heads::All(own) = &self.heads { own } else { &[] }
    }

    /// How many bytes after a start code are looked at.
    fn most(&self) -> usize {
        if self.what == What::Mpeg { 8 } else { WANTED }
    }

    /// The next bytes are those of a piece.
    pub(crate) fn piece(&mut self, own: Piece) {
        self.tape.piece(own);
    }

    /// Reads bytes, and tells of each picture that ends in them.
    pub(crate) fn bytes<E>(
        &mut self,
        bytes: &[u8],
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        let most = self.most();
        let mut rest = bytes;
        while let Some((&own, after)) = rest.split_first() {
            // (Within slices nothing is of use but start codes: whose third byte is 1, after two that are 0.)
            if self.count >= most && self.last & 0xFF > 0 && self.last & 0xFF_FFFF > 1 {
                let skip = clear(rest);
                if skip > 0 {
                    let (own, after) = rest.split_at_checked(skip).unwrap_or((rest, &[]));
                    let last = own.last_chunk().copied().unwrap_or([1; 4]);
                    self.last = u32::from_be_bytes(last);
                    self.heads.add(own);
                    self.tape.seen = self.tape.seen.saturating_add(crate::distance(own, &[]));
                    rest = after;
                    continue;
                }
            }
            rest = after;
            self.tape.seen = self.tape.seen.saturating_add(1);
            self.last = self.last.wrapping_shl(8) | u32::from(own);
            self.heads.add(&[own]);
            if self.last.wrapping_shr(8) == 1 {
                self.header();
                self.start(own, found)?;
                continue;
            }
            if self.count < most
                && let Some(slot) = self.after.get_mut(self.count)
            {
                *slot = own;
                self.count = self.count.saturating_add(1);
                if self.count == most {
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
        (self.code, self.count, self.after) = (code, 0, [0; WANTED]);
        let (is_head, is_picture) = match self.what {
            What::Mpeg => (code == SEQUENCE, matches!(code, GROUP | PICTURE | 1..=LAST_SLICE)),
            what @ (What::Mpeg4 | What::Vc1) => {
                (what.part(code) == Part::Head, what.part(code) == Part::Picture)
            }
        };
        self.heads.start(code, is_head, is_picture);
        if self.what != What::Mpeg {
            return self.start_other(found);
        }
        match code {
            SEQUENCE | GROUP | PICTURE => {
                if self.mark.is_none() {
                    self.mark = self.tape.mark(self.tape.seen.saturating_sub(4));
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

    /// The same of the other codecs, whose pictures need no slices to be such.
    fn start_other<E>(
        &mut self,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        let part = self.what.part(self.code);
        if part == Part::Other {
            // (What follows is only looked through.)
            self.count = self.after.len();
            return Ok(());
        }
        if self.mark.is_none() {
            self.mark = self.tape.mark(self.tape.seen.saturating_sub(4));
        }
        if part == Part::Picture
            && let Some(mark) = self.mark.take()
        {
            self.close(mark.from, mark.before, found)?;
            // (What it is comes in its first bytes.)
            self.next = Some(Open {
                mark,
                kind: 0,
                lines: 3,
                is_pair: false,
                is_repeated: false,
                told: None,
                time: self.tape.time(mark.from),
                sequence: self.sequence,
            });
        }
        Ok(())
    }

    /// Looks at what came after a start code of those.
    fn header_other(&mut self) {
        let own = self.after.get(..self.count).unwrap_or_default();
        let code = std::mem::replace(&mut self.code, 0xFF);
        match self.what.part(code) {
            Part::Head => {
                if let Some(own) = self.what.head(code, own) {
                    self.sequence = Some(own);
                }
            }
            Part::Picture => {
                let Some(next) = self.next.take() else { return };
                let told = next.sequence.and_then(|sequence| self.what.picture(own, sequence));
                self.open = told.map(|told| Open { told: Some(told), ..next });
            }
            Part::Other => {}
        }
    }

    /// Looks at what came after the last start code: all that is wanted of it, or fewer bytes, up to the next.
    fn header(&mut self) {
        if self.what != What::Mpeg {
            return self.header_other();
        }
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
                    marks: 0,
                });
            }
            PICTURE if self.count >= 2 => {
                let Some(mark) = self.mark else { return };
                let time = self.tape.time(mark.from);
                self.next = Some(Open {
                    mark,
                    kind: a.wrapping_shr(3) & 7,
                    lines: 3,
                    is_pair: false,
                    is_repeated: false,
                    told: None,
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
            _ if own.told.is_some() => own.told.map_or(2, |own| own.fields),
            (3, _, false) => 2,
            // (Of films that have no fields all of it is shown again. How often, if more than once, is not looked at.)
            (3, true, true) => 4,
            (3, false, true) => 3,
            _ if own.is_pair => 2,
            _ => 1,
        };
        let begins = own.told.map_or(own.kind == 1 || own.kind == 4, |own| own.begins);
        let is_anchor = own.told.map_or(own.kind != 3, |own| own.is_anchor);
        let one = Own::new(own.mark, (to, end), begins);
        let turn = if is_anchor { Turn::Anchor } else { Turn::Within };
        let (time, rate) = (own.time, sequence.rate);
        found(Found { own: one, turn, is_timed: false, time, fields, rate }, sequence)
    }

    /// The stream ends.
    pub(crate) fn end<E>(
        &mut self,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), E>,
    ) -> Result<(), E> {
        // (Its last picture may have fewer bytes than are looked at.)
        self.header();
        self.close(self.tape.seen, self.tape.end(), found)
    }
}
