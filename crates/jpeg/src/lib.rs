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
//! A JPEG decoder held to the Paranoid standard (docs/plan.md): no dependencies, no `unsafe`, no
//! panics, every length checked, every limit enforced before allocating.
//!
//! [`probe`] reads the markers only: size, components, colour transform, EXIF and ICC.
//! [`decode`] works at an explicit DCT [`Scale`] of 1/8, 1/4, 1/2 or 1/1, whose output is
//! `ceil(side × eighths / 8)` on each axis, and returns the component samples, converted to RGB
//! (or CMYK from YCCK) only if asked. Sequential and progressive Huffman JPEGs are decoded;
//! arithmetic coding, lossless and hierarchical JPEG, and 12-bit samples are refused.
//!
//! The output is libjpeg-turbo's, sample for sample (its accurate integer IDCT, its reduced
//! IDCTs, its upsampling and its colour conversion), checked against `djpeg` in the gate.

mod decoder;
mod huffman;
mod idct;
mod markers;
mod output;
#[cfg(feature = "threads")]
mod parallel;
mod usual;

use markers::{Reader, code, u16_at};
pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a JPEG could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before the image did.
    Truncated,
    /// A valid JPEG this decoder does not handle (arithmetic coding, 12-bit samples, ...).
    Unsupported(&'static str),
    /// Not a valid JPEG.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The decode would do more work than [`Limits::max_work`] allows.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the JPEG data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported JPEG: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt JPEG: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} JPEG is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the JPEG needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the JPEG"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest width or height.
    pub max_side: u32,
    /// The most pixels (width × height of the frame, before any scaling).
    pub max_pixels: u64,
    /// The most work a decode may do, in units of about a nanosecond: bytes walked, Huffman
    /// tables built, blocks visited by each scan (so a progressive JPEG's tiny scans, each of
    /// which can visit every block for a few bytes, are counted), inverse DCTs and output
    /// samples. Each step is counted before it is taken; past the allowance the decode fails
    /// with [`Error::WorkLimit`]. [`decode_metered`] reports what was spent whatever the
    /// outcome.
    pub max_work: u64,
}

impl Default for Limits {
    /// JPEG's own limit per side (65 535: its fields are 16 bits) and 200 MP, the same default as
    /// Cartouche's; 2^34 units of work (about 17 seconds), some four times what a 200 MP colour
    /// image takes at full scale.
    fn default() -> Self {
        Self { max_side: 65_535, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// One component of the frame (T.81 B.2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Component {
    /// Its identifier, as scans name it.
    pub id: u8,
    /// Horizontal and vertical sampling factors, 1 to 4.
    pub h: u8,
    pub v: u8,
    /// Its quantisation table, 0 to 3.
    pub table: u8,
}

/// What the components mean, as libjpeg decides it (jdapimin.c, `default_decompress_parms`):
/// from the component count, the Adobe transform flag, JFIF, and the component identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpace {
    Grey,
    YCbCr,
    Rgb,
    Cmyk,
    Ycck,
}

/// How densely the pixels are meant to lie, as a JFIF segment states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Density {
    /// Pixels a unit across and down; neither is 0.
    pub x: u16,
    pub y: u16,
    /// 1 for inches, 2 for centimetres; 0 where the file states no unit, and the two only say how wide a pixel is for its height.
    pub unit: u8,
}

/// What [`probe`] learns from the markers alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub components: Vec<Component>,
    /// A progressive frame (SOF2) rather than a sequential one (SOF0, SOF1).
    pub progressive: bool,
    /// The Adobe APP14 transform flag: 0 none, 1 YCbCr, 2 YCCK; `None` without an Adobe segment.
    pub adobe_transform: Option<u8>,
    /// A JFIF APP0 segment was present.
    pub jfif: bool,
    /// What the first JFIF segment says; `None` without one, or when it makes no sense: a density of 0, or a unit there is not. (EXIF may say
    /// something else.)
    pub density: Option<Density>,
    /// The first EXIF segment's TIFF data (after the `Exif\0\0` header), as stored.
    pub exif: Option<Vec<u8>>,
    /// The first XMP packet (an APP1 segment after its `http://ns.adobe.com/xap/1.0/\0` header),
    /// as stored: Cartouche reads orientation from it when EXIF has none.
    pub xmp: Option<Vec<u8>>,
    /// The ICC profile, reassembled from its APP2 chunks in sequence order; `None` without one, or
    /// when its chunks are inconsistent (missing, repeated or disagreeing about their count).
    pub icc: Option<Vec<u8>>,
}

impl Info {
    /// The colour space of the components, as libjpeg decides it.
    #[must_use]
    pub fn color_space(&self) -> ColorSpace {
        // Three components are YCbCr when there is a JFIF segment, whatever Adobe says; without
        // one, RGB when Adobe says no transform, or when there is no Adobe segment either and
        // the components are named R, G, B. Four are YCCK when Adobe says anything but "no
        // transform".
        let named_rgb = || self.components.iter().map(|c| c.id).eq(*b"RGB");
        match (self.components.len(), self.adobe_transform) {
            (1, _) => ColorSpace::Grey,
            (3, Some(0)) if !self.jfif => ColorSpace::Rgb,
            (3, None) if !self.jfif && named_rgb() => ColorSpace::Rgb,
            (4, None | Some(0)) => ColorSpace::Cmyk,
            (4, Some(_)) => ColorSpace::Ycck,
            _ => ColorSpace::YCbCr,
        }
    }
}

/// The largest component count decoded: 4 (CMYK, YCCK). T.81 allows 255.
const MAX_COMPONENTS: usize = 4;

/// The ICC chunk header (ICC.1, B.4): `ICC_PROFILE\0`, then a 1-based sequence number and count.
const ICC_HEADER: &[u8] = b"ICC_PROFILE\0";

/// The EXIF segment header (CIPA DC-008, 4.7.2).
const EXIF_HEADER: &[u8] = b"Exif\0\0";
/// The header of an XMP packet's APP1 segment (XMP specification part 3, §1.1.3).
const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// Pushes onto `v`, failing instead of aborting when memory is short.
pub(crate) fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    v.push(item);
    Ok(())
}

/// Copies `data`, failing instead of aborting when memory is short.
fn copy(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
    v.extend_from_slice(data);
    Ok(v)
}

/// `len` copies of `value`, failing instead of aborting when memory is short.
pub(crate) fn repeated<T: Clone>(len: usize, value: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, value);
    Ok(v)
}

/// The least length of a JFIF segment libjpeg believes (jdmarker.c, `APP0_DATA_LEN`): the
/// identifier, version, density and thumbnail size.
const JFIF_LEN: usize = 14;

/// Reads a frame header (T.81 B.2.2).
fn read_frame(payload: &[u8], limits: Limits) -> Result<(u32, u32, Vec<Component>), Error> {
    let (&precision, rest) = payload.split_first().ok_or(Error::Truncated)?;
    if precision != 8 {
        return Err(Error::Unsupported("samples of other than 8 bits"));
    }
    let height = u32::from(u16_at(rest, 0).ok_or(Error::Truncated)?);
    let width = u32::from(u16_at(rest, 2).ok_or(Error::Truncated)?);
    let count = usize::from(*rest.get(4).ok_or(Error::Truncated)?);
    if height == 0 {
        return Err(Error::Unsupported("a height given later, by a DNL marker"));
    }
    if width == 0 {
        return Err(Error::Corrupt("a frame of width 0"));
    }
    if width > limits.max_side
        || height > limits.max_side
        || u64::from(width).saturating_mul(u64::from(height)) > limits.max_pixels
    {
        return Err(Error::TooLarge { width, height });
    }
    if count == 0 || count > MAX_COMPONENTS {
        return Err(Error::Unsupported("other than 1 to 4 components"));
    }
    let specs = rest.get(5..).ok_or(Error::Truncated)?;
    let mut components = Vec::new();
    for &[id, sampling, table] in specs.as_chunks::<3>().0.iter().take(count) {
        let (h, v) = (sampling >> 4, sampling & 0x0F);
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return Err(Error::Corrupt("a sampling factor outside 1 to 4"));
        }
        if table > 3 {
            return Err(Error::Corrupt("a quantisation table number above 3"));
        }
        if components.iter().any(|c: &Component| c.id == id) {
            return Err(Error::Corrupt("two components with one identifier"));
        }
        push(&mut components, Component { id, h, v, table })?;
    }
    if components.len() != count {
        return Err(Error::Truncated);
    }
    // B.2.3: an interleaved MCU holds at most 10 blocks.
    let blocks = components
        .iter()
        .map(|c| u32::from(c.h).saturating_mul(u32::from(c.v)))
        .fold(0, u32::saturating_add);
    if count > 1 && blocks > 10 {
        return Err(Error::Corrupt("more than 10 blocks in an MCU"));
    }
    Ok((width, height, components))
}

/// ICC chunks as (sequence number, count, data), reassembled when they are consistent: as many
/// as each says there are, numbered 1 to that count, none repeated. Placed by number into a
/// table of slots, so no sorting is needed. `Ok(None)` when they are not consistent;
/// [`Error::OutOfMemory`] when the profile (up to 16 MB) cannot be held.
fn assemble_icc(chunks: &[(u8, u8, &[u8])]) -> Result<Option<Vec<u8>>, Error> {
    let Some(&(_, count, _)) = chunks.first() else { return Ok(None) };
    if chunks.len() != usize::from(count) {
        return Ok(None);
    }
    // One slot for each number a chunk's one-byte count allows.
    let mut slots = [None; 255];
    let mut total = 0usize;
    for &(seq, of, data) in chunks {
        let slot = usize::from(seq).checked_sub(1).and_then(|i| slots.get_mut(i));
        let Some(slot) = slot.filter(|s| s.is_none() && of == count && seq <= count) else {
            return Ok(None);
        };
        *slot = Some(data);
        total = total.saturating_add(data.len());
    }
    // As many chunks as slots, none repeated and none past the count: every slot is filled.
    let mut profile = Vec::new();
    profile.try_reserve_exact(total).map_err(|_e| Error::OutOfMemory)?;
    for part in slots.into_iter().flatten() {
        profile.extend_from_slice(part);
    }
    Ok(Some(profile))
}

/// Reads the markers up to the first scan.
///
/// # Errors
/// [`Error::Corrupt`] for what is not a JPEG; [`Error::Unsupported`] for arithmetic coding,
/// lossless or hierarchical frames, and samples of other than 8 bits; [`Error::TooLarge`] past
/// `limits`; [`Error::Truncated`] when the data ends first; [`Error::OutOfMemory`] when the
/// metadata cannot be held.
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut reader = Reader::new(data)?;
    let mut frame = None;
    let (mut adobe_transform, mut jfif, mut exif, mut xmp) = (None, false, None, None);
    let mut density = None;
    let mut icc_chunks = Vec::new();
    loop {
        let segment = reader.next_segment()?;
        match segment.marker {
            code::SOF0 | code::SOF1 | code::SOF2 => {
                if frame.is_some() {
                    return Err(Error::Corrupt("a second frame header"));
                }
                frame = Some((read_frame(segment.payload, limits)?, segment.marker == code::SOF2));
            }
            // SOF3 and SOF5..SOF15 but DHT, JPG and DAC: lossless, hierarchical, arithmetic.
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | code::DAC => {
                return Err(Error::Unsupported(
                    "arithmetic coding, lossless or hierarchical frames",
                ));
            }
            0xE0 => {
                if segment.payload.len() >= JFIF_LEN
                    && let Some([_, _, unit, a, b, c, d, ..]) =
                        segment.payload.strip_prefix(b"JFIF\0")
                {
                    if !jfif {
                        let (x, y) = (u16::from_be_bytes([*a, *b]), u16::from_be_bytes([*c, *d]));
                        let is_one = x > 0 && y > 0 && *unit <= 2;
                        density = is_one.then_some(Density { x, y, unit: *unit });
                    }
                    jfif = true;
                }
            }
            code::APP1 => {
                if exif.is_none() {
                    exif = segment.payload.strip_prefix(EXIF_HEADER).map(copy).transpose()?;
                }
                if xmp.is_none() {
                    xmp = segment.payload.strip_prefix(XMP_HEADER).map(copy).transpose()?;
                }
            }
            code::APP2 => {
                if let Some(rest) = segment.payload.strip_prefix(ICC_HEADER)
                    && let [seq, count, data @ ..] = rest
                {
                    push(&mut icc_chunks, (*seq, *count, data))?;
                }
            }
            code::APP14 => {
                if let [b'A', b'd', b'o', b'b', b'e', _, _, _, _, _, _, transform, ..] =
                    segment.payload
                {
                    adobe_transform = Some(*transform);
                }
            }
            code::SOS => break,
            code::EOI => return Err(Error::Corrupt("an image with no scan")),
            code::DNL => return Err(Error::Unsupported("a height given later, by a DNL marker")),
            _ => {}
        }
    }
    let Some(((width, height, components), progressive)) = frame else {
        return Err(Error::Corrupt("a scan before the frame header"));
    };
    Ok(Info {
        width,
        height,
        components,
        progressive,
        adobe_transform,
        jfif,
        density,
        exif,
        xmp,
        icc: assemble_icc(&icc_chunks)?,
    })
}

/// A component as it is stored: neither made as large as the others nor turned into other colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    /// The samples that are of the image, across and down.
    pub width: usize,
    pub height: usize,
    /// From one line of `samples` to the next: what goes past `width` there, and lines past `height`, are filling.
    pub stride: usize,
    pub samples: Vec<u8>,
}

/// What [`planes`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planes {
    pub info: Info,
    /// One for each of [`Info::components`].
    pub planes: Vec<Plane>,
    /// As [`Image::complete`].
    pub complete: bool,
}

/// Decodes `data` into its components as they are stored, for a player of films, whose screen makes one picture of them. The work is added to `work`
/// as by [`decode_metered`]. `stop` may be set by another thread: it is heard within a row of blocks, and there is no image then. `room` is memory
/// that is wanted no more, to be used again; what is in it makes no difference.
///
/// # Errors
/// As [`decode`].
pub fn planes(
    data: &[u8],
    limits: Limits,
    work: &mut u64,
    stop: &AtomicBool,
    room: Vec<Vec<u8>>,
) -> Result<Option<Planes>, Error> {
    let mut spent = 0u64;
    let mut meter = decoder::Meter::until(&mut spent, limits.max_work, stop);
    let result = decoder::decode(data, Scale::Full, limits, &mut meter, 1, room);
    *work = work.saturating_add(spent);
    if stop.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let decoder::Decoded { info, planes: all, max_h, max_v, complete, .. } = result?;
    let mut planes = Vec::new();
    // (A.1.1: a component's own size, rounded up.)
    let side = |own: u32, factor: usize, most: usize| {
        let own = usize::try_from(own).unwrap_or(0);
        decoder::ceil_div(own.saturating_mul(factor), most)
    };
    for own in all {
        let (width, height) = (side(info.width, own.h, max_h), side(info.height, own.v, max_v));
        push(&mut planes, Plane { width, height, stride: own.stride, samples: own.samples })?;
    }
    Ok(Some(Planes { info, planes, complete }))
}

/// The DCT scale a JPEG is decoded at: its output is `ceil(side × eighths / 8)` on each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scale {
    Eighth,
    Quarter,
    Half,
    Full,
}

impl Scale {
    /// The scale in eighths: 1, 2, 4 or 8.
    #[must_use]
    pub fn eighths(self) -> usize {
        match self {
            Self::Eighth => 1,
            Self::Quarter => 2,
            Self::Half => 4,
            Self::Full => 8,
        }
    }

    /// The output size of a `width × height` image at this scale.
    #[must_use]
    pub fn output_size(self, width: u32, height: u32) -> (u32, u32) {
        let e = u32::try_from(self.eighths()).unwrap_or(8);
        let side = |n: u32| {
            u32::try_from(u64::from(n).saturating_mul(u64::from(e)).div_ceil(8)).unwrap_or(u32::MAX)
        };
        (side(width), side(height))
    }

    /// The smallest scale whose output covers `width × height` on both axes for an image of
    /// `image` size; [`Scale::Full`] when none smaller does.
    #[must_use]
    pub fn covering(image: (u32, u32), width: u32, height: u32) -> Self {
        [Self::Eighth, Self::Quarter, Self::Half]
            .into_iter()
            .find(|s| {
                let (w, h) = s.output_size(image.0, image.1);
                w >= width && h >= height
            })
            .unwrap_or(Self::Full)
    }
}

/// What to do with the components' colour transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    /// Return the components as coded (YCbCr stays YCbCr).
    None,
    /// Convert as libjpeg would: YCbCr to RGB and YCCK to CMYK, by [`Info::color_space`].
    Auto,
    /// Convert three components as YCbCr and four as YCCK whatever the markers say (PDF's
    /// `/ColorTransform 1`).
    Force,
}

/// A decoded image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// The samples at the decoded scale.
    pub raster: Raster,
    /// What the raster's components are.
    pub color_space: ColorSpace,
    /// False when the data ended early, was damaged, or never coded a component. What is missing is
    /// mid-grey, as libjpeg leaves it; what was damaged is what the data decodes to.
    pub complete: bool,
}

/// Decodes `data` at `scale`. `invert` inverts four-component output (Adobe's CMYK JPEGs store
/// it inverted).
///
/// # Errors
/// As [`probe`], and [`Error::Corrupt`] when the first scan's header or tables are damaged. Once a
/// scan has begun, data that ends early or is damaged is no error: the image comes back as far as
/// it decodes, with [`Image::complete`] false.
pub fn decode(
    data: &[u8],
    scale: Scale,
    transform: Transform,
    invert: bool,
    limits: Limits,
) -> Result<Image, Error> {
    decode_metered(data, scale, transform, invert, limits, &mut 0)
}

/// [`decode`], adding the work it did to `work` (units of about a nanosecond, see
/// [`Limits::max_work`]) whether it succeeds or fails: at most the allowance plus one step.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    scale: Scale,
    transform: Transform,
    invert: bool,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let mut spent = 0u64;
    let result = metered(data, scale, transform, invert, limits, &mut spent, 1);
    *work = work.saturating_add(spent);
    result
}

fn metered(
    data: &[u8],
    scale: Scale,
    transform: Transform,
    invert: bool,
    limits: Limits,
    spent: &mut u64,
    threads: usize,
) -> Result<Image, Error> {
    let mut meter = decoder::Meter::new(spent, limits.max_work);
    let mut decoded = decoder::decode(data, scale, limits, &mut meter, threads, Vec::new())?;
    // Upsampling and colour conversion: about four units an output sample.
    let (w, h) = scale.output_size(decoded.info.width, decoded.info.height);
    let channels = u64::try_from(decoded.info.components.len()).unwrap_or(u64::MAX);
    meter.spend(
        u64::from(w).saturating_mul(u64::from(h)).saturating_mul(channels).saturating_mul(4),
    )?;
    output::assemble(&mut decoded, scale, transform, invert, threads)
}

/// [`decode_metered`] on up to `threads` threads (the `threads` feature): upsampling and
/// colour conversion, and a progressive image's inverse DCTs, run in bands of rows on scoped
/// threads; entropy decoding and a sequential image's inverse DCTs stay on the caller's. Its
/// output and the work it reports are exactly those of [`decode_metered`], and it holds no
/// more memory.
///
/// # Errors
/// As [`decode`].
#[cfg(feature = "threads")]
pub fn decode_metered_threads(
    data: &[u8],
    scale: Scale,
    transform: Transform,
    invert: bool,
    limits: Limits,
    work: &mut u64,
    threads: std::num::NonZeroUsize,
) -> Result<Image, Error> {
    let mut spent = 0u64;
    let result = metered(data, scale, transform, invert, limits, &mut spent, threads.get());
    *work = work.saturating_add(spent);
    result
}

/// Runs `f` on `out` cut into bands of `band` bytes (the last may be shorter), each with its
/// index: on one thread each with the `threads` feature, in turn without it.
#[cfg(feature = "threads")]
pub(crate) fn bands(out: &mut [u8], band: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    parallel::bands(out, band, f);
}

#[cfg(not(feature = "threads"))]
pub(crate) fn bands(out: &mut [u8], band: usize, f: impl Fn(usize, &mut [u8])) {
    in_turn(out, band, f);
}

/// `aside`, which allocates `bytes`, on a thread of its own while `here` runs on this one (the `threads` feature); in turn
/// without it.
#[cfg(feature = "threads")]
pub(crate) fn beside<A: Send, B>(
    bytes: usize,
    aside: impl Fn() -> A + Sync,
    here: impl FnOnce() -> B,
) -> (A, B) {
    parallel::beside(bytes, aside, here)
}

#[cfg(not(feature = "threads"))]
pub(crate) fn beside<A, B>(
    _bytes: usize,
    aside: impl Fn() -> A,
    here: impl FnOnce() -> B,
) -> (A, B) {
    (aside(), here())
}

/// [`bands`] on this thread, one after another.
pub(crate) fn in_turn(out: &mut [u8], band: usize, f: impl Fn(usize, &mut [u8])) {
    // Counted by hand: `enumerate` carries an overflow panic.
    let mut index = 0usize;
    for chunk in out.chunks_mut(band.max(1)) {
        f(index, chunk);
        index = index.saturating_add(1);
    }
}
