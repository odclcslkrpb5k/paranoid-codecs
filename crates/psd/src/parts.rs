//! What a file is made of, one part after the other, each with its length before it.

use crate::colour::{from_float, from_word};
use crate::{Error, Mode};

/// The most resources gone through, and further blocks after the layers.
const MAX_RESOURCES: usize = 4096;
const MAX_BLOCKS: usize = 256;
/// The most channels a file may have.
const MAX_CHANNELS: usize = 56;
/// A palette's reds, its greens and its blues.
const PALETTE: usize = 768;

pub(crate) struct Parts<'a> {
    pub(crate) size: (u32, u32),
    pub(crate) mode: Mode,
    pub(crate) depth: u8,
    /// All the file has, those that are no part of the picture too.
    pub(crate) channels: usize,
    /// Lengths have twice the bytes: PSB.
    large: bool,
    pub(crate) palette: &'a [u8],
    /// The number of a palette's that is clear.
    pub(crate) clear: Option<u16>,
    /// The first channel after the colours is the picture's own alpha, not a selection someone kept.
    alpha: bool,
    pub(crate) icc: Option<&'a [u8]>,
    pub(crate) thumbnail: Option<&'a [u8]>,
    pub(crate) picture: bool,
    /// How many resources were gone through.
    pub(crate) steps: u64,
    /// How the picture is packed, and all of it.
    packing: u16,
    pub(crate) data: &'a [u8],
}

fn word(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..)?.first_chunk::<2>().map(|two| u16::from_be_bytes(*two))
}

fn long(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk::<4>().map(|four| u32::from_be_bytes(*four))
}

/// A length of four bytes, or of eight; and how many it takes.
fn length(data: &[u8], at: usize, wide: bool) -> Option<(usize, usize)> {
    if wide {
        let eight = *data.get(at..)?.first_chunk::<8>()?;
        return Some((usize::try_from(u64::from_be_bytes(eight)).unwrap_or(usize::MAX), 8));
    }
    Some((usize::try_from(long(data, at)?).unwrap_or(usize::MAX), 4))
}

/// A part with its length before it, and what comes after; as much as there is of one cut short.
fn part(data: &[u8], wide: bool) -> Option<(&[u8], &[u8])> {
    let (len, own) = length(data, 0, wide)?;
    let rest = data.get(own..)?;
    Some(rest.split_at_checked(len).unwrap_or((rest, &[])))
}

impl<'a> Parts<'a> {
    pub(crate) fn read(data: &'a [u8]) -> Result<Self, Error> {
        // What is said of a file that is something else.
        const NONE: Error = Error::Corrupt("it does not begin as one");
        let Some((head, rest)) = data.split_first_chunk::<26>() else {
            let short = b"8BPS".starts_with(data.get(..4).unwrap_or(data));
            return Err(if short { Error::Truncated } else { NONE });
        };
        if !head.starts_with(b"8BPS") {
            return Err(NONE);
        }
        let large = match word(head, 4) {
            Some(1) => false,
            Some(2) => true,
            _ => return Err(Error::Unsupported("a version that is not known")),
        };
        let field = |at: usize| word(head, at).unwrap_or(0);
        let pixels = |at: usize| long(head, at).unwrap_or(0);
        let (channels, depth) = (usize::from(field(12)), field(22));
        let (size, mode) = ((pixels(18), pixels(14)), field(24));
        let mode = match mode {
            0 => Mode::Bitmap,
            1 => Mode::Grey,
            2 => Mode::Indexed,
            3 => Mode::Rgb,
            4 => Mode::Cmyk,
            7 => Mode::Multichannel,
            8 => Mode::Duotone,
            9 => Mode::Lab,
            _ => return Err(Error::Corrupt("colours of no kind there is")),
        };
        let depth = match (depth, mode) {
            (1, Mode::Bitmap) => 1,
            (8, _) if mode != Mode::Bitmap => 8,
            (16, _) if !matches!(mode, Mode::Bitmap | Mode::Indexed) => 16,
            (32, Mode::Rgb | Mode::Grey) => 32,
            _ => return Err(Error::Corrupt("samples of no size there is for such colours")),
        };
        let mut own = Self {
            size,
            mode,
            depth,
            channels,
            large,
            palette: &[],
            clear: None,
            alpha: false,
            icc: None,
            thumbnail: None,
            picture: true,
            steps: 0,
            packing: 0,
            data: &[],
        };
        if channels < own.colours() || channels > MAX_CHANNELS {
            return Err(Error::Corrupt("as many channels as it cannot have"));
        }
        // (What a file cut short has not is as if it said nothing.)
        let Some((colours, rest)) = part(rest, false) else { return Ok(own) };
        own.palette = colours.get(..PALETTE).unwrap_or_default();
        let Some((resources, rest)) = part(rest, false) else { return Ok(own) };
        own.resources(resources);
        let Some((layers, rest)) = part(rest, large) else { return Ok(own) };
        own.alpha = own.merged_alpha(layers).unwrap_or(false);
        if let Some((two, rest)) = rest.split_first_chunk::<2>() {
            (own.packing, own.data) = (u16::from_be_bytes(*two), rest);
        }
        Ok(own)
    }

    /// Looks among what a file says besides: a profile, a small picture, whether the large one is there.
    fn resources(&mut self, mut rest: &'a [u8]) {
        for _ in 0..MAX_RESOURCES {
            self.steps = self.steps.saturating_add(1);
            // `8BIM`, or another's mark; a number, a name of an even length with its own, and what it is.
            let (Some(number), Some(&name)) = (word(rest, 4), rest.get(6)) else { break };
            let at = usize::from(name).saturating_add(8) & !1;
            let Some((own, after)) = rest.get(at..).and_then(|r| part(r, false)) else {
                break;
            };
            match number {
                0x40F => self.icc = Some(own).filter(|own| !own.is_empty()),
                // After 28 bytes of its own; of kind 1, a JPEG.
                0x40C if long(own, 0) == Some(1) => self.thumbnail = own.get(28..),
                0x417 => self.clear = word(own, 0),
                // (After its version.)
                0x421 => self.picture = own.get(4) != Some(&0),
                _ => {}
            }
            rest = after.get(own.len() & 1..).unwrap_or_default();
        }
    }

    /// Whether the picture has alpha of its own: the number of layers is then less than nothing.
    fn merged_alpha(&self, layers: &[u8]) -> Option<bool> {
        let (info, rest) = part(layers, self.large)?;
        if let Some(count) = word(info, 0) {
            return Some(count.cast_signed() < 0);
        }
        // Of 16 and 32 bits they are in a block of their own, after what all layers share.
        let (_, mut rest) = part(rest, false)?;
        for _ in 0..MAX_BLOCKS {
            // (Up to three bytes of nothing between them.)
            for _ in 0..3 {
                if !rest.starts_with(b"8B") {
                    rest = rest.get(1..)?;
                }
            }
            let name = rest.get(4..8)?;
            let wide = self.large
                && [b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph"]
                    .iter()
                    .any(|known| *known == name);
            let (own, after) = part(rest.get(8..)?, wide)?;
            if matches!(name, b"Lr16" | b"Lr32" | b"Layr") {
                return word(own, 0).map(|count| count.cast_signed() < 0);
            }
            rest = after;
        }
        None
    }

    /// Channels that are colours.
    pub(crate) fn colours(&self) -> usize {
        match self.mode {
            Mode::Bitmap | Mode::Grey | Mode::Indexed | Mode::Duotone => 1,
            Mode::Rgb | Mode::Lab => 3,
            Mode::Cmyk => 4,
            // As many inks as there are to look like a picture.
            Mode::Multichannel => match self.channels {
                0..=2 => 1,
                3 => 3,
                _ => 4,
            },
        }
    }

    fn has_alpha(&self) -> bool {
        self.alpha && self.channels > self.colours() && self.mode != Mode::Multichannel
    }

    pub(crate) fn sees_through(&self) -> bool {
        self.has_alpha()
            || (self.mode == Mode::Indexed && self.clear.is_some_and(|clear| clear < 256))
    }

    /// The first `count` channels, 8 bits a sample, one after the other in each pixel; and whether all was there.
    /// A colour's row that is not there is as that of the colour before it, so that a file cut short is grey
    /// where it lacks some, and not in the wrong colours.
    pub(crate) fn planes(&self, count: usize, colours: usize) -> Result<(Vec<u8>, bool), Error> {
        let sides = (usize::try_from(self.size.0), usize::try_from(self.size.1));
        let (Ok(width), Ok(height)) = sides else { return Err(Error::OutOfMemory) };
        let line = width.saturating_mul(count);
        let len = line.saturating_mul(height);
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
        out.resize(len, 0u8);
        // A row as it is stored, and unpacked.
        let stored = width.saturating_mul(self.depth.into()).div_ceil(8);
        let mut row: Vec<u8> = Vec::new();
        row.try_reserve_exact(stored).map_err(|_e| Error::OutOfMemory)?;
        let packed = match self.packing {
            0 => false,
            1 => true,
            _ => return Err(Error::Unsupported("a picture packed as only layers are")),
        };
        // Packed, the lengths of all rows of all channels come first.
        let size = if self.large { 4 } else { 2 };
        let rows = height.saturating_mul(self.channels);
        let (mut lengths, mut rest) = if packed {
            self.data.split_at_checked(rows.saturating_mul(size)).unwrap_or((self.data, &[]))
        } else {
            (&[][..], self.data)
        };
        let mut whole = true;
        for channel in 0..count {
            // (Of a palette whose colour is clear there is no channel for that.)
            if channel >= self.channels || (channel >= colours && !self.has_alpha()) {
                break;
            }
            for lines in out.chunks_mut(line.max(1)) {
                row.clear();
                if packed {
                    let len = if self.large {
                        long(lengths, 0).map(|len| usize::try_from(len).unwrap_or(usize::MAX))
                    } else {
                        word(lengths, 0).map(usize::from)
                    };
                    lengths = lengths.get(size..).unwrap_or_default();
                    let len = len.unwrap_or(0);
                    let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
                    rest = after;
                    unpack(own, stored, &mut row);
                } else {
                    let (own, after) = rest.split_at_checked(stored).unwrap_or((rest, &[]));
                    rest = after;
                    add(&mut row, own, stored);
                }
                whole &= row.len() >= stored;
                self.put(&row, lines, count, channel, channel < colours);
            }
        }
        Ok((out, whole))
    }

    /// Puts a row of one channel in its place in the pixels.
    fn put(&self, row: &[u8], lines: &mut [u8], count: usize, channel: usize, colour: bool) {
        let pixels = lines.chunks_exact_mut(count.max(1));
        let each = |v: Option<u8>, pixel: &mut [u8]| {
            let before = channel.checked_sub(1).filter(|_| colour);
            let v = v.or_else(|| pixel.get(before?).copied());
            if let (Some(v), Some(slot)) = (v, pixel.get_mut(channel)) {
                *slot = v;
            }
        };
        match self.depth {
            1 => {
                // (A bit is ink.)
                let bits = row.iter().flat_map(|&byte| {
                    [128u8, 64, 32, 16, 8, 4, 2, 1].map(|bit| if byte & bit == 0 { 255 } else { 0 })
                });
                let mut all = bits;
                pixels.for_each(|pixel| each(all.next(), pixel));
            }
            8 => {
                let mut all = row.iter().copied();
                pixels.for_each(|pixel| each(all.next(), pixel));
            }
            16 => {
                let mut all =
                    row.as_chunks::<2>().0.iter().map(|two| from_word(u16::from_be_bytes(*two)));
                pixels.for_each(|pixel| each(all.next(), pixel));
            }
            _ => {
                let mut all = row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|four| from_float(f32::from_be_bytes(*four), colour));
                pixels.for_each(|pixel| each(all.next(), pixel));
            }
        }
    }
}

/// Adds bytes to a row, as many as it has room for.
fn add(row: &mut Vec<u8>, bytes: &[u8], most: usize) {
    let room = most.saturating_sub(row.len());
    // (The room was reserved.)
    row.extend_from_slice(bytes.get(..room).unwrap_or(bytes));
}

/// Undoes Apple's `PackBits`: a number of bytes as they are, or of one byte over and over.
fn unpack(mut data: &[u8], most: usize, row: &mut Vec<u8>) {
    while let Some((&how, rest)) = data.split_first() {
        if row.len() >= most {
            break;
        }
        data = rest;
        if how < 128 {
            let len = usize::from(how).saturating_add(1);
            let (own, after) = data.split_at_checked(len).unwrap_or((data, &[]));
            add(row, own, most);
            data = after;
        } else if how > 128 {
            let Some((&v, after)) = data.split_first() else { break };
            let len = 257usize.saturating_sub(how.into());
            let to = row.len().saturating_add(len).min(most);
            row.resize(to, v);
            data = after;
        }
    }
}
