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
//! A WebP decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every length
//! checked, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] reads what a file says of itself: its size, whether it has alpha, how many frames, and its
//! profile and descriptions. [`decode`] gives the picture; of an animation the first frame, where it
//! stands. [`Frames`] gives each frame in turn, with where it stands, how long it is shown, and how it
//! is put on those before it, which is the caller's to do.
//!
//! The pixels are libwebp's, byte for byte, lossless and lossy, checked in the gate. Damage is not
//! all-or-nothing: an image that breaks off is given as far as it goes, and [`Image::complete`] says so.

mod bits;
mod container;
mod lossless;
mod lossy;
mod tables;

pub use paranoid_pixels::{Channels, Raster, Size};

use container::{File, Piece};
use std::fmt;

/// Why a WebP could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before there was a picture.
    Truncated,
    /// Not a valid WebP.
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
            Self::Truncated => f.write_str("the WebP data is truncated"),
            Self::Corrupt(what) => write!(f, "corrupt WebP: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} WebP is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the WebP needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the WebP"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest width or height, of the picture or of any frame.
    pub max_side: u32,
    /// The most pixels of the picture, and of any frame.
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond. For [`Frames`] it covers all of one pass.
    pub max_work: u64,
}

impl Default for Limits {
    /// The format's own largest side of a picture, 200 MP (Cartouche's default), and 2^34 units of work
    /// (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What a file says of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Whether any of it may be seen through.
    pub alpha: bool,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
    pub animation: Option<Animation>,
}

/// What a file says of its animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Animation {
    pub frames: u32,
    /// How often it is played, 0 for without end.
    pub plays: u16,
    /// The colour meant to be behind it, red, green, blue and alpha; most viewers show none.
    pub background: [u8; 4],
}

/// A decoded picture: RGB, or RGBA (straight) if it may be seen through. Of an animation always RGBA, whatever
/// [`Info::alpha`] says: a frame need not fill the whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there and right. What was not is 0.
    pub complete: bool,
}

/// What becomes of a frame before the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispose {
    Keep,
    /// Its place is made clear.
    Background,
}

/// How a frame is put on those before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// Over them, by its alpha.
    Over,
    /// In their place, alpha and all.
    Source,
}

/// One frame of an animation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub x: u32,
    pub y: u32,
    /// RGBA always.
    pub image: Image,
    /// How long it is shown, in thousandths of a second.
    pub duration: u32,
    pub dispose: Dispose,
    pub blend: Blend,
}

/// Work done, and the most there may be.
pub(crate) struct Meter {
    pub(crate) spent: u64,
    pub(crate) max: u64,
}

impl Meter {
    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Error> {
        // (What is refused counts too: who shares one budget among many files must see that it is used up.)
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.max { Err(Error::WorkLimit) } else { Ok(()) }
    }

    pub(crate) fn each(&mut self, count: usize, units: u64) -> Result<(), Error> {
        self.spend(u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(units))
    }
}

pub(crate) fn zeroed<T: Copy>(len: usize, zero: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, zero);
    Ok(v)
}

fn long(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

impl Limits {
    fn allow(self, (width, height): (u32, u32)) -> Result<Size, Error> {
        let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
        if width > self.max_side || height > self.max_side || size.pixels() > self.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(size)
    }
}

/// What a file says of itself, without its pixels.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`]. It costs a unit of work for each byte of the file.
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let file = File::read(data, &mut Meter { spent: 0, max: limits.max_work })?;
    limits.allow(file.size)?;
    about(&file)
}

fn about(file: &File<'_>) -> Result<Info, Error> {
    let owned = |part: Option<&[u8]>| -> Result<Option<Vec<u8>>, Error> {
        let Some(part) = part else { return Ok(None) };
        let mut own = Vec::new();
        own.try_reserve_exact(part.len()).map_err(|_e| Error::OutOfMemory)?;
        own.extend_from_slice(part);
        Ok(Some(own))
    };
    Ok(Info {
        width: file.size.0,
        height: file.size.1,
        alpha: file.alpha,
        icc: owned(file.icc)?,
        exif: owned(file.exif)?,
        xmp: owned(file.xmp)?,
        animation: file.animation,
    })
}

/// The picture; of an animation the first frame, on a clear ground as large as all of it.
///
/// # Errors
/// As [`Error`] says, when there is nothing to show.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], which also says how much work it was. After [`Error::WorkLimit`] that is more than the limit: what
/// was refused is counted.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = first(data, limits, &mut meter);
    *work = meter.spent;
    result
}

fn first(data: &[u8], limits: Limits, meter: &mut Meter) -> Result<Image, Error> {
    let file = File::read(data, meter)?;
    let size = limits.allow(file.size)?;
    if file.animation.is_none() {
        let each = if file.alpha { 4 } else { 3 };
        return picture(&file.first, file.size, each, limits, meter);
    }
    let mut frames = file.frames();
    let frame = frames.next().ok_or(Error::Truncated)?;
    let image = picture(&frame.piece, frame.size, 4, limits, meter)?;
    let (width, height) = (long(size.width()), long(size.height()));
    meter.each(width.saturating_mul(height), 4)?;
    let line = width.saturating_mul(4);
    let mut out = zeroed(line.saturating_mul(height), 0u8)?;
    let own = image.raster.samples().chunks(long(frame.size.0).saturating_mul(4).max(1));
    let mut at =
        line.saturating_mul(long(frame.at.1)).saturating_add(long(frame.at.0).saturating_mul(4));
    for own in own {
        let row = out.get_mut(at..).unwrap_or_default();
        for (slot, &v) in row.iter_mut().zip(own) {
            *slot = v;
        }
        at = at.saturating_add(line);
    }
    let raster = Raster::new(size, Channels::RGBA, out).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete: image.complete })
}

/// Decodes one piece, which is to be `size`, into pixels of `each` bytes.
fn picture(
    piece: &Piece<'_>,
    size: (u32, u32),
    each: usize,
    limits: Limits,
    meter: &mut Meter,
) -> Result<Image, Error> {
    let known = limits.allow(size)?;
    let sides = (long(size.0), long(size.1));
    let count = sides.0.saturating_mul(sides.1);
    let line = sides.0.saturating_mul(each);
    let (mut samples, rows, whole) = if piece.lossless {
        let decoded = lossless::decode(piece.data.get(5..).unwrap_or_default(), sides, meter)?;
        meter.each(count, 4)?;
        let mut samples = zeroed(count.saturating_mul(each), 0u8)?;
        if each == 4 {
            let slots = samples.as_chunks_mut::<4>().0.iter_mut();
            for (slot, pixel) in slots.zip(&decoded.pixels) {
                let [blue, green, red, alpha] = pixel.to_le_bytes();
                *slot = [red, green, blue, alpha];
            }
        } else {
            // Four pixels at a time are three numbers of four bytes.
            let (fours, rest) = samples.as_chunks_mut::<12>();
            let (own, last) = decoded.pixels.as_chunks::<4>();
            for (slot, own) in fours.iter_mut().zip(own) {
                // (Red first.)
                let [a, b, c, d] = own.map(|v| v.swap_bytes().wrapping_shr(8));
                let all = [
                    a | b.wrapping_shl(24),
                    b.wrapping_shr(8) | c.wrapping_shl(16),
                    c.wrapping_shr(16) | d.wrapping_shl(8),
                ];
                for (slot, v) in slot.as_chunks_mut::<4>().0.iter_mut().zip(all) {
                    *slot = v.to_le_bytes();
                }
            }
            for (slot, pixel) in rest.as_chunks_mut::<3>().0.iter_mut().zip(last) {
                let [blue, green, red, _] = pixel.to_le_bytes();
                *slot = [red, green, blue];
            }
        }
        (samples, decoded.rows, true)
    } else {
        let mut decoded = lossy::decode(piece.data, sides, each, meter)?;
        let mut whole = true;
        if let Some(alpha) = piece.alpha.filter(|_| each == 4) {
            whole = container::see_through(alpha, sides, &mut decoded.samples, meter)?;
        }
        (decoded.samples, decoded.rows, whole)
    };
    for v in samples.iter_mut().skip(rows.saturating_mul(line)) {
        *v = 0;
    }
    let channels = if each == 4 { Channels::RGBA } else { Channels::RGB };
    let raster = Raster::new(known, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete: rows >= sides.1 && whole && piece.whole })
}

/// The frames of an animation in turn; of a still picture, that one.
///
/// It holds its data as any `D: AsRef<[u8]>`: a borrowed slice, or an owner such as `Arc<[u8]>`, so that a
/// viewer can keep an animation for as long as it plays.
pub struct Frames<D> {
    data: D,
    info: Info,
    /// Where the chunks end, and how many bytes before that the next begins.
    end: usize,
    left: usize,
    still: bool,
    limits: Limits,
    meter: Meter,
}

impl<D> fmt::Debug for Frames<D> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frames").field("left", &self.left).finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>> Frames<D> {
    /// # Errors
    /// As [`probe`].
    pub fn new(data: D, limits: Limits) -> Result<Self, Error> {
        let mut meter = Meter { spent: 0, max: limits.max_work };
        let file = File::read(data.as_ref(), &mut meter)?;
        limits.allow(file.size)?;
        let info = about(&file)?;
        let (end, left, still) = (file.end, file.rest.len(), file.animation.is_none());
        Ok(Self { data, info, end, left, still, limits, meter })
    }

    /// What [`probe`] says of the file.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// How large all of it is.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.info.width, self.info.height)
    }

    /// The work done so far; more than the limit once any was refused.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.meter.spent
    }

    /// The next frame; `None` after the last.
    ///
    /// # Errors
    /// As [`decode`], for a frame of which nothing can be shown: the one after it may be asked for.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        let (data, size) = (self.data.as_ref(), (self.info.width, self.info.height));
        if self.still {
            // (Frames that a picture which is no animation has beside it are none of it.)
            (self.still, self.left) = (false, 0);
            let first = File::read(data, &mut self.meter)?.first;
            let image = picture(&first, size, 4, self.limits, &mut self.meter)?;
            let (dispose, blend) = (Dispose::Keep, Blend::Source);
            return Ok(Some(Frame { x: 0, y: 0, image, duration: 0, dispose, blend }));
        }
        let rest = data.get(self.end.saturating_sub(self.left)..self.end).unwrap_or_default();
        let mut all = container::Pieces { rest, size };
        let found = all.next();
        self.left = all.rest.len();
        let Some(found) = found else { return Ok(None) };
        let image = picture(&found.piece, found.size, 4, self.limits, &mut self.meter)?;
        let (x, y) = found.at;
        let (duration, dispose, blend) = (found.duration, found.dispose, found.blend);
        Ok(Some(Frame { x, y, image, duration, dispose, blend }))
    }
}
