//! What a film says of its pictures before the first one, as AVI and MOV files have it.

use crate::{Error, OPAQUE};

/// One of the codecs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Cinepak,
    /// Microsoft Video 1.
    Video1,
    /// Microsoft RLE, that of BMP files.
    Rle,
    /// `QuickTime` Animation.
    Animation,
    /// `QuickTime` Video, called "road pizza" by those who wrote it.
    Video,
    /// `QuickTime` Graphics.
    Graphics,
    /// Flash Screen Video, `FSV1`.
    Screen,
    /// Its second version, `FSV2`.
    Screen2,
}

/// Red, green and blue of 256 colours.
pub type Palette = [[u8; 3]; 256];

/// What is known of pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    /// Bits of a pixel as it is stored: 1, 2, 4, 8, 16, 24 or 32.
    pub bits: u8,
    /// What the numbers of colours mean, where pixels are such numbers.
    pub palette: Option<Palette>,
}

/// How long the description of a picture is in Windows, before its palette.
const WINDOWS: usize = 40;
/// Where a palette is in the description of a `QuickTime` track.
const TABLE: usize = 78;

fn two(all: &[u8], at: usize) -> Option<u16> {
    all.get(at..)?.first_chunk().map(|own| u16::from_be_bytes(*own))
}

fn four(all: &[u8]) -> Option<u32> {
    all.first_chunk().map(|own| u32::from_be_bytes(*own))
}

fn little(all: &[u8], at: usize) -> Option<u32> {
    all.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

impl Setup {
    /// Out of what an AVI file has of a track (`strf`), or Matroska for a codec that is called `V_MS/VFW/FOURCC`: a `BITMAPINFOHEADER`, and its palette. None,
    /// if it is of no codec that is known here, or too short.
    #[must_use]
    pub fn of_windows(format: &[u8]) -> Option<Self> {
        let name: [u8; 4] = format.get(16..20)?.try_into().ok()?;
        let bits = u8::try_from(little(format, 12)?.wrapping_shr(16)).ok()?;
        let codec = match &name.map(|own| own.to_ascii_lowercase()) {
            b"cvid" => Codec::Cinepak,
            b"cram" | b"msvc" | b"wham" => Codec::Video1,
            [1 | 2, 0, 0, 0] | b"rle " | b"mrle" | b"rle8" | b"rle4" => Codec::Rle,
            b"azpr" | b"rpza" => Codec::Video,
            b"smc " => Codec::Graphics,
            _ => return None,
        };
        // (Below 0 is a height from the top down; these codecs do not go by it.)
        let height = little(format, 8)?.cast_signed().unsigned_abs();
        let palette = (bits <= 8).then(|| blues(format.get(WINDOWS..).unwrap_or_default()));
        Some(Self { codec, width: little(format, 4)?, height, bits, palette })
    }

    /// Out of what a MOV file has of a track (`stsd`): one description of samples after the other, each with its length and the codec's name before it, and
    /// which of them is meant. None, if there is no such one, its codec is not known here, or it is too short. (Matroska has only one, for `V_QUICKTIME`, and
    /// it may be without its length.)
    #[must_use]
    pub fn of_quicktime(descriptions: &[u8], which: usize) -> Option<Self> {
        /// This much more says that the palette is one of greys.
        const GREY: u16 = 32;
        let mut rest = descriptions;
        for _ in 0..which {
            let long = usize::try_from(four(rest)?).ok().filter(|own| *own >= 8)?;
            rest = rest.get(long..)?;
        }
        if rest.first() == Some(&0) {
            let long = usize::try_from(four(rest)?).ok()?;
            rest = rest.get(4..long.min(rest.len()))?;
        }
        let (name, description) = rest.split_first_chunk()?;
        let codec = match name {
            b"cvid" => Codec::Cinepak,
            b"rle " => Codec::Animation,
            b"rpza" => Codec::Video,
            b"smc " => Codec::Graphics,
            b"CRAM" | b"msvc" | b"MSVC" => Codec::Video1,
            _ => return None,
        };
        let depth = two(description, 74)?;
        let is_grey = depth > GREY;
        let bits = u8::try_from(if is_grey { depth.wrapping_sub(GREY) } else { depth }).ok()?;
        let has_table = two(description, 76) == Some(0);
        let palette = (bits <= 8).then(|| {
            if is_grey {
                greys(bits)
            } else if has_table {
                table(description.get(TABLE..).unwrap_or_default())
            } else {
                usual(bits)
            }
        });
        // (Cinepak has its greys as they are, without numbers.)
        let palette = palette.filter(|_| !(is_grey && codec == Codec::Cinepak));
        let side = |at| two(description, at).map(u32::from);
        Some(Self { codec, width: side(24)?, height: side(26)?, bits, palette })
    }

    /// Of Flash Screen Video, by any sample of a film: each says how large the pictures are. None, if it is too short.
    #[must_use]
    pub fn of_screen(sample: &[u8], is_second: bool) -> Option<Self> {
        let (width, height) = crate::screen::sides_of(sample)?;
        let codec = if is_second { Codec::Screen2 } else { Codec::Screen };
        Some(Self { codec, width, height, bits: 24, palette: None })
    }

    /// Whether it is Flash Screen Video; and if so, whether it is the second version.
    pub(crate) fn screen(&self) -> Option<bool> {
        match self.codec {
            Codec::Screen => Some(false),
            Codec::Screen2 => Some(true),
            Codec::Cinepak
            | Codec::Video1
            | Codec::Rle
            | Codec::Animation
            | Codec::Video
            | Codec::Graphics => None,
        }
    }

    /// Whether pictures can be of so many bits.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let is_known = match self.codec {
            // (Other numbers than 8 mean nothing: AVI files say 24, and some 12, 16 or 32.)
            Codec::Cinepak | Codec::Video | Codec::Screen | Codec::Screen2 => true,
            Codec::Video1 => matches!(self.bits, 8 | 16),
            Codec::Rle => matches!(self.bits, 4 | 8),
            Codec::Animation => matches!(self.bits, 1 | 2 | 4 | 8 | 16 | 24 | 32),
            Codec::Graphics => self.bits == 8,
        };
        if is_known { Ok(()) } else { Err(Error::Unsupported("pixels of so many bits")) }
    }

    /// Whether what is stored are numbers of colours.
    pub(crate) fn has_palette(&self) -> bool {
        match self.codec {
            Codec::Cinepak => self.bits == 8 && self.palette.is_some(),
            Codec::Video | Codec::Screen | Codec::Screen2 => false,
            Codec::Video1 | Codec::Rle | Codec::Animation | Codec::Graphics => self.bits <= 8,
        }
    }
}

/// Changes a palette as a chunk of an AVI file says (`xxpc`): the first number, how many (0 for 256), two bytes that mean nothing; and red, green, blue and
/// one more for each.
pub fn repaint(palette: &mut Palette, chunk: &[u8]) {
    let Some(([first, count, _, _], colours)) = chunk.split_first_chunk() else { return };
    let count = if *count == 0 { 256 } else { usize::from(*count) };
    let to = palette.iter_mut().skip(usize::from(*first)).take(count);
    for (to, [r, g, b, _]) in to.zip(colours.as_chunks().0) {
        *to = [*r, *g, *b];
    }
}

/// The palette of a Windows file: blue, green, red and nothing, for each colour. Those that are not there are black.
fn blues(all: &[u8]) -> Palette {
    let mut own = [[0; 3]; 256];
    for (to, [b, g, r, _]) in own.iter_mut().zip(all.as_chunks().0) {
        *to = [*r, *g, *b];
    }
    own
}

/// The palette of a MOV file: the number of the first colour, that of the last, and then four numbers of 16 bits for each, the first of which means nothing.
fn table(all: &[u8]) -> Palette {
    let mut own = [[0; 3]; 256];
    let first = usize::from(two(all, 2).unwrap_or(0));
    let last = usize::from(two(all, 6).unwrap_or(0));
    let count = last.saturating_add(1).saturating_sub(first);
    let colours = all.get(8..).unwrap_or_default().as_chunks().0;
    for (to, [_, _, r, _, g, _, b, _]) in own.iter_mut().skip(first).zip(colours).take(count) {
        *to = [*r, *g, *b];
    }
    own
}

/// Greys, from white to black.
fn greys(bits: u8) -> Palette {
    let last = 1u32.wrapping_shl(bits.into()).saturating_sub(1).clamp(1, 255);
    let mut own = [[0; 3]; 256];
    for (to, number) in own.iter_mut().zip(0..=last) {
        let dark = number.saturating_mul(255).checked_div(last).unwrap_or(0);
        *to = [u8::try_from(255u32.saturating_sub(dark)).unwrap_or(0); 3];
    }
    own
}

/// The 16 colours of the Macintosh, which it has where a film says no others.
const SIXTEEN: [[u8; 3]; 16] = [
    [0xFF, 0xFF, 0xFF],
    [0xFC, 0xF3, 0x05],
    [0xFF, 0x64, 0x02],
    [0xDD, 0x08, 0x06],
    [0xF2, 0x08, 0x84],
    [0x46, 0x00, 0xA5],
    [0x00, 0x00, 0xD4],
    [0x02, 0xAB, 0xEA],
    [0x1F, 0xB7, 0x14],
    [0x00, 0x64, 0x11],
    [0x56, 0x2C, 0x05],
    [0x90, 0x71, 0x3A],
    [0xC0, 0xC0, 0xC0],
    [0x80, 0x80, 0x80],
    [0x40, 0x40, 0x40],
    [0x00, 0x00, 0x00],
];

/// The palette of the Macintosh for so many bits: of 8, six steps of red, of green and of blue, all with each other but for black; ten more of each of the
/// three, and of grey; and black.
fn usual(bits: u8) -> Palette {
    /// The steps that all are made of, and those between them.
    const STEPS: [u8; 6] = [0xFF, 0xCC, 0x99, 0x66, 0x33, 0];
    const BETWEEN: [u8; 10] = [0xEE, 0xDD, 0xBB, 0xAA, 0x88, 0x77, 0x55, 0x44, 0x22, 0x11];
    let mut own = [[0; 3]; 256];
    match bits {
        1 | 2 => return greys(bits),
        4 => {
            for (to, from) in own.iter_mut().zip(SIXTEEN) {
                *to = from;
            }
            return own;
        }
        _ => {}
    }
    let steps = STEPS
        .iter()
        .flat_map(|r| STEPS.iter().flat_map(move |g| STEPS.iter().map(move |b| [*r, *g, *b])));
    let ways: [fn(u8) -> [u8; 3]; 4] =
        [|own| [own, 0, 0], |own| [0, own, 0], |own| [0, 0, own], |own| [own; 3]];
    let more = ways.iter().flat_map(|way| BETWEEN.iter().map(move |own| way(*own)));
    for (to, from) in own.iter_mut().zip(steps.take(215).chain(more)) {
        *to = from;
    }
    own
}

/// A palette as pixels have it.
pub(crate) fn packed(own: &Palette) -> [u32; 256] {
    own.map(|[r, g, b]| u32::from_be_bytes([r, g, b, OPAQUE]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_of_the_macintosh() {
        let own = usual(8);
        assert_eq!(own[..2], [[255; 3], [255, 255, 0xCC]]);
        assert_eq!(own[214..217], [[0, 0, 0x33], [0xEE, 0, 0], [0xDD, 0, 0]]);
        assert_eq!(own[245..], {
            let mut all = BLACKS;
            for (to, own) in all.iter_mut().zip([0xEEu8, 0xDD, 0xBB, 0xAA, 0x88, 0x77, 0x55, 0x44])
            {
                *to = [own; 3];
            }
            (all[8], all[9]) = ([0x22; 3], [0x11; 3]);
            all
        });
        assert_eq!(greys(4)[..3], [[255; 3], [238; 3], [221; 3]]);
        assert_eq!((greys(1)[0], greys(1)[1], greys(8)[255]), ([255; 3], [0; 3], [0; 3]));
    }

    /// The last eleven are greys and black.
    const BLACKS: [[u8; 3]; 11] = [[0; 3]; 11];
}
