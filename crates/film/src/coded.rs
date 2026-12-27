//! Where the pictures of a stream of H.264 or HEVC begin and end, and when each is shown (Annex B of either). What the headers say is read
//! by the codec itself, so that both go by the same pictures.

use crate::Error;
use crate::packets::Piece;
use crate::pictures::{Found, Own, Sequence, Turn};
use crate::tape::{Mark, Tape, clear};

/// Pictures a second where the film does not say.
const RATE: (u32, u32) = (25, 1);

/// What follows a stream from unit to unit: that of its codec.
#[derive(Debug)]
#[cfg_attr(
    all(feature = "h264", feature = "hevc"),
    expect(clippy::large_enum_variant, reason = "a film has one or two of these")
)]
enum Heads {
    #[cfg(feature = "h264")]
    Avc(paranoid_h264::Heads),
    #[cfg(feature = "hevc")]
    Hevc(paranoid_hevc::Heads),
}

/// What a unit is to the pictures of its stream: see `Unit` of either codec.
enum Unit {
    Within,
    Before,
    Begins,
}

/// A picture as its headers say: see `Head` of either codec.
struct Head {
    turn: i64,
    begins: bool,
    is_field: bool,
    size: (u32, u32),
    rate: Option<(u32, u32)>,
    late: u8,
}

/// So many bytes of a unit are enough for either codec.
const WANTED: usize = {
    #[cfg(feature = "h264")]
    let avc = paranoid_h264::Heads::WANTED;
    #[cfg(not(feature = "h264"))]
    let avc = 0;
    #[cfg(feature = "hevc")]
    let hevc = paranoid_hevc::Heads::WANTED;
    #[cfg(not(feature = "hevc"))]
    let hevc = 0;
    if avc > hevc { avc } else { hevc }
};

/// The same of both codecs, each with types of its own.
macro_rules! told {
    ($codec:ident, $own:expr) => {
        $own.map(|own| match own {
            $codec::Unit::Within => Unit::Within,
            $codec::Unit::Before => Unit::Before,
            $codec::Unit::Begins => Unit::Begins,
        })
        .map_err(|_unavailable| Error::OutOfMemory)
    };
}

/// See [`told`].
macro_rules! head {
    ($own:expr) => {
        $own.map(|own| Head {
            turn: own.turn,
            begins: own.begins,
            is_field: own.is_field,
            size: (own.info.width, own.info.height),
            rate: own.info.rate,
            late: own.late,
        })
    };
}

impl Heads {
    /// Of the codec that a track is named by; `None` if this build has nothing of it.
    fn new(codec: [u8; 4]) -> Option<Self> {
        match &codec {
            #[cfg(feature = "h264")]
            b"avc3" => Some(Self::Avc(paranoid_h264::Heads::new())),
            #[cfg(feature = "hevc")]
            b"hev1" => Some(Self::Hevc(paranoid_hevc::Heads::new())),
            _ => None,
        }
    }

    fn again(&self) -> Result<Self, Error> {
        match self {
            #[cfg(feature = "h264")]
            Self::Avc(own) => own.again().map(Self::Avc).map_err(|_unavailable| Error::OutOfMemory),
            #[cfg(feature = "hevc")]
            Self::Hevc(own) => {
                own.again().map(Self::Hevc).map_err(|_unavailable| Error::OutOfMemory)
            }
        }
    }

    fn held(&self) -> usize {
        match self {
            #[cfg(feature = "h264")]
            Self::Avc(own) => own.held(),
            #[cfg(feature = "hevc")]
            Self::Hevc(own) => own.held(),
        }
    }

    /// The first bytes of a unit; `is_cut` if there are more.
    #[cfg_attr(not(feature = "h264"), expect(unused_variables, reason = "HEVC need not know"))]
    fn unit(&mut self, unit: &[u8], is_cut: bool) -> Result<Unit, Error> {
        match self {
            #[cfg(feature = "h264")]
            Self::Avc(own) => told!(paranoid_h264, own.unit(unit, is_cut)),
            #[cfg(feature = "hevc")]
            Self::Hevc(own) => told!(paranoid_hevc, own.unit(unit)),
        }
    }

    fn end(&mut self) {
        match self {
            #[cfg(feature = "h264")]
            Self::Avc(own) => own.end(),
            #[cfg(feature = "hevc")]
            Self::Hevc(own) => own.end(),
        }
    }

    fn ended(&mut self) -> Option<Head> {
        match self {
            #[cfg(feature = "h264")]
            Self::Avc(own) => head!(own.ended()),
            #[cfg(feature = "hevc")]
            Self::Hevc(own) => head!(own.ended()),
        }
    }
}

/// The picture that is read: where it begins, and when it is shown, as it says.
#[derive(Debug, Clone, Copy)]
struct Open {
    mark: Mark,
    time: Option<u64>,
}

/// Looks for pictures in the bytes of a stream.
#[derive(Debug)]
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
    /// Of the codec that a track is named by; `None` if this build has nothing of it.
    pub(crate) fn new(codec: [u8; 4]) -> Option<Self> {
        Heads::new(codec).map(Self::with)
    }

    fn with(heads: Heads) -> Self {
        Self {
            tape: Tape::default(),
            last: 0,
            heads,
            unit: Vec::new(),
            begins: None,
            said: None,
            open: None,
        }
    }

    /// From anywhere on in the same stream, whose parameters are known.
    pub(crate) fn again(&self) -> Result<Self, Error> {
        self.heads.again().map(Self::with)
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
                if self.unit.len() >= WANTED.saturating_add(3) {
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
        let few = self.unit.get(..WANTED).unwrap_or(&self.unit);
        let is_cut = is_cut || few.len() < self.unit.len();
        let own = self.heads.unit(few, is_cut)?;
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
        let Head { turn, begins, is_field, size, rate, late } = head;
        let own_place = Own::new(own.mark, (to, end), begins);
        let rate = rate.filter(|own| own.0 > 0 && own.1 > 0).unwrap_or(RATE);
        let fields = if is_field { 1 } else { 2 };
        let turn = Turn::Told { turn, late: late.into() };
        let sequence = Sequence::coded(size, rate);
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
