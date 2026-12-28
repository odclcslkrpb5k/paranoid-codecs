//! DV as it comes from a tape (`.dv`, `.dif`): one frame after the other, all of the same size, each with its sound. So there is no index to read: the first
//! few blocks tell where every frame is.

use crate::{Error, Kind, Sample, Shown, Track};

/// Bytes of a block, the smallest part of a frame (SMPTE 314M, §4.2).
const BLOCK: usize = 80;
/// Bytes of a sequence of 150 blocks; a frame has 10 of them, or 12 with 25 pictures a second, and of the finer kind twice as many.
const SEQUENCE: u32 = 150 * 80;
/// What the first nine blocks of a sequence are, by which a file is told: the section in the highest three bits of the first byte, and which of it in the third.
const ORDER: [(u8, u8); 9] =
    [(0, 0), (1, 0), (1, 1), (2, 0), (2, 1), (2, 2), (3, 0), (4, 0), (4, 1)];
/// A pack of five bytes that says how the picture is stored.
const VIDEO_SOURCE: u8 = 0x60;

/// A film of frames of one size.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Dv {
    size: u32,
    count: usize,
}

/// Whether a file begins like one of these.
pub(crate) fn is_one(own: &[u8]) -> bool {
    let blocks = own.as_chunks::<BLOCK>().0;
    blocks.len() >= ORDER.len()
        && blocks.iter().zip(ORDER).all(|(own, (section, number))| {
            let [first, second, third, ..] = own;
            first.wrapping_shr(5) == section && second.wrapping_shr(4) == 0 && *third == number
        })
}

impl Dv {
    /// Of a file that begins with these bytes: both its tracks, of which each sample is a whole frame.
    pub(crate) fn read(
        &mut self,
        bytes: &[u8],
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let Some([_, _, _, flags, ..]) = bytes.first_chunk::<BLOCK>() else {
            return Err(Error::Truncated);
        };
        let is_25 = flags & 0x80 > 0;
        // (Three blocks with 15 packs each. If none says it, it is what tapes for the home have.)
        let blocks = bytes.as_chunks::<BLOCK>().0.iter().skip(3).take(3);
        let mut packs = blocks.flat_map(|own| own.get(3..).unwrap_or_default().as_chunks::<5>().0);
        let kind = packs.find(|own| own[0] == VIDEO_SOURCE).map_or(0, |own| own[3] & 31);
        let times = match kind {
            0 => 1,
            4 => 2,
            _ => return Err(Error::Invalid("DV of a kind that is not known")),
        };
        let sequences: u32 = if is_25 { 12 } else { 10 };
        self.size = SEQUENCE.saturating_mul(sequences).saturating_mul(times);
        let (count, rest) = (
            length.checked_div(self.size.into()).unwrap_or(0),
            length.checked_rem(self.size.into()).unwrap_or(0),
        );
        self.count = usize::try_from(count).unwrap_or(usize::MAX);
        let (high, second) = if is_25 { (576, (25, 1)) } else { (480, (30000, 1001)) };
        tracks.try_reserve(2).map_err(|_unavailable| Error::OutOfMemory)?;
        for (kind, size) in [(Kind::Picture, (720, high)), (Kind::Sound, (0, 0))] {
            tracks.push(Track::new(kind, *b"dvc ", size, second));
        }
        if rest > 0 { Err(Error::Truncated) } else { Ok(()) }
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn sample(&self, number: usize) -> Option<Sample> {
        if number >= self.count {
            return None;
        }
        let shown = i64::try_from(number).ok()?;
        let at = u64::try_from(number).ok()?.checked_mul(self.size.into())?;
        let until = Some(shown.saturating_add(1));
        Some(Sample { at, size: self.size, form: 0, shown, until, begins: Some(true) })
    }

    pub(crate) fn at(&self, time: i64) -> Shown {
        let last = self.count.checked_sub(1);
        match (usize::try_from(time), last) {
            (Ok(own), Some(last)) => Shown::Sample(own.min(last)),
            _ => Shown::Nothing,
        }
    }
}
