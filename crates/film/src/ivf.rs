//! IVF, the plain file that AV1, VP9 and VP8 are tested with: a header of 32 bytes, and 12 before each frame.

use crate::{Error, Kind, Sample, Shown, Track, distance};

/// The header's length, as it is always written.
const HEADER: usize = 32;
/// Before each frame: its length in 4 bytes, and its time in 8.
pub(crate) const FRAME: usize = 12;

/// The numbers at the start of `bytes`, the lowest byte first.
fn two(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own))
}

fn four(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

/// What the header says, and what comes after it.
///
/// It also says how many frames there are. That is not looked at: of films joined from pieces it is the first one's.
pub(crate) fn header(bytes: &[u8]) -> Result<(Track, &[u8]), Error> {
    if !bytes.starts_with(b"DKIF") {
        return Err(Error::Unknown);
    }
    let read = || {
        let own = bytes.get(..HEADER)?;
        let codec = *own.get(8..)?.first_chunk()?;
        let size = (two(own, 12)?.into(), two(own, 14)?.into());
        Some((two(own, 6)?, codec, size, (four(own, 16)?, four(own, 20)?)))
    };
    let (length, codec, size, second) = read().ok_or(Error::Truncated)?;
    let rest = bytes.get(usize::from(length)..).filter(|_| usize::from(length) == HEADER);
    let rest = rest.ok_or(Error::Invalid("an IVF header that is not 32 bytes long"))?;
    if second.0 == 0 || second.1 == 0 {
        return Err(Error::Invalid("time that does not pass"));
    }
    Ok((Track::new(Kind::Picture, codec, size, second), rest))
}

/// Where each frame's bytes begin, and when it is shown. Times never go back in this list.
#[derive(Debug, Default)]
pub(crate) struct Frames {
    all: Vec<(u64, i64)>,
    /// What is added to a time as it is written: where the piece begins that the frame is of.
    piece: i64,
    /// How long the last frame was shown whose end is known.
    step: i64,
    /// Where the last one ends.
    end: u64,
}

impl Frames {
    pub(crate) fn count(&self) -> usize {
        self.all.len()
    }

    pub(crate) fn sample(&self, number: usize) -> Option<Sample> {
        let (at, shown) = *self.all.get(number)?;
        let next = number.checked_add(1).and_then(|next| self.all.get(next));
        // Between two frames lies the second one's header.
        let header = u64::try_from(FRAME).unwrap_or(0);
        let end = next.map_or(self.end, |own| own.0.saturating_sub(header));
        let size = u32::try_from(end.saturating_sub(at)).unwrap_or(u32::MAX);
        // (Of those shown at one time each is shown until the next time there is.)
        let later = self.all.partition_point(|own| own.1 <= shown);
        let until = self.all.get(later).map(|own| own.1);
        Some(Sample { at, size, form: 0, shown, until, begins: None })
    }

    pub(crate) fn at(&self, time: i64, whole: bool) -> Shown {
        let later = self.all.partition_point(|own| own.1 <= time);
        // (The next one, not known yet, may be shown by then too.)
        if later == self.all.len() && !whole {
            return Shown::NotYet;
        }
        later.checked_sub(1).map_or(Shown::Nothing, Shown::Sample)
    }

    /// Reads the headers of frames that lie in `bytes`, which are those from `from` on: where the next lies, and how long it is;
    /// or `None` if there are no more. A frame that goes past the file's `length` is none.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        most: usize,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        let mut rest = bytes;
        if tracks.is_empty() {
            let (track, after) = header(bytes)?;
            tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            tracks.push(track);
            rest = after;
        }
        let mut at = from.saturating_add(distance(bytes, rest));
        while let Some((header, after)) = rest.split_first_chunk::<FRAME>() {
            let (size, time) = header.split_first_chunk::<4>().unwrap_or((&[0; 4], &[]));
            let size = u32::from_le_bytes(*size);
            let time = u64::from_le_bytes(*time.first_chunk().unwrap_or(&[0; 8]));
            let begins = at.saturating_add(u64::try_from(FRAME).unwrap_or(0));
            let ends = begins.saturating_add(size.into());
            if ends > length {
                return Err(Error::Truncated);
            }
            let shown = self.shown(i64::try_from(time).unwrap_or(i64::MAX));
            self.add((begins, shown), most)?;
            at = ends;
            self.end = at;
            rest = usize::try_from(size).ok().and_then(|own| after.get(own..)).unwrap_or_default();
        }
        // Too few bytes for a header, at the end of the file.
        let left = length.saturating_sub(at);
        if left > 0 && left < u64::try_from(FRAME).unwrap_or(0) {
            return Err(Error::Truncated);
        }
        Ok((left > 0).then_some((at, FRAME)))
    }

    /// When the next frame is shown, whose header says `time`. Films are joined from pieces that each begin at 0: where time
    /// goes back, a piece begins, right after the frame before it.
    fn shown(&mut self, time: i64) -> i64 {
        let shown = time.saturating_add(self.piece);
        let Some((_, before)) = self.all.last() else { return shown };
        if shown < *before {
            let shown = before.saturating_add(self.step.max(1));
            self.piece = shown.saturating_sub(time);
            return shown;
        }
        if shown > *before {
            self.step = shown.saturating_sub(*before);
        }
        shown
    }

    fn add(&mut self, one: (u64, i64), most: usize) -> Result<(), Error> {
        if self.all.len() == self.all.capacity() {
            // Twice as many each time, but no more than are allowed.
            let allowed = most.checked_div(size_of::<(u64, i64)>()).unwrap_or(0);
            let more = self.all.len().max(1 << 8).min(allowed.saturating_sub(self.all.len()));
            if more == 0 {
                return Err(Error::TooLarge);
            }
            self.all.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)?;
        }
        self.all.push(one);
        Ok(())
    }
}
