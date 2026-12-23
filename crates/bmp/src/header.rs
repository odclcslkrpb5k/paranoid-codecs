//! What a bitmap says of itself: one of a dozen headers, each longer than the one before it, and a palette.

use crate::Error;

/// How pixels are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packing {
    None,
    /// Runs of pixels of 4, 8 or 24 bits.
    Runs,
}

/// Which bits of a pixel are one of its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Field(pub(crate) u32);

#[derive(Debug)]
pub(crate) struct Header<'a> {
    pub(crate) size: (u32, u32),
    pub(crate) from_top: bool,
    pub(crate) bits: u8,
    pub(crate) packing: Packing,
    /// Red, green, blue and alpha.
    pub(crate) fields: [Field; 4],
    /// Entries of three bytes or four, blue first.
    pub(crate) palette: &'a [u8],
    pub(crate) entry: usize,
    pub(crate) profile: Option<&'a [u8]>,
    /// Where the header and the palette end.
    pub(crate) end: usize,
}

/// A number at a place; 0 where a short header has none.
fn long(head: &[u8], at: usize) -> u32 {
    let four = head.get(at..).and_then(|rest| rest.first_chunk::<4>());
    four.map_or(0, |&four| u32::from_le_bytes(four))
}

fn word(head: &[u8], at: usize) -> u16 {
    let two = head.get(at..).and_then(|rest| rest.first_chunk::<2>());
    two.map_or(0, |&two| u16::from_le_bytes(two))
}

impl<'a> Header<'a> {
    /// Reads what begins `data`; the pixels are at `pixels`, if that is known.
    pub(crate) fn read(data: &'a [u8], pixels: Option<usize>) -> Result<Self, Error> {
        let first = data.first_chunk::<4>().ok_or(Error::Truncated)?;
        let len = usize::try_from(u32::from_le_bytes(*first)).unwrap_or(usize::MAX);
        let old = len == 12;
        // Windows' have these lengths; OS/2's second may be any part of its 64 bytes.
        let windows = matches!(len, 40 | 52 | 56 | 108 | 124);
        if !(old || windows || (16..=64).contains(&len)) {
            return Err(Error::Corrupt("a header of no length there is"));
        }
        let head = data.get(..len).ok_or(Error::Truncated)?;
        let (width, height, bits) = if old {
            (u32::from(word(head, 4)), i64::from(word(head, 6)), word(head, 10))
        } else {
            (long(head, 4), i64::from(long(head, 8).cast_signed()), word(head, 14))
        };
        if width > u32::MAX / 2 {
            return Err(Error::Corrupt("a picture less than nothing wide"));
        }
        let packing = if old { 0 } else { long(head, 16) };
        let (packing, fielded) = match (packing, bits) {
            (0, _) => (Packing::None, false),
            (1, 8) | (2, 4) => (Packing::Runs, false),
            (4, 24) if !windows => (Packing::Runs, false),
            (3, 1) => return Err(Error::Unsupported("a picture packed as OS/2 packs fax")),
            (3 | 6, 16 | 32) => (Packing::None, true),
            (4 | 5, _) => return Err(Error::Unsupported("a JPEG or a PNG inside")),
            _ => return Err(Error::Corrupt("a packing there is not for such pixels")),
        };
        let bits = match u8::try_from(bits) {
            Ok(bits @ (1 | 2 | 4 | 8 | 16 | 24 | 32)) => bits,
            Ok(64) => return Err(Error::Unsupported("64 bits a pixel")),
            _ => return Err(Error::Corrupt("pixels of no size there is")),
        };
        // Fields are in the header, or right after the first of Windows'.
        let count = match (fielded, len, long(head, 16)) {
            (false, ..) | (true, 52.., _) => 0usize,
            (true, _, 6) => 4,
            _ => 3,
        };
        let mut end = len.saturating_add(count.saturating_mul(4));
        let fields = if fielded {
            let known = data.get(..end.max(len)).ok_or(Error::Truncated)?;
            let alpha = if len >= 56 || count == 4 { long(known, 52) } else { 0 };
            [long(known, 40), long(known, 44), long(known, 48), alpha]
        } else if bits == 16 {
            [0x7C00, 0x03E0, 0x001F, 0]
        } else {
            [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0]
        };

        // As many colours as it says, or as there can be; and none past where the pixels are.
        let entry = if old { 3 } else { 4 };
        let mut palette = &[][..];
        if bits <= 8 {
            let most = 1usize << bits;
            let said = usize::try_from(long(head, 32)).unwrap_or(0);
            let count = if old || said == 0 { most } else { said };
            let rest = data.get(end..).unwrap_or_default();
            let room = pixels.map_or(rest.len(), |at| at.saturating_sub(end)).min(rest.len());
            let len = count.saturating_mul(entry).min(room);
            palette = rest.get(..len.min(most.saturating_mul(entry))).unwrap_or_default();
            end = end.saturating_add(len);
        }
        // The last of Windows' may have a profile: "MBED", where from the header's beginning, and how long.
        let profile = if len == 124 && long(head, 56) == 0x4D42_4544 {
            let place = |at| usize::try_from(long(head, at)).unwrap_or(usize::MAX);
            let (at, len) = (place(112), place(116));
            data.get(at..at.saturating_add(len)).filter(|profile| !profile.is_empty())
        } else {
            None
        };
        let height_ = u32::try_from(height.unsigned_abs()).unwrap_or(u32::MAX);
        Ok(Self {
            size: (width, height_),
            from_top: height < 0,
            bits,
            packing,
            fields: fields.map(Field),
            palette,
            entry,
            profile,
            end,
        })
    }

    pub(crate) fn has_alpha(&self) -> bool {
        self.fields[3].0 != 0
    }

    /// Takes the fourth byte of a pixel of 32 bits for alpha, if nothing else has a use for it.
    pub(crate) fn fourth_is_alpha(&mut self) {
        let used = self.fields.iter().fold(0, |used, field| used | field.0);
        if self.bits == 32 && used & 0xFF00_0000 == 0 {
            self.fields[3] = Field(0xFF00_0000);
        }
    }

    /// Bytes of a row as it is stored, a whole number of fours.
    pub(crate) fn line(&self) -> usize {
        let width = usize::try_from(self.size.0).unwrap_or(usize::MAX);
        width.saturating_mul(usize::from(self.bits)).div_ceil(32).saturating_mul(4)
    }

    /// Bytes of all rows, when they are not packed.
    pub(crate) fn stored(&self) -> usize {
        self.line().saturating_mul(usize::try_from(self.size.1).unwrap_or(usize::MAX))
    }
}
