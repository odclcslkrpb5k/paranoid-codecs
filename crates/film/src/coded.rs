//! Where the pictures of an H.264 stream begin and end, and when each is shown (ITU-T H.264, Annex B and §7.4.1.2.3). What the
//! headers say is read by the codec itself, so that both go by the same pictures.

use crate::Error;
use crate::packets::Piece;
use crate::pictures::{Found, Own, Sequence, Turn};
use crate::tape::{Mark, Tape, clear};
use paranoid_h264::{Head, Heads, Unit};

/// Pictures a second where the film does not say.
const RATE: (u32, u32) = (25, 1);

/// The picture that is read: where it begins, and when it is shown, as it says.
#[derive(Debug, Clone, Copy)]
struct Open {
    mark: Mark,
    time: Option<u64>,
}

/// Looks for pictures in the bytes of a stream.
#[derive(Debug, Default)]
pub(crate) struct Units {
    tape: Tape,
    /// The last eight bytes.
    last: u64,
    heads: Heads,
    /// The beginning of the unit that is read, and where it begins; `None` once it was looked at.
    unit: Vec<u8>,
    begins: Option<Mark>,
    /// Where that begins which is said before the next picture.
    said: Option<Mark>,
    open: Option<Open>,
}

impl Units {
    #[expect(clippy::unnecessary_wraps, reason = "in a build without H.264 there is none")]
    pub(crate) fn new() -> Option<Self> {
        Some(Self::default())
    }

    /// From anywhere on in the same stream, whose parameters are known.
    pub(crate) fn again(&self) -> Result<Self, Error> {
        let heads = self.heads.again().map_err(|_unavailable| Error::OutOfMemory)?;
        Ok(Self { heads, ..Self::default() })
    }

    /// About how many bytes the parameters take that were told.
    pub(crate) fn held(&self) -> usize {
        self.heads.held()
    }

    /// The next bytes are those of a piece.
    pub(crate) fn piece(&mut self, own: Piece) {
        self.tape.piece(own);
    }

    /// Reads bytes, and tells of each picture that ends in them.
    pub(crate) fn bytes(
        &mut self,
        bytes: &[u8],
        found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut rest = bytes;
        while let Some((&own, after)) = rest.split_first() {
            if self.begins.is_none() && self.last & 0xFF > 0 && self.last & 0xFF_FFFF > 1 {
                let skip = clear(rest);
                if skip > 0 {
                    let (own, after) = rest.split_at_checked(skip).unwrap_or((rest, &[]));
                    // (Of what is passed over only the last three can be the beginning of a code.)
                    let last = own.last_chunk::<3>().copied().unwrap_or([1; 3]);
                    self.last = last.iter().fold(1, |all, own| all << 8 | u64::from(*own));
                    self.tape.seen = self.tape.seen.saturating_add(crate::distance(own, &[]));
                    rest = after;
                    continue;
                }
            }
            rest = after;
            self.tape.seen = self.tape.seen.saturating_add(1);
            self.last = self.last.wrapping_shl(8) | u64::from(own);
            if self.last.wrapping_shr(8) & 0xFF_FFFF == 1 {
                // (Three bytes of it were taken for the last unit's; and one more zero before them is of the code.)
                let whole = self.unit.len().saturating_sub(3);
                self.unit.truncate(whole);
                self.look(false, found)?;
                let from = self.tape.seen.saturating_sub(4);
                let more = from.checked_sub(1).filter(|_| self.last.to_be_bytes()[3] == 0);
                self.unit.clear();
                self.begins = self.tape.mark(more.unwrap_or(from));
            }
            if self.begins.is_some() {
                self.unit.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                self.unit.push(own);
                // (As many more as may be the next code, which are not looked at.)
                if self.unit.len() >= Heads::WANTED.saturating_add(3) {
                    self.look(true, found)?;
                }
            }
        }
        Ok(())
    }

    /// Looks at the unit that is read, or its beginning.
    fn look(
        &mut self,
        is_cut: bool,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let Some(mark) = self.begins.take() else { return Ok(()) };
        let few = self.unit.get(..Heads::WANTED).unwrap_or(&self.unit);
        let is_cut = is_cut || few.len() < self.unit.len();
        let own = self.heads.unit(few, is_cut).map_err(|_unavailable| Error::OutOfMemory)?;
        match own {
            Unit::Before => self.said = self.said.or(Some(mark)),
            Unit::Within => {
                // (What time was told of it is that of a second field.)
                self.said = None;
                let _of_a_field = self.tape.time(mark.from);
            }
            Unit::Begins => {
                let mark = self.said.take().unwrap_or(mark);
                self.close(mark.from, mark.before, found)?;
                self.open = Some(Open { mark, time: self.tape.time(mark.from) });
            }
        }
        Ok(())
    }

    /// The picture that was read ends before this byte of the stream, and there in the file.
    fn close(
        &mut self,
        to: u64,
        end: u64,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let (Some(head), Some(own)) = (self.heads.ended(), self.open.take()) else {
            return Ok(());
        };
        let Head { turn, begins, is_field, info, late, .. } = head;
        let own_place = Own::new(own.mark, (to, end), begins);
        let rate = info.rate.filter(|own| own.0 > 0 && own.1 > 0).unwrap_or(RATE);
        let fields = if is_field { 1 } else { 2 };
        let turn = Turn::Told { turn, late: late.into() };
        let sequence = Sequence::coded((info.width, info.height), rate);
        found(
            Found { own: own_place, turn, is_timed: false, time: own.time, fields, rate },
            sequence,
        )
    }

    /// The stream ends.
    pub(crate) fn end(
        &mut self,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.look(false, found)?;
        self.heads.end();
        self.close(self.tape.seen, self.tape.end(), found)
    }
}
