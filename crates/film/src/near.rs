//! Finds a place in a film in packets by the times that its pieces have, before there is an index of all of it.

use crate::packed::Packed;
use crate::packets::{Named, Next, Piece, Stream, Taker, Walk};
use crate::{Error, Shown, Track};

/// A second, in units of a film's time.
const SECOND: i64 = 90_000;
/// So much earlier than what is looked for is near enough, two seconds: most films have a place to begin at each half second or
/// second. And half of that is aimed at.
const NEAR: i64 = 2 * SECOND;
/// A part of the file so small is not cut into smaller ones: a quarter of a megabyte, which is read as fast as another place is found.
const SMALL: u64 = 1 << 18;
/// How much is wanted at once while places are tried: a picture or two, as each may have a time.
const TASTE: usize = 1 << 16;
/// So many places are guessed from how many bytes a second had; after them the middle is taken, which always ends.
const GUESSES: u32 = 4;

/// Looks for the first time that a stream's pieces have.
#[derive(Debug, Default)]
struct Probe {
    stream: Stream,
    time: Option<u64>,
}

impl Taker for Probe {
    type Error = Error;

    fn wants(&mut self, stream: Stream, _: Option<Named>) -> bool {
        stream == self.stream
    }

    fn piece(&mut self, _: Stream, own: Piece) -> Result<(), Error> {
        self.time = self.time.or(own.time);
        Ok(())
    }

    fn bytes(&mut self, _: Stream, _: &[u8]) -> Result<bool, Error> {
        Ok(self.time.is_none())
    }
}

/// What is being done.
#[derive(Debug)]
enum Stage {
    /// A place is tried: what time is it there?
    Try(Walk, Probe),
    /// The index is made from there on. It is not known yet whether that was early enough.
    Read,
    /// It was.
    Found,
}

/// The way to a place in a film.
#[derive(Debug)]
pub(crate) struct Near {
    /// The film without samples, of which each try is made.
    base: Packed,
    /// What is looked for: a track, and a time as the file counts it.
    track: usize,
    time: i64,
    /// Up to here it is early enough, as far as is known, and what time it is there; and from here on it is too late.
    low: (u64, i64),
    high: u64,
    /// In so many bytes so much time went by.
    rate: Option<(u64, i64)>,
    tries: u32,
    stage: Stage,
    /// The place that is tried, or read from; and how far to go back if that was too late.
    from: u64,
    back: u64,
}

impl Near {
    /// To this time of a track, in a file so long. Also where it wants to begin, and how much. `None` if there is no way.
    pub(crate) fn new(
        film: &Packed,
        (track, time): (usize, i64),
        length: u64,
    ) -> Option<(Self, (u64, usize))> {
        let (time, low) = film.known(track, time)?;
        let mut own = Self {
            base: film.again(film.first, false).ok()?,
            track,
            time,
            // (As much before it as the head of its packet may be.)
            low: (low.0.saturating_sub(SMALL).max(film.first), low.1),
            high: length,
            rate: None,
            tries: 0,
            stage: Stage::Read,
            from: film.first,
            back: SMALL,
        };
        let next = own.next();
        Some((own, next))
    }

    /// How many bytes this much time has, as far as is known.
    fn bytes(&self, time: i64) -> Option<u64> {
        let (bytes, over) = self.rate?;
        let all = u128::try_from(time).ok()?.saturating_mul(bytes.into());
        Some(u64::try_from(all.checked_div(u128::try_from(over).ok()?)?).unwrap_or(u64::MAX))
    }

    /// Chooses the next place to try, or to read from.
    fn next(&mut self) -> (u64, usize) {
        let (low, then) = self.low;
        let span = self.high.saturating_sub(low);
        let far = self.time.saturating_sub(then);
        if span <= SMALL || far <= NEAR {
            (self.stage, self.from) = (Stage::Read, low);
            return (low, usize::MAX);
        }
        let half = SMALL.wrapping_shr(1);
        let guess = self.bytes(far.saturating_sub(SECOND)).filter(|_| self.tries < GUESSES);
        let ahead = guess.unwrap_or(span.wrapping_div(2));
        let ahead = ahead.min(span.saturating_sub(half)).max(half);
        self.from = self.base.packet(low.saturating_add(ahead));
        self.tries = self.tries.saturating_add(1);
        let Some((walk, stream)) = self.base.walk_of(self.track, self.from) else {
            (self.stage, self.from) = (Stage::Read, low);
            return (low, usize::MAX);
        };
        self.stage = Stage::Try(walk, Probe { stream, time: None });
        (self.from, TASTE)
    }

    /// Goes on with these bytes: where from, and how many are wanted next.
    pub(crate) fn read(
        &mut self,
        film: &mut Packed,
        bytes: &[u8],
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        if let Stage::Try(walk, probe) = &mut self.stage {
            let next = walk.read(bytes, length, probe)?;
            let time = probe.time.and_then(|own| self.base.time(self.track, own));
            match (time, next) {
                (None, Next::At(at, least)) if at < self.high => {
                    return Ok(Some((at, least.max(TASTE))));
                }
                (Some(time), _) => {
                    let far = time.saturating_sub(self.low.1);
                    if far > 0 {
                        self.rate = Some((self.from.saturating_sub(self.low.0), far));
                    }
                    if time <= self.time {
                        self.low = (self.from, time);
                    } else {
                        self.high = self.from;
                    }
                }
                // (From there on nothing has a time.)
                (None, _) => self.high = self.from,
            }
            let next = self.next();
            return if matches!(self.stage, Stage::Read) {
                self.begin(film, tracks).map(Some)
            } else {
                Ok(Some(next))
            };
        }
        let next = film.read(bytes, length, tracks)?;
        if matches!(self.stage, Stage::Read) {
            match film.shown(self.track, self.time, next.is_none()) {
                Shown::NotYet => {}
                Shown::Nothing if self.from > self.base.first => {
                    // Too late: the place to begin at is before it.
                    let back = self.bytes(SECOND).unwrap_or(0).max(self.back);
                    self.from = self.from.saturating_sub(back).max(self.base.first);
                    self.back = back.saturating_mul(2);
                    return self.begin(film, tracks).map(Some);
                }
                Shown::Nothing | Shown::Sample(_) => self.stage = Stage::Found,
            }
        }
        Ok(next)
    }

    /// Begins: with a place to try, or at once with the index.
    pub(crate) fn start(
        &mut self,
        film: &mut Packed,
        tracks: &mut Vec<Track>,
        next: (u64, usize),
    ) -> Result<(u64, usize), Error> {
        if matches!(self.stage, Stage::Read) { self.begin(film, tracks) } else { Ok(next) }
    }

    /// Begins the index at the place that was chosen.
    fn begin(&mut self, film: &mut Packed, tracks: &mut Vec<Track>) -> Result<(u64, usize), Error> {
        self.from = self.base.packet(self.from);
        *film = self.base.again(self.from, self.from == self.base.first)?;
        tracks.truncate(self.base.count_tracks());
        Ok((self.from, usize::MAX))
    }
}
