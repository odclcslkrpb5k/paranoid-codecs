//! What pixels are stored as, by the names and numbers files have for it.

/// Flags of what is said of pixels: there is alpha; only that; a name or number (four letters); a palette; colours by
/// masks; grey.
const ALPHA: u32 = 1;
const ONLY_ALPHA: u32 = 2;
pub(crate) const NAMED: u32 = 4;
const PALETTE: u32 = 0x20;
const COLOURS: u32 = 0x40;
const GREY: u32 = 0x2_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Bits of a number of so many bytes: those of red, green, blue and alpha. Grey is where only red is.
    Masks {
        bytes: usize,
        masks: [u32; 4],
    },
    /// Bytes that are numbers of 256 colours.
    Palette,
    /// So many numbers: bytes with a sign, 16 bits, those with a sign.
    Signed(usize),
    Words(usize),
    SignedWords(usize),
    /// Light.
    Halves(usize),
    Floats(usize),
    /// Light in 32 bits: small floats of 11, 11 and 10 bits; and three numbers of 9 with an exponent for all.
    Small,
    Shared,
    /// Squares of 4 by 4.
    Bc1,
    Bc2,
    Bc3,
    Bc4 {
        signed: bool,
    },
    Bc5 {
        signed: bool,
    },
    Bc6 {
        signed: bool,
    },
    Bc7,
}

/// Four masks of so many bits each, red's the lowest.
const fn masks(bytes: usize, red: u32, green: u32, blue: u32, alpha: u32) -> Kind {
    Kind::Masks { bytes, masks: [red, green, blue, alpha] }
}

impl Kind {
    /// By DXGI's numbers; and whether it has alpha.
    pub(crate) fn numbered(number: u32) -> Option<(Self, bool)> {
        Some(match number {
            1 | 2 => (Self::Floats(4), true),
            5 | 6 => (Self::Floats(3), false),
            9 | 10 => (Self::Halves(4), true),
            11 => (Self::Words(4), true),
            13 => (Self::SignedWords(4), true),
            15 | 16 => (Self::Floats(2), false),
            23 | 24 => (masks(4, 0x3FF, 0xF_FC00, 0x3FF0_0000, 0xC000_0000), true),
            26 => (Self::Small, false),
            27..=29 => (masks(4, 0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000), true),
            31 => (Self::Signed(4), true),
            33 | 34 => (Self::Halves(2), false),
            35 => (Self::Words(2), false),
            37 => (Self::SignedWords(2), false),
            39..=41 => (Self::Floats(1), false),
            48 | 49 => (masks(2, 0xFF, 0xFF00, 0, 0), false),
            51 => (Self::Signed(2), false),
            53 | 54 => (Self::Halves(1), false),
            55 | 56 => (Self::Words(1), false),
            58 => (Self::SignedWords(1), false),
            60 | 61 => (masks(1, 0xFF, 0, 0, 0), false),
            63 => (Self::Signed(1), false),
            65 => (masks(1, 0, 0, 0, 0xFF), true),
            67 => (Self::Shared, false),
            70..=72 => (Self::Bc1, true),
            73..=75 => (Self::Bc2, true),
            76..=78 => (Self::Bc3, true),
            79 | 80 => (Self::Bc4 { signed: false }, false),
            81 => (Self::Bc4 { signed: true }, false),
            82 | 83 => (Self::Bc5 { signed: false }, false),
            84 => (Self::Bc5 { signed: true }, false),
            85 => (masks(2, 0xF800, 0x7E0, 0x1F, 0), false),
            86 => (masks(2, 0x7C00, 0x3E0, 0x1F, 0x8000), true),
            87 | 90 | 91 => (masks(4, 0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000), true),
            88 | 92 | 93 => (masks(4, 0xFF_0000, 0xFF00, 0xFF, 0), false),
            94 | 95 => (Self::Bc6 { signed: false }, false),
            96 => (Self::Bc6 { signed: true }, false),
            97..=99 => (Self::Bc7, true),
            115 => (masks(2, 0xF00, 0xF0, 0xF, 0xF000), true),
            191 => (masks(2, 0xF000, 0xF00, 0xF0, 0xF), true),
            _ => return None,
        })
    }

    /// By four letters, or a number in their place.
    pub(crate) fn named(code: u32) -> Option<(Self, bool)> {
        Some(match &code.to_le_bytes() {
            b"DXT1" => (Self::Bc1, true),
            b"DXT2" | b"DXT3" => (Self::Bc2, true),
            b"DXT4" | b"DXT5" => (Self::Bc3, true),
            b"ATI1" | b"BC4U" => (Self::Bc4 { signed: false }, false),
            b"BC4S" => (Self::Bc4 { signed: true }, false),
            b"ATI2" | b"BC5U" => (Self::Bc5 { signed: false }, false),
            b"BC5S" => (Self::Bc5 { signed: true }, false),
            _ => match code {
                36 => (Self::Words(4), true),
                110 => (Self::SignedWords(4), true),
                111 => (Self::Halves(1), false),
                112 => (Self::Halves(2), false),
                113 => (Self::Halves(4), true),
                114 => (Self::Floats(1), false),
                115 => (Self::Floats(2), false),
                116 => (Self::Floats(4), true),
                _ => return None,
            },
        })
    }

    /// By what is said of its bits.
    pub(crate) fn plain(flags: u32, bits: u32, own: [u32; 4]) -> Option<(Self, bool)> {
        let bytes = usize::try_from(bits / 8).ok().filter(|bytes| (1..=4).contains(bytes))?;
        let [red, green, blue, alpha] = own;
        if flags & PALETTE != 0 {
            return (bytes == 1).then_some((Self::Palette, false));
        }
        let clear = flags & ALPHA != 0 && alpha != 0;
        let alpha = if clear { alpha } else { 0 };
        if flags & COLOURS != 0 {
            Some((masks(bytes, red, green, blue, alpha), clear))
        } else if flags & GREY != 0 {
            Some((masks(bytes, red, 0, 0, alpha), clear))
        } else if flags & ONLY_ALPHA != 0 {
            let [.., alpha] = own;
            Some((masks(bytes, 0, 0, 0, alpha), true))
        } else {
            None
        }
    }

    pub(crate) fn is_light(self) -> bool {
        use Kind::{Bc6, Floats, Halves, Shared, Small};
        matches!(self, Halves(_) | Floats(_) | Small | Shared | Bc6 { .. })
    }

    pub(crate) fn is_hard(self) -> bool {
        matches!(self, Self::Bc6 { .. } | Self::Bc7)
    }

    /// How many bytes a square of 4 by 4 has, if it is one of those.
    pub(crate) fn square(self) -> Option<usize> {
        match self {
            Self::Bc1 | Self::Bc4 { .. } => Some(8),
            Self::Bc2 | Self::Bc3 | Self::Bc5 { .. } | Self::Bc6 { .. } | Self::Bc7 => Some(16),
            Self::Masks { .. }
            | Self::Palette
            | Self::Small
            | Self::Shared
            | Self::Signed(_)
            | Self::Words(_)
            | Self::SignedWords(_)
            | Self::Halves(_)
            | Self::Floats(_) => None,
        }
    }

    /// How many bytes a pixel has. (Of those in squares, none.)
    pub(crate) fn pixel(self) -> usize {
        match self {
            Self::Masks { bytes, .. } => bytes,
            Self::Palette => 1,
            Self::Signed(count) => count,
            Self::Words(count) | Self::SignedWords(count) | Self::Halves(count) => {
                count.saturating_mul(2)
            }
            Self::Floats(count) => count.saturating_mul(4),
            Self::Small | Self::Shared => 4,
            Self::Bc1
            | Self::Bc2
            | Self::Bc3
            | Self::Bc4 { .. }
            | Self::Bc5 { .. }
            | Self::Bc6 { .. }
            | Self::Bc7 => 0,
        }
    }

    /// How many bytes a picture has.
    pub(crate) fn len(self, width: u32, height: u32) -> usize {
        let whole = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
        let (across, down, each) = match self.square() {
            Some(each) => (width.div_ceil(4), height.div_ceil(4), each),
            None => (width, height, self.pixel()),
        };
        whole(across).saturating_mul(whole(down)).saturating_mul(each)
    }
}
