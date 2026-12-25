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
//! A decoder of Radiance's pictures (.hdr, .pic) held to the Paranoid standard (docs/plan.md): no `unsafe`, no
//! panics, every limit enforced and all work paid for before it is done.
//!
//! They hold light, which may be brighter than white. [`decode`] gives a picture to show, 8 bits, and
//! [`decode_light`] the light itself. [`probe`] says how large it is. A file cut short is shown as far as it goes.

mod rows;

pub use paranoid_pixels::{Channels, Light, Look, Raster, Size};
use paranoid_pixels::{Primaries, Shade};
use std::fmt;

/// Units of work a pixel, unpacked and made one to show or put in its place; and a byte of what comes before.
const PIXEL_WORK: u64 = 16;
const HEAD_WORK: u64 = 2;
/// The most there may be before the pixels, in bytes.
const MAX_HEAD: usize = 1 << 16;

/// Why a Radiance picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid Radiance picture this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid Radiance picture.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; what would is not begun.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the Radiance picture data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported Radiance picture: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt Radiance picture: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} Radiance picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the Radiance picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the Radiance picture"),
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
    /// 2^24 a side, 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What a file says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there. What was not is black.
    pub complete: bool,
}

/// What comes before the pixels.
struct Head {
    /// How many rows are stored and how long each is; they are columns when `turned`.
    count: u32,
    len: u32,
    turned: bool,
    /// The last comes first: of rows, and in a row.
    back: (bool, bool),
    /// To sRGB's colours, unless they are.
    colours: Option<[[f32; 3]; 3]>,
    /// Where the pixels begin.
    end: usize,
}

/// Radiance's own colours, whose white has as much of each. Files seldom say so, and are then taken for sRGB's,
/// as others do; but colours stored as XYZ were made from these.
const OWN: Primaries = Primaries([[0.64, 0.33], [0.29, 0.6], [0.15, 0.06], [1.0 / 3.0, 1.0 / 3.0]]);

/// `PRIMARIES=`: x and y of red, green, blue and white.
fn primaries(text: &[u8]) -> Option<Primaries> {
    let mut numbers = std::str::from_utf8(text).ok()?.split_ascii_whitespace();
    let mut all = [[0.0f32; 2]; 4];
    for slot in all.iter_mut().flatten() {
        *slot = numbers.next()?.parse().ok()?;
    }
    Some(Primaries(all))
}

/// How large: `-Y 480 +X 640`, which way it goes along each side and how far, rows first. Whether it is along x;
/// whether it goes back; how far.
fn side(sign: Option<&str>, much: Option<&str>) -> Option<(bool, bool, u32)> {
    let (along, plus) = match sign? {
        "+X" => (true, true),
        "-X" => (true, false),
        "+Y" => (false, true),
        "-Y" => (false, false),
        _ => return None,
    };
    // (Up is plus, and pictures begin above.)
    Some((along, along != plus, much?.parse().ok()?))
}

impl Head {
    fn read(data: &[u8], limits: Limits, work: &mut u64) -> Result<Self, Error> {
        if !data.starts_with(b"#?") {
            let short = data.len() < 2 && b"#?".starts_with(data);
            return Err(if short {
                Error::Truncated
            } else {
                Error::Corrupt("it does not begin as one")
            });
        }
        let head = data.get(..MAX_HEAD).unwrap_or(data);
        spend(
            work,
            limits,
            u64::try_from(head.len()).unwrap_or(u64::MAX).saturating_mul(HEAD_WORK),
        )?;
        let (mut colours, mut xyz) = (Primaries::SRGB, false);
        let mut rest = head;
        let mut next = || {
            // (The last has an end too: pixels follow.)
            let mut two = rest.splitn(2, |&v| v == b'\n');
            let (line, after) = (two.next()?, two.next()?);
            rest = after;
            let end = head.len().saturating_sub(after.len());
            Some((line.strip_suffix(b"\r").unwrap_or(line), end))
        };
        loop {
            let (line, _) = next().ok_or(Error::Truncated)?;
            if line.is_empty() {
                break;
            }
            if let Some(format) = line.strip_prefix(b"FORMAT=") {
                match format.trim_ascii() {
                    b"32-bit_rle_rgbe" => {}
                    b"32-bit_rle_xyze" => xyz = true,
                    _ => return Err(Error::Unsupported("pixels of a kind that is not known")),
                }
            } else if let Some(own) = line.strip_prefix(b"PRIMARIES=") {
                colours = primaries(own).unwrap_or(colours);
            }
        }
        let (line, end) = next().ok_or(Error::Truncated)?;
        let size = std::str::from_utf8(line).ok();
        let mut words = size.unwrap_or_default().split_ascii_whitespace();
        let first = side(words.next(), words.next());
        let second = side(words.next(), words.next());
        let (Some((turned, back, count)), Some((along, back2, len))) = (first, second) else {
            return Err(Error::Corrupt("how large it is cannot be read"));
        };
        if turned == along {
            return Err(Error::Corrupt("both sides are the same one"));
        }
        // (XYZ's white is that of Radiance's own colours, which are taken for sRGB's here too.)
        let colours = if xyz { OWN.from_xyz() } else { colours.to_srgb() };
        Ok(Self { count, len, turned, back: (back, back2), colours, end })
    }

    fn size(&self, limits: Limits) -> Result<Size, Error> {
        let (width, height) =
            if self.turned { (self.count, self.len) } else { (self.len, self.count) };
        let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
        if width.max(height) > limits.max_side || size.pixels() > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(size)
    }
}

fn spend(work: &mut u64, limits: Limits, units: u64) -> Result<(), Error> {
    let spent = work.saturating_add(units);
    if spent > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = spent;
    Ok(())
}

fn many<T: Copy>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(v)
}

/// What the file says of itself.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let size = Head::read(data, limits, &mut 0)?.size(limits)?;
    Ok(Info { width: size.width(), height: size.height() })
}

/// The picture to show, where what is brighter than white is white.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, Look::default(), limits, &mut 0)
}

/// The picture to show, made brighter, darker or softer; and how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    look: Look,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let shade = Shade::new(look);
    let (size, samples, complete) = read(data, limits, work, |light| shade.colour(light))?;
    let raster = Raster::new(size, Channels::RGB, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}

/// The light: red, green and blue; and whether all of it was there.
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], limits: Limits) -> Result<(Light, bool), Error> {
    let (size, samples, complete) = read(data, limits, &mut 0, |light| light)?;
    let light = Light::new(size, Channels::RGB, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok((light, complete))
}

/// Reads all rows, makes of each pixel what is wanted, and puts it in its place.
fn read<T: Copy + Default>(
    data: &[u8],
    limits: Limits,
    work: &mut u64,
    make: impl Fn([f32; 3]) -> [T; 3],
) -> Result<(Size, Vec<T>, bool), Error> {
    *work = 0;
    let head = Head::read(data, limits, work)?;
    let size = head.size(limits)?;
    spend(work, limits, size.pixels().saturating_mul(PIXEL_WORK))?;
    let whole = |v: u32| usize::try_from(v).map_err(|_e| Error::OutOfMemory);
    let (count, len, width) = (whole(head.count)?, whole(head.len)?, whole(size.width())?);
    let all = width.checked_mul(whole(size.height())?).ok_or(Error::OutOfMemory)?;
    let mut out = many(all, [T::default(); 3])?;
    let mut row = many(len, [0u8; 4])?;
    let scales = rows::scales();
    let mut rest = data.get(head.end..).unwrap_or_default();
    // How far it is from a pixel to the next, and from a row to the next, in what is made.
    let (step, stride) = if head.turned { (width, 1) } else { (1, width) };
    let mut complete = true;
    for i in 0..count {
        let known = rows::unpack(&mut rest, &mut row);
        let i = if head.back.0 { count.saturating_sub(1).saturating_sub(i) } else { i };
        let slots = out.iter_mut().skip(i.saturating_mul(stride)).step_by(step.max(1)).take(len);
        let pixels =
            row.iter().take(known).map(|&pixel| {
                let light = rows::light(pixel, &scales);
                make(head.colours.map_or(light, |by| {
                    by.map(|[a, b, c]| a * light[0] + b * light[1] + c * light[2])
                }))
            });
        if head.back.1 {
            // (From the end, so that a row cut short is still where it is to be.)
            for (slot, made) in slots.rev().zip(pixels) {
                *slot = made;
            }
        } else {
            for (slot, made) in slots.zip(pixels) {
                *slot = made;
            }
        }
        if known < len {
            complete = false;
            break;
        }
    }
    Ok((size, out.into_flattened(), complete))
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the Radiance picture data is truncated"),
            (Error::Unsupported("x"), "unsupported Radiance picture: x"),
            (Error::Corrupt("x"), "corrupt Radiance picture: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 Radiance picture is larger than the limits allow",
            ),
            (Error::WorkLimit, "the Radiance picture needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the Radiance picture"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
