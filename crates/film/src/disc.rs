//! Sound of one bit a sample, as of SACDs (DSD): what DSDIFF (`.dff`) and Sony's DSF (`.dsf`) say of it, and how the latter's bytes are put in order.

use crate::Error;
use crate::boxes::{eight, four, two};
use crate::note::{About, Head, Letters, Notes};
use crate::plain::{low_eight, low_four};

/// So many packed frames there are in a second.
pub(crate) const FRAMES: u32 = 75;
/// What an entry of DSDIFF's table of frames has: where one is, and how long.
pub(crate) const ENTRY: usize = 12;
/// How long the head of a chunk is, in both.
pub(crate) const HEAD: usize = 12;

/// What is told of the sound before it comes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Disc {
    /// Samples a second, of eight bits each; and channels.
    pub(crate) rate: u32,
    pub(crate) channels: u32,
    pub(crate) is_packed: bool,
    /// Of DSF: so many bytes of a channel follow each other; how many samples there are; and whether the first bit of a byte is the lowest.
    pub(crate) block: u32,
    pub(crate) count: i64,
    pub(crate) is_low: bool,
}

impl Disc {
    /// One of the chunks within DSDIFF's `PROP`.
    pub(crate) fn told(&mut self, name: [u8; 4], own: &[u8]) {
        match &name {
            b"FS  " => self.rate = four(own, 0).unwrap_or(0).wrapping_div(8),
            b"CHNL" => self.channels = two(own, 0).unwrap_or(0).into(),
            b"CMPR" => self.is_packed = own.starts_with(b"DST "),
            _ => {}
        }
    }

    /// DSF's `fmt `. `None` if it is of a kind that nobody has made.
    pub(crate) fn sony(own: &[u8]) -> Option<Self> {
        let read = |at| low_four(own, at);
        // (Its version, and that it is not packed.)
        (read(0)? == 1 && read(4)? == 0).then_some(())?;
        let is_low = match read(20)? {
            1 => true,
            8 => false,
            _ => return None,
        };
        Some(Self {
            rate: read(16)?.wrapping_div(8),
            channels: read(12)?,
            is_packed: false,
            block: read(32)?,
            count: i64::try_from(low_eight(own, 24)?.div_ceil(8)).ok()?,
            is_low,
        })
    }
}

/// The name of a chunk of DSDIFF, and how long it is.
pub(crate) fn head(own: &[u8]) -> Option<([u8; 4], u64)> {
    Some((*own.first_chunk()?, eight(own, 4)?))
}

/// Texts of DSDIFF: of the disc, and comments of anybody.
pub(crate) fn text(to: &mut Notes, name: [u8; 4], own: &[u8]) -> Result<(), Error> {
    let counted = |own: &[u8]| usize::try_from(four(own, 0).unwrap_or(0)).unwrap_or(usize::MAX);
    let about = match &name {
        b"DIAR" => "artist",
        b"DITI" => "title",
        _ => {
            // (How many there are; of each when it was written, what of, and how long it is.)
            let mut rest = own.get(2..).unwrap_or_default();
            while let Some((_, text)) = rest.split_at_checked(10) {
                let long = counted(text);
                let text = text.get(4..).unwrap_or_default();
                let own = text.get(..long).unwrap_or(text);
                to.text(&Head::new(About::Film, "comment"), own, Letters::Latin)?;
                rest = text.get(long.saturating_add(long & 1)..).unwrap_or_default();
            }
            return Ok(());
        }
    };
    let text = own.get(4..).unwrap_or_default();
    let text = text.get(..counted(own)).unwrap_or(text);
    to.text(&Head::new(About::Film, about), text, Letters::Latin)
}

/// Puts a sample of DSF in order: one byte of each channel after the other, whose first bit is the highest.
pub(crate) fn unpack(own: &[u8], disc: Disc, to: &mut Vec<u8>) -> Result<(), Error> {
    let channels = usize::try_from(disc.channels).unwrap_or(usize::MAX).max(1);
    let block = own.len().checked_div(channels).unwrap_or(0);
    let from = to.len();
    to.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
    to.resize(from.saturating_add(block.saturating_mul(channels)), 0);
    let rows = to.get_mut(from..).unwrap_or_default();
    for (block, channel) in own.chunks_exact(block.max(1)).zip(0..channels) {
        for (row, own) in rows.chunks_exact_mut(channels).zip(block) {
            if let Some(to) = row.get_mut(channel) {
                *to = if disc.is_low { own.reverse_bits() } else { *own };
            }
        }
    }
    Ok(())
}
