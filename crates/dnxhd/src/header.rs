//! What is said of a picture, or of a field, before its data (§9.3).

use crate::tables::{BOOKS, WEIGHTS, Weights};
use crate::{Alpha, Chroma, Colour, Error, Info, Limits};

/// How many bytes a header has at the least: room for the places of 68 rows is in it.
pub(crate) const HEAD: usize = 640;
/// Where the places of the rows begin.
const PLACES: usize = 0x170;
/// How high and wide a macroblock is.
pub(crate) const SIDE: usize = 16;
/// The newest version of the format that is described.
const NEWEST: u8 = 5;

/// What the standard says of a kind by its number (tables C.1 and C.2).
#[derive(Clone, Copy, Debug)]
struct Kind {
    number: u32,
    /// Bits of a sample; 0 where the picture says it.
    depth: u8,
    /// Which of [`WEIGHTS`], and which of [`BOOKS`], counted from 0.
    weights: u8,
    book: u8,
    /// How many bytes a field or a picture takes, if all do: the second field comes after so many.
    size: u32,
    /// How many samples a line has, if all do. (Some headers say how many are shown: 1920 where 1440 are stored.)
    width: u16,
}

/// A kind of a row of the tables.
const fn kind(number: u32, depth: u8, weights: u8, book: u8, (size, width): (u32, u16)) -> Kind {
    Kind { number, depth, weights, book, size, width }
}

/// All kinds. The last are `DNxHR`, of any size. (For 1271 table D.1 of the standard has the weights of 1235. Films of Avid's own have those of 1241:
/// with them the bars of a test card are even up to their borders, to half a step of 4096, and with the others off by 7 to 18. `FFmpeg` has them too.)
const KINDS: [Kind; 21] = [
    kind(1235, 10, 0, 0, (917_504, 1920)),
    kind(1237, 8, 1, 1, (606_208, 1920)),
    kind(1238, 8, 2, 2, (917_504, 1920)),
    kind(1241, 10, 3, 0, (458_752, 1920)),
    kind(1242, 8, 4, 1, (303_104, 1920)),
    kind(1243, 8, 5, 2, (458_752, 1920)),
    kind(1244, 8, 6, 1, (303_104, 1440)),
    kind(1250, 10, 7, 3, (458_752, 1280)),
    kind(1251, 8, 8, 4, (458_752, 1280)),
    kind(1252, 8, 9, 5, (303_104, 1280)),
    kind(1253, 8, 1, 1, (188_416, 1920)),
    kind(1256, 10, 0, 0, (1_835_008, 1920)),
    kind(1258, 8, 9, 5, (212_992, 960)),
    kind(1259, 8, 1, 1, (417_792, 1440)),
    kind(MIXED, 8, 6, 1, (417_792, 1440)),
    kind(1270, 0, 0, 0, (0, 0)),
    kind(1271, 0, 3, 0, (0, 0)),
    kind(1272, 8, 2, 2, (0, 0)),
    kind(1273, 8, 1, 1, (0, 0)),
    kind(1274, 8, 1, 1, (0, 0)),
    kind(1300, 8, 0, 2, (0, 0)),
];
/// The one that came last, whose bits nobody says: as all others of its years it is of 8.
const NEWER: Kind = kind(1301, 8, 0, 1, (0, 0));
/// The kind whose macroblocks may each be of two fields.
const MIXED: u32 = 1260;
/// By how much numbers are divided where nothing else is said, as a power of 2, and for the kinds 1235, 1241 and 1250 (§10.3.8).
const DIVISOR: u32 = 5;
const SMALL_DIVISOR: u32 = 3;

/// Which of a picture's two fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Whole,
    /// The first line is its own, or that of the other.
    Upper,
    Lower,
}

/// The header of a picture or a field.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Header<'a> {
    kind: Kind,
    width: u16,
    /// Lines of all of the picture, also if this is a field of it.
    height: u16,
    pub(crate) part: Part,
    pub(crate) chroma: Chroma,
    pub(crate) depth: u32,
    /// Each macroblock says whether its red, green and blue are stored as light and two colours.
    pub(crate) is_rgb: bool,
    pub(crate) alpha: Option<Alpha>,
    /// Alpha is stored as it is, and not as waves.
    pub(crate) is_lossless: bool,
    is_interlaced: bool,
    volume: u8,
    pixel: (u16, u16),
    /// How many bytes this has, if that is known.
    size: usize,
    /// Where each row of macroblocks begins, and what that is counted from.
    places: &'a [[u8; 4]],
    data: &'a [u8],
}

impl<'a> Header<'a> {
    /// Of a picture, or of a field.
    pub(crate) fn read(all: &'a [u8]) -> Result<Self, Error> {
        let Some(head) = all.first_chunk::<PLACES>() else { return Err(Error::Truncated) };
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        let number = u32::from_be_bytes([head[0x28], head[0x29], head[0x2A], head[0x2B]]);
        // (Places of 1024 rows, the most there are, would make it that much longer.)
        if !(HEAD..=PLACES + 4 * 1024).contains(&size) || !(1235..=1301).contains(&number) {
            return Err(Error::Corrupt("not a picture of DNxHD"));
        }
        if head[4] == 0 || head[4] > NEWEST {
            return Err(Error::Unsupported("a newer DNxHR"));
        }
        let mut kinds = KINDS.iter().chain([&NEWER]);
        let kind = kinds.find(|own| own.number == number);
        let kind = *kind.ok_or(Error::Unsupported("a kind of DNxHD that is not described"))?;
        let is_sized = kind.size == 0;
        let depth = match (kind.depth, head[0x21].wrapping_shr(5)) {
            (0, 2) => 10,
            (0, 3) => 12,
            (0, _) => return Err(Error::Corrupt("samples of no known size")),
            (own, _) => u32::from(own),
        };
        let format = head[0x2C];
        let is_full = matches!(number, 1256 | 1270 | 1300 | 1301);
        let chroma = match format.wrapping_shr(5) & 3 {
            _ if is_full => Chroma::Full,
            1 if is_sized => Chroma::Quarter,
            _ => Chroma::Half,
        };
        let part = match head[5] & 3 {
            2 => Part::Upper,
            3 => Part::Lower,
            _ => Part::Whole,
        };
        let told = u16::from_be_bytes([head[0x1A], head[0x1B]]);
        let width = if kind.width > 0 { kind.width } else { told };
        let lines = u16::from_be_bytes([head[0x18], head[0x19]]);
        let rows = u16::from_be_bytes([head[0x16C], head[0x16D]]);
        if width == 0 || lines == 0 {
            return Err(Error::Corrupt("a picture without samples"));
        }
        let fits = |lines: u16| usize::from(lines).div_ceil(SIDE) == usize::from(rows);
        // (A field says how many lines it has; of some writers, those of both.)
        let height = match part {
            Part::Whole if fits(lines) => lines,
            Part::Upper | Part::Lower if fits(lines) => lines.saturating_mul(2),
            Part::Upper | Part::Lower if fits(lines.div_ceil(2)) => lines,
            Part::Whole | Part::Upper | Part::Lower => {
                return Err(Error::Corrupt("another number of rows than there are lines for"));
            }
        };
        // (Alpha came with the third version, or with the fourth for the older kinds.)
        let flags = if head[4] >= 3 { head[7] } else { 0 };
        let kind_of = if flags & 4 > 0 { Alpha::Multiplied } else { Alpha::Plain };
        let alpha = (flags & 1 > 0 && (is_sized || head[4] >= 4)).then_some(kind_of);
        let (body, data) = all.split_at_checked(size).unwrap_or((all, &[]));
        let places = body.get(PLACES..).unwrap_or_default().as_chunks::<4>().0;
        let places = places.get(..usize::from(rows)).unwrap_or(places);
        let size_told = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
        // (With alpha it is half as much more.)
        let fixed =
            if alpha.is_some() { kind.size.saturating_add(kind.size / 2) } else { kind.size };
        let own = if kind.size > 0 { fixed } else { size_told };
        Ok(Self {
            kind,
            width,
            height,
            part,
            chroma,
            depth,
            is_rgb: is_full && format & 1 > 0,
            alpha,
            is_lossless: alpha.is_some() && flags & 2 > 0 && number == 1270,
            is_interlaced: head[0x22] & 4 > 0,
            volume: if is_sized { format.wrapping_shr(1) & 3 } else { 0 },
            pixel: (
                u16::from_be_bytes([head[0x1C].wrapping_shr(2) & 3, head[0x1F]]),
                u16::from_be_bytes([head[0x1C] & 3, head[0x20]]),
            ),
            size: usize::try_from(own).unwrap_or(0),
            places,
            data,
        })
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let (width, height) = (u32::from(self.width), u32::from(self.height));
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    /// The header of the other field, if this is of one and that one is there.
    pub(crate) fn other(&self, all: &'a [u8]) -> Option<Self> {
        if self.part == Part::Whole || self.size == 0 {
            return None;
        }
        let other = Self::read(all.get(self.size..)?).ok()?;
        let is_same = (other.kind.number, other.width, other.height)
            == (self.kind.number, self.width, self.height)
            && (other.alpha, other.is_rgb) == (self.alpha, self.is_rgb);
        let is_other = other.part != Part::Whole && other.part != self.part;
        (is_same && is_other).then_some(other)
    }

    /// The data of a row of macroblocks: up to where the next begins. Nothing, if it is not there.
    pub(crate) fn row(&self, row: usize) -> &'a [u8] {
        let place = |row: usize| {
            let own = self.places.get(row)?;
            usize::try_from(u32::from_be_bytes(*own)).ok()
        };
        let Some(own) = place(row).and_then(|from| self.data.get(from..).zip(Some(from))) else {
            return &[];
        };
        let (data, from) = own;
        let next = place(row.saturating_add(1)).and_then(|next| next.checked_sub(from));
        next.and_then(|long| data.get(..long)).unwrap_or(data)
    }

    pub(crate) fn size(&self) -> (usize, usize) {
        (self.width.into(), self.height.into())
    }

    /// Of light and of colours: where there is as much of these, they are as light (table D.11).
    pub(crate) fn weights(&self) -> [&'static Weights; 2] {
        let [first, ..] = &WEIGHTS;
        let [light, colours] = WEIGHTS.get(usize::from(self.kind.weights)).unwrap_or(first);
        [light, if self.chroma == Chroma::Full { light } else { colours }]
    }

    /// Which of [`BOOKS`].
    pub(crate) fn book(&self) -> usize {
        usize::from(self.kind.book).min(BOOKS.len().saturating_sub(1))
    }

    /// By how much its numbers are divided, as a power of 2.
    pub(crate) fn divisor(&self) -> u32 {
        if matches!(self.kind.number, 1235 | 1241 | 1250) { SMALL_DIVISOR } else { DIVISOR }
    }

    pub(crate) fn is_mixed(&self) -> bool {
        self.kind.number == MIXED
    }

    /// What is shown where there is nothing: the middle.
    pub(crate) fn grey(&self) -> u16 {
        1u16.wrapping_shl(self.depth.wrapping_sub(1))
    }

    /// Alpha where there is nothing: what else is there of the picture is seen.
    pub(crate) fn opaque(&self) -> u16 {
        1u16.wrapping_shl(self.depth).wrapping_sub(1)
    }

    pub(crate) fn info(&self) -> Info {
        // (Those of discs have it from their size: 1440 and 960 samples stand for 1920 and 1280.)
        let (across, down) = match self.kind.width {
            0 => self.pixel,
            960 | 1440 => (4, 3),
            _ => (1, 1),
        };
        // (As ITU-T H.273 has them: those of BT.709; of BT.2020, its light made in one of two ways; or nobody knows.)
        let (primaries, transfer, matrix) = match self.volume {
            0 => (1, 1, 1),
            1 => (9, 14, 9),
            2 => (9, 14, 10),
            _ => (2, 2, 2),
        };
        Info {
            width: self.width.into(),
            height: self.height.into(),
            kind: self.kind.number,
            chroma: self.chroma,
            is_rgb: self.is_rgb,
            depth: self.depth,
            alpha: self.alpha,
            is_progressive: !self.is_interlaced && self.part == Part::Whole,
            pixel: (across > 0 && down > 0).then_some((across.into(), down.into())),
            colour: Colour { primaries, transfer, matrix: if self.is_rgb { 0 } else { matrix } },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{KINDS, NEWER};
    use crate::tables::BOOKS;

    #[test]
    fn kinds_are_in_order_and_have_tables() {
        assert!(KINDS.windows(2).all(|own| own[0].number < own[1].number));
        for own in KINDS.iter().chain([&NEWER]) {
            assert!(usize::from(own.weights) < 10 && usize::from(own.book) < BOOKS.len());
        }
    }

    /// A unit of 1241 has 458,752 bytes, of which 640 are its header and 4 its end (table C.1): all are whole pages of 4096.
    #[test]
    fn sizes_are_whole_pages() {
        assert!(KINDS.iter().all(|own| own.size % 4096 == 0));
    }
}
