#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! A TGA (Truevision, 2.0) decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every
//! limit enforced and all work paid for before it is done.
//!
//! [`probe`] reads the header; [`decode`] gives the picture, grey or in colours and with alpha as the file
//! has it: with a palette, in 15, 16, 24 or 32 bits, packed in runs or not, from any corner. A file
//! cut short is given as far as it goes: what is missing is 0, and [`Image::complete`] says so.
//!
//! **A TGA begins with nothing that marks it as one.** [`probe`] takes only a header that is right in all it
//! says, but some files of other kinds are so too: ask it last, or by the file's name.

pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a pixel, and a byte of the file.
const PIXEL_WORK: u64 = 8;
const BYTE_WORK: u64 = 3;
/// A header's length.
const HEAD: usize = 18;

/// Why a TGA could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// Not a valid TGA.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; refused before it began.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the TGA data is truncated"),
            Self::Corrupt(what) => write!(f, "corrupt TGA: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} TGA is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the TGA needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the TGA"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    /// The format's own largest side (its fields are 16 bits), 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 65_535, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What the header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub channels: Channels,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there and right.
    pub complete: bool,
}

/// How a pixel is written, and an entry of a palette.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Grey,
    GreyAlpha,
    /// Five bits a colour in two bytes, the highest blue last, and one that may be alpha.
    Fives {
        alpha: bool,
    },
    /// Blue, green and red.
    Three,
    /// And alpha.
    Four,
}

/// What a file's alpha is worth.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Alpha {
    /// Nothing: the file says it has none.
    None,
    Straight,
    /// The colours are less by it already.
    Multiplied,
    /// The header counts no bits of it, and nothing else speaks of it.
    Unsaid,
}

struct File<'a> {
    info: Info,
    size: Size,
    /// How pixels are written; or, with a palette, how its entries are.
    kind: Kind,
    palette: Option<Palette<'a>>,
    packed: bool,
    from_right: bool,
    from_top: bool,
    alpha: Alpha,
    rest: &'a [u8],
}

struct Palette<'a> {
    /// The number its first entry has.
    first: usize,
    entries: &'a [u8],
    /// Whether pixels are numbers of two bytes.
    wide: bool,
}

/// What is said of a file that is no TGA.
const NONE: Error = Error::Corrupt("no header a TGA has");

/// What a file of version 2.0 says of its alpha, near its end.
fn said(data: &[u8]) -> Option<Alpha> {
    let (_, foot) = data.split_last_chunk::<26>()?;
    if !foot.ends_with(b"TRUEVISION-XFILE.\0") {
        return None;
    }
    let [a, b, c, d, ..] = *foot;
    let at = usize::try_from(u32::from_le_bytes([a, b, c, d])).ok().filter(|&at| at > 0)?;
    // (The last of 495 bytes.)
    match data.get(at.checked_add(494)?)? {
        0..=2 => Some(Alpha::None),
        3 => Some(Alpha::Straight),
        4 => Some(Alpha::Multiplied),
        _ => None,
    }
}

impl Kind {
    fn bytes(self) -> usize {
        match self {
            Self::Grey => 1,
            Self::GreyAlpha | Self::Fives { .. } => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }

    fn channels(self) -> Channels {
        match self {
            Self::Grey => Channels::GREY,
            Self::GreyAlpha => Channels::new(2, true).unwrap_or(Channels::GREY),
            Self::Fives { alpha: false } | Self::Three => Channels::RGB,
            Self::Fives { alpha: true } | Self::Four => Channels::RGBA,
        }
    }

    /// A pixel as its channels, as many as it has.
    fn read(self, raw: &[u8]) -> [u8; 4] {
        match (self, raw) {
            (Self::Grey, &[v]) => [v, 0, 0, 0],
            (Self::GreyAlpha, &[v, a]) => [v, a, 0, 0],
            (Self::Fives { .. }, &[low, high]) => {
                let v = u16::from_le_bytes([low, high]);
                // (To the nearest: 31 is 255.)
                let five = |by: u32| {
                    let v = (v.wrapping_shr(by) & 31).wrapping_mul(255).wrapping_add(15);
                    u8::try_from(v / 31).unwrap_or(u8::MAX)
                };
                [five(10), five(5), five(0), if v & 0x8000 == 0 { 0 } else { 255 }]
            }
            (Self::Three, &[b, g, r]) => [r, g, b, 255],
            (Self::Four, &[b, g, r, a]) => [r, g, b, a],
            _ => [0; 4],
        }
    }
}

impl<'a> File<'a> {
    fn read(data: &'a [u8], limits: Limits) -> Result<Self, Error> {
        let (head, rest) = data.split_first_chunk::<HEAD>().ok_or(Error::Truncated)?;
        let [name, mapped, kind, f0, f1, c0, c1, entry, _, _, _, _, w0, w1, h0, h1, bits, how] =
            *head;
        let (packed, kind) = (kind & 8 != 0, kind & !8);
        let alpha_bits = how & 15;
        let one = alpha_bits == 1;
        let of = |bits: u8| match bits {
            15 => Ok(Kind::Fives { alpha: false }),
            16 => Ok(Kind::Fives { alpha: one }),
            24 => Ok(Kind::Three),
            32 => Ok(Kind::Four),
            _ => Err(NONE),
        };
        let mut own = match (kind, bits) {
            (1, 8 | 16) if mapped == 1 => of(entry)?,
            (2, _) => of(bits)?,
            (3, 8) => Kind::Grey,
            (3, 16) => Kind::GreyAlpha,
            _ => return Err(NONE),
        };
        // (The two highest bits are of a way to store rows that nothing has.)
        if mapped > 1 || how & 0xC0 != 0 {
            return Err(NONE);
        }
        let (width, height) =
            (u32::from(u16::from_le_bytes([w0, w1])), u32::from(u16::from_le_bytes([h0, h1])));
        let size = Size::new(width, height).ok_or(NONE)?;
        // A name, and a palette, which one that needs none may have too.
        let rest = rest.get(usize::from(name)..).unwrap_or_default();
        let count = if mapped == 1 { usize::from(u16::from_le_bytes([c0, c1])) } else { 0 };
        if kind == 1 && count == 0 {
            return Err(NONE);
        }
        let len = count.saturating_mul(usize::from(entry.div_ceil(8)));
        let (entries, rest) = rest.split_at_checked(len).unwrap_or((rest, &[]));
        let palette = (kind == 1).then(|| Palette {
            first: usize::from(u16::from_le_bytes([f0, f1])),
            entries,
            wide: bits == 16,
        });
        let alpha =
            said(data).unwrap_or(if alpha_bits > 0 { Alpha::Straight } else { Alpha::Unsaid });
        if alpha == Alpha::None && own == (Kind::Fives { alpha: true }) {
            own = Kind::Fives { alpha: false };
        }
        let channels = match own {
            Kind::Four if alpha == Alpha::None => Channels::RGB,
            Kind::Grey | Kind::GreyAlpha | Kind::Fives { .. } | Kind::Three | Kind::Four => {
                own.channels()
            }
        };
        if width > limits.max_side || height > limits.max_side || size.pixels() > limits.max_pixels
        {
            return Err(Error::TooLarge { width, height });
        }
        Ok(Self {
            info: Info { width, height, channels },
            size,
            kind: own,
            palette,
            packed,
            from_right: how & 0x10 != 0,
            from_top: how & 0x20 != 0,
            alpha,
            rest,
        })
    }
}

/// What the header says.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    File::read(data, limits).map(|file| file.info)
}

/// The picture.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], which also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    *work = 0;
    let file = File::read(data, limits)?;
    let channels = file.info.channels;
    let len = paranoid_pixels::sample_len(file.size, channels).map_err(|_e| Error::OutOfMemory)?;
    let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK);
    let cost = file.size.pixels().saturating_mul(PIXEL_WORK).saturating_add(bytes);
    if cost > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = cost;
    let mut samples = Vec::new();
    samples.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    samples.resize(len, 0u8);
    let width = usize::try_from(file.info.width).unwrap_or(usize::MAX);
    let mut complete = match channels.count() {
        1 => file.pixels::<1>(&mut samples, width),
        2 => file.pixels::<2>(&mut samples, width),
        3 => file.pixels::<3>(&mut samples, width),
        _ => file.pixels::<4>(&mut samples, width),
    };
    if channels == Channels::RGBA {
        let pixels = samples.as_chunks_mut::<4>().0;
        match file.alpha {
            // Many files leave it 0 and mean nothing by it: a picture all of which is clear is none.
            Alpha::Unsaid if complete && pixels.iter().all(|pixel| pixel[3] == 0) => {
                for pixel in pixels {
                    pixel[3] = 255;
                }
            }
            Alpha::Multiplied => {
                for [red, green, blue, alpha] in pixels {
                    let own = u16::from(*alpha);
                    for v in [red, green, blue] {
                        let sum = u16::from(*v).wrapping_mul(255).wrapping_add(own / 2);
                        *v = u8::try_from(sum.checked_div(own).unwrap_or(0)).unwrap_or(u8::MAX);
                    }
                }
            }
            Alpha::None | Alpha::Straight | Alpha::Unsaid => {}
        }
    }
    complete &= file.palette.as_ref().is_none_or(|palette| !palette.entries.is_empty());
    let raster = Raster::new(file.size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}

/// The first `N` of a pixel's channels.
fn some<const N: usize>(pixel: [u8; 4]) -> [u8; N] {
    pixel.first_chunk::<N>().copied().unwrap_or([0; N])
}

impl File<'_> {
    /// Decodes into pixels of `N` channels; whether all of them were there.
    fn pixels<const N: usize>(&self, samples: &mut [u8], width: usize) -> bool {
        let out = samples.as_chunks_mut::<N>().0;
        let whole = if let Some(palette) = &self.palette {
            // (A table of all numbers of a byte; of two bytes they are looked up as they come.)
            let per = self.kind.bytes();
            let of = |number: usize| {
                let at = number.checked_sub(palette.first)?.checked_mul(per)?;
                let raw = palette.entries.get(at..at.checked_add(per)?)?;
                Some(some::<N>(self.kind.read(raw)))
            };
            if palette.wide {
                self.unpack(2, out, |raw| {
                    let &[low, high] = raw else { return None };
                    of(usize::from(u16::from_le_bytes([low, high])))
                })
            } else {
                let mut colours = [None; 256];
                for (slot, number) in colours.iter_mut().zip(0..) {
                    *slot = of(number);
                }
                self.unpack(1, out, |raw| {
                    colours.get(usize::from(*raw.first()?)).copied().flatten()
                })
            }
        } else {
            let kind = self.kind;
            self.unpack(kind.bytes(), out, |raw| Some(some::<N>(kind.read(raw))))
        };
        if self.from_right {
            for row in out.chunks_mut(width.max(1)) {
                row.reverse();
            }
        }
        if !self.from_top {
            let mut rows = out.chunks_mut(width.max(1));
            while let (Some(above), Some(below)) = (rows.next(), rows.next_back()) {
                for (above, below) in above.iter_mut().zip(below) {
                    std::mem::swap(above, below);
                }
            }
        }
        whole
    }

    /// The pixels as they are stored, of `per` bytes each; whether there were enough, and all were some.
    fn unpack<const N: usize>(
        &self,
        per: usize,
        out: &mut [[u8; N]],
        read: impl Fn(&[u8]) -> Option<[u8; N]>,
    ) -> bool {
        let per = per.max(1);
        let mut whole = true;
        let mut put = |slot: &mut [u8; N], pixel: Option<[u8; N]>| {
            whole &= pixel.is_some();
            *slot = pixel.unwrap_or([0; N]);
        };
        if !self.packed {
            let enough = self.rest.len() >= out.len().saturating_mul(per);
            for (slot, raw) in out.iter_mut().zip(self.rest.chunks_exact(per)) {
                put(slot, read(raw));
            }
            return whole && enough;
        }
        // Packets of up to 128 pixels: one over and over, or each by itself. They may go on to the next row.
        let mut rest = self.rest;
        let mut left = out;
        while !left.is_empty() {
            let Some((&packet, after)) = rest.split_first() else { return false };
            let count = usize::from(packet & 0x7F).wrapping_add(1).min(left.len());
            let Some((own, further)) = left.split_at_mut_checked(count) else { return false };
            left = further;
            if packet & 0x80 != 0 {
                let Some((raw, after)) = after.split_at_checked(per) else { return false };
                let pixel = read(raw);
                for slot in own {
                    put(slot, pixel);
                }
                rest = after;
            } else {
                let bytes = count.wrapping_mul(per);
                let (raw, after, enough) = match after.split_at_checked(bytes) {
                    Some((raw, after)) => (raw, after, true),
                    None => (after, &[][..], false),
                };
                for (slot, raw) in own.iter_mut().zip(raw.chunks_exact(per)) {
                    put(slot, read(raw));
                }
                if !enough {
                    return false;
                }
                rest = after;
            }
        }
        whole
    }
}
