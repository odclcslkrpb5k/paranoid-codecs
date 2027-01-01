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
//! A PNG and APNG decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! every length checked, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] walks the chunks: size, colour type, bit depth, interlacing, ICC, EXIF, XMP,
//! colour chunks and APNG's animation control. [`decode`] gives the image (for an APNG, the
//! default image that viewers without APNG show) as libpng gives it with `png_set_expand` and
//! `png_set_strip_16`: palettes expanded to RGB, grey of 1, 2 or 4 bits scaled to 8, `tRNS` turned
//! into an alpha channel, 16-bit samples cut to their high byte. [`Frames`] gives an APNG's
//! frames, each decoded the same way, with where it goes and how it is disposed of; composing
//! them is the caller's.
//!
//! The output equals libpng's, sample for sample: the gate checks it against libpng on
//! `PngSuite` and on images written in every colour type, depth, filter and interlace.
//!
//! Damage is not all-or-nothing. Image data that ends early or holds a bad filter type decodes to
//! where it breaks; the rest is zero, and [`Image::complete`] is false. A chunk failing its CRC is
//! used as it stands where the image needs it (its header, palette and data), and the image is
//! not complete either: rows past the damage may be wrong, those before it are right. Only an
//! image with no row at all is an error. A zlib checksum that fails on otherwise whole data is
//! not damage.

mod chunks;
mod pixels;

use chunks::{Chunk, Walker};
pub use paranoid_pixels::{Channels, Deep, Raster, Size};
use std::fmt;
use std::ops::Range;

/// Why a PNG could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before the header, or before any image data.
    Truncated,
    /// A valid PNG this decoder does not handle (an unknown critical chunk, Apple's `CgBI`).
    Unsupported(&'static str),
    /// Not a valid PNG.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The decode would do more work than [`Limits::max_work`] allows; refused before it began.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the PNG data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported PNG: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt PNG: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} PNG is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the PNG needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the PNG"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest width or height.
    pub max_side: u32,
    /// The most pixels in the image (and so in any frame).
    pub max_pixels: u64,
    /// The most work a call may do, in units of about a nanosecond: chunk bytes walked and
    /// checked, compressed bytes inflated, bytes unfiltered, samples written. A PNG's work is
    /// known from its header and chunk lengths, so it is charged before decoding starts and a
    /// decode that would pass the allowance fails at once with [`Error::WorkLimit`]. For
    /// [`Frames`], the allowance covers the walk and every frame of one pass.
    pub max_work: u64,
}

impl Default for Limits {
    /// libpng's default largest side (1 000 000, `PNG_USER_WIDTH_MAX`), 200 MP (Cartouche's
    /// default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1_000_000, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// The colour type of the stored samples (§11.2.1, Table 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourType {
    Grey,
    Rgb,
    Indexed,
    GreyAlpha,
    Rgba,
}

/// What `IHDR` says (§11.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth: u8,
    pub(crate) colour: ColourType,
    pub(crate) interlaced: bool,
}

impl Header {
    /// Samples a pixel as stored.
    fn samples(self) -> u8 {
        match self.colour {
            ColourType::Grey | ColourType::Indexed => 1,
            ColourType::GreyAlpha => 2,
            ColourType::Rgb => 3,
            ColourType::Rgba => 4,
        }
    }

    /// Bits a pixel as stored: at most 64 (RGBA, 16 bits).
    pub(crate) fn pixel_bits(self) -> u8 {
        self.samples().saturating_mul(self.depth)
    }
}

/// An APNG's animation control (`acTL`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Animation {
    /// Frames the file says it has.
    pub frames: u32,
    /// Times to play it; 0 is forever.
    pub plays: u32,
    /// The default image (`IDAT`) is the first frame; otherwise it is shown only by viewers
    /// without APNG.
    pub default_is_first: bool,
}

/// How densely the pixels are meant to lie, as `pHYs` states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Density {
    /// Pixels a unit across and down; neither is 0.
    pub x: u32,
    pub y: u32,
    /// 1 for metres; 0 where the file states no unit, and the two only say how wide a pixel is for its height.
    pub unit: u8,
}

/// What [`probe`] learns from the chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Bits a sample as stored: 1, 2, 4, 8 or 16.
    pub bit_depth: u8,
    pub colour: ColourType,
    /// Adam7 interlacing.
    pub interlaced: bool,
    /// A usable `tRNS` chunk: the output gains an alpha channel.
    pub transparency: bool,
    /// The ICC profile of `iCCP`, inflated; `None` without one or when it does not inflate.
    pub icc: Option<Vec<u8>>,
    /// The TIFF data of the first `eXIf` chunk, as stored.
    pub exif: Option<Vec<u8>>,
    /// The XMP packet of the first `iTXt` chunk with the keyword `XML:com.adobe.xmp`, inflated
    /// if it was compressed.
    pub xmp: Option<Vec<u8>>,
    /// `gAMA`: the image gamma times 100 000.
    pub gamma: Option<u32>,
    /// `sRGB`: the rendering intent, 0 to 3.
    pub srgb: Option<u8>,
    /// `cHRM`: white point and red, green, blue x and y, each times 100 000.
    pub chromaticities: Option<[u32; 8]>,
    /// `cICP`: colour primaries, transfer function, matrix coefficients, full-range flag.
    pub cicp: Option<[u8; 4]>,
    /// The first `pHYs`; `None` without one, or when it makes no sense: a density of 0, or a unit there is not.
    pub density: Option<Density>,
    /// A valid APNG animation control; `None` for a still PNG, or an APNG whose frame controls
    /// are invalid (a viewer then shows the default image, as browsers do).
    pub animation: Option<Animation>,
}

impl Info {
    /// The layout of the decoded samples.
    #[must_use]
    pub fn channels(&self) -> Channels {
        output_channels(self.colour, self.transparency)
    }
}

/// A decoded image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// 8-bit samples: grey, grey and alpha, RGB or RGBA ([`Info::channels`]).
    pub raster: Raster,
    /// False when the image data ended early or held a bad filter type (what is missing is zero),
    /// or the header, palette or data failed a CRC (what follows the damage may be wrong).
    pub complete: bool,
}

/// A decoded image of 16 bits a sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepImage {
    pub deep: Deep,
    /// As [`Image::complete`].
    pub complete: bool,
}

/// How an APNG frame's region is left before the next frame (`fcTL` `dispose_op`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispose {
    /// Left as it is.
    None,
    /// Cleared to transparent black.
    Background,
    /// Put back as it was before this frame. On the first frame, APNG treats this as
    /// [`Dispose::Background`]; this crate reports what the file says.
    Previous,
}

/// How an APNG frame is drawn on the canvas (`fcTL` `blend_op`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// Replaces the region.
    Source,
    /// Composited over the region (straight alpha).
    Over,
}

/// One APNG frame: its image and where and how it goes on the canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub x: u32,
    pub y: u32,
    /// The frame's own pixels, its width and height.
    pub image: Image,
    /// The delay after it, `delay_num / delay_den` seconds; a denominator of 0 means 100.
    pub delay_num: u16,
    pub delay_den: u16,
    pub dispose: Dispose,
    pub blend: Blend,
}

/// Units of work per chunk, whatever its length: its header read and its type matched.
const CHUNK_WORK: u64 = 16;
/// Units of work per chunk byte: its CRC computed.
const CRC_BYTE_WORK: u64 = 2;
/// Units of work per compressed byte inflated, on top of the output's and the blocks'
/// (paranoid-inflate charges each block as it reads it).
const INFLATE_INPUT_WORK: u64 = 2;
/// Units of work per byte inflated.
const INFLATE_OUTPUT_WORK: u64 = 2;
/// Units of work per byte of filtered image data: unfiltered and unpacked.
const UNFILTER_WORK: u64 = 3;
/// Units of work per output sample written.
const SAMPLE_WORK: u64 = 1;
/// Units of work per output pixel, on top of its samples: unpacking and placing it (Adam7 and
/// depths below 8 bits place pixels one at a time).
const PIXEL_WORK: u64 = 2;
/// Units of work per image or frame decoded, however small: its buffers and its inflater set up.
/// tests/meter.rs measured about 3 µs a one-pixel APNG frame.
const FRAME_WORK: u64 = 4096;
/// The most a deflate stream can expand: a 258-byte match in about 2 bits (RFC 1951) is 1032
/// bytes for each byte of input. Bounds an ancillary chunk's output before it is inflated.
const DEFLATE_MAX_RATIO: u64 = 1032;
/// The largest ICC profile or XMP packet inflated: 16 MiB, far past any real one.
const MAX_METADATA: usize = 16 << 20;

/// Work counted against an allowance.
#[derive(Debug)]
struct Meter {
    spent: u64,
    max: u64,
}

impl Meter {
    /// Pays for work before it is done. What is refused is not done, so it does not count as spent (an
    /// icon goes on to a smaller picture with what is left); but nothing more is allowed after it.
    // (Out of line: within the decoder it cost a picture with a palette 1.4% more instructions.)
    #[inline(never)]
    fn spend(&mut self, units: u64) -> Result<(), Error> {
        let spent = self.spent.saturating_add(units);
        if spent > self.max {
            self.max = self.spent;
            return Err(Error::WorkLimit);
        }
        self.spent = spent;
        Ok(())
    }

    /// The cost of a chunk walked.
    fn chunk(&mut self, chunk: &Chunk<'_>) -> Result<(), Error> {
        let bytes = u64::try_from(chunk.data.len()).unwrap_or(u64::MAX);
        self.spend(CHUNK_WORK.saturating_add(bytes.saturating_mul(CRC_BYTE_WORK)))
    }

    /// The cost of inflating `input` bytes to at most `output` bytes, paid before; the blocks
    /// are charged as they are read, from what is left (paranoid-inflate's meter).
    fn inflate(&mut self, input: u64, output: u64) -> Result<(), Error> {
        self.spend(
            input
                .saturating_mul(INFLATE_INPUT_WORK)
                .saturating_add(output.saturating_mul(INFLATE_OUTPUT_WORK)),
        )
    }

    /// Inflates the zlib stream `parts` (in order, as if joined) to at most `limit` bytes, its
    /// blocks charged from the
    /// allowance left. Image data (`exact`) is `limit` bytes exactly: that is reserved at once,
    /// and its checksum is not computed, since a wrong one on whole data is no damage here (as
    /// the png crate and browsers have it). Metadata reserves nothing and is verified: a profile
    /// that fails its checksum is left out.
    fn zlib(
        &mut self,
        parts: &[&[u8]],
        limit: usize,
        exact: bool,
    ) -> Result<paranoid_inflate::Decoded, Error> {
        let left = self.max.saturating_sub(self.spent);
        let mut blocks = 0;
        let reserve = if exact { limit } else { 0 };
        // libpng refuses a stream with no zlib header; so do we, for data and metadata alike.
        let options = paranoid_inflate::Options {
            limit,
            max_work: left,
            reserve,
            verify: !exact,
            accept_raw: false,
        };
        let decoded = paranoid_inflate::zlib_parts(parts, options, &mut blocks);
        // (When it stops at what was left, it says how much it would have been.)
        self.spend(blocks.min(left))?;
        match decoded.problem {
            Some(paranoid_inflate::Error::WorkLimit) => Err(Error::WorkLimit),
            Some(paranoid_inflate::Error::AllocationFailed) => Err(Error::OutOfMemory),
            Some(_) | None => Ok(decoded),
        }
    }
}

/// An APNG frame control (`fcTL`: 26 bytes, its sequence number first).
#[derive(Clone, Copy, Debug)]
struct Control {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    delay_num: u16,
    delay_den: u16,
    dispose: Dispose,
    blend: Blend,
}

/// A frame found by the walk: its control, and its data (the `IDAT` run for a first frame that is
/// the default image, its `fdAT` payloads otherwise).
#[derive(Debug)]
struct FoundFrame {
    control: Control,
    data: Vec<Range<usize>>,
    /// Its data failed a CRC or was cut by the end of the file.
    damaged: bool,
    /// Its data is the `IDAT` run (the first frame, when the default image is part of the
    /// animation).
    default: bool,
}

/// What the walk found.
#[derive(Debug)]
struct Parsed {
    header: Header,
    /// The header or palette failed its CRC: used as it stands, but no image is complete.
    doubtful: bool,
    /// The palette, RGB, at most 256 entries.
    palette: Vec<[u8; 3]>,
    /// `tRNS`: palette alphas, or the 16-bit key of grey (one) or RGB (three).
    alphas: Vec<u8>,
    key: Option<[u16; 3]>,
    /// The `IDAT` run.
    image_data: Vec<Range<usize>>,
    /// A chunk of the `IDAT` run failed its CRC or was cut by the end of the file.
    image_damaged: bool,
    info: Info,
    frames: Vec<FoundFrame>,
    /// Why the animation is invalid, if it is.
    animation_problem: Option<&'static str>,
}

/// Pushes onto `v`, failing instead of aborting when memory is short.
pub(crate) fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    v.push(item);
    Ok(())
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes(*bytes))
}

/// A `tRNS` key sample at the image's bit depth: its low bits. The specification has the others
/// zero (§11.3.1.1); libpng passes over them when they are not, and so do we.
fn key_sample(v: u16, depth: u8) -> u16 {
    v & u16::MAX.checked_shr(16u32.saturating_sub(u32::from(depth))).unwrap_or(0)
}

/// Reads `IHDR` (§11.2.1), checking it against the specification and `limits`: whether its CRC
/// holds is the caller's to see to.
fn read_header(chunk: &Chunk<'_>, limits: Limits) -> Result<Header, Error> {
    if &chunk.kind == b"CgBI" {
        return Err(Error::Unsupported("Apple's CgBI PNG variant"));
    }
    if &chunk.kind != b"IHDR" {
        return Err(Error::Corrupt("the first chunk is not IHDR"));
    }
    let &[w0, w1, w2, w3, h0, h1, h2, h3, depth, colour, compression, filter, interlace] =
        chunk.data
    else {
        return Err(Error::Corrupt("an IHDR chunk not 13 bytes long"));
    };
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    // §11.2.1: 1 to 2^31 - 1.
    if width == 0 || height == 0 || width > 0x7FFF_FFFF || height > 0x7FFF_FFFF {
        return Err(Error::Corrupt("a width or height outside 1 to 2^31 - 1"));
    }
    let colour = match colour {
        0 => ColourType::Grey,
        2 => ColourType::Rgb,
        3 => ColourType::Indexed,
        4 => ColourType::GreyAlpha,
        6 => ColourType::Rgba,
        _ => return Err(Error::Corrupt("an unknown colour type")),
    };
    let depth_ok = match colour {
        ColourType::Grey => matches!(depth, 1 | 2 | 4 | 8 | 16),
        ColourType::Indexed => matches!(depth, 1 | 2 | 4 | 8),
        ColourType::Rgb | ColourType::GreyAlpha | ColourType::Rgba => matches!(depth, 8 | 16),
    };
    if !depth_ok {
        return Err(Error::Corrupt("a bit depth the colour type does not allow"));
    }
    if compression != 0 || filter != 0 {
        return Err(Error::Corrupt("an unknown compression or filter method"));
    }
    let interlaced = match interlace {
        0 => false,
        1 => true,
        _ => return Err(Error::Corrupt("an unknown interlace method")),
    };
    if width > limits.max_side
        || height > limits.max_side
        || u64::from(width).saturating_mul(u64::from(height)) > limits.max_pixels
    {
        return Err(Error::TooLarge { width, height });
    }
    Ok(Header { width, height, depth, colour, interlaced })
}

/// Reads `fcTL` (APNG §4.2) after its sequence number, checked against the canvas.
fn read_control(data: &[u8], header: Header) -> Result<Control, &'static str> {
    let field = |at| u32_at(data, at).ok_or("an fcTL chunk not 26 bytes long");
    if data.len() != 26 {
        return Err("an fcTL chunk not 26 bytes long");
    }
    let (width, height, x, y) = (field(4)?, field(8)?, field(12)?, field(16)?);
    let delay_num = u16_at(data, 20).ok_or("an fcTL chunk not 26 bytes long")?;
    let delay_den = u16_at(data, 22).ok_or("an fcTL chunk not 26 bytes long")?;
    let dispose = match data.get(24) {
        Some(0) => Dispose::None,
        Some(1) => Dispose::Background,
        Some(2) => Dispose::Previous,
        _ => return Err("an unknown dispose_op"),
    };
    let blend = match data.get(25) {
        Some(0) => Blend::Source,
        Some(1) => Blend::Over,
        _ => return Err("an unknown blend_op"),
    };
    let inside = |at: u32, len: u32, side: u32| at.checked_add(len).is_some_and(|end| end <= side);
    if width == 0
        || height == 0
        || !inside(x, width, header.width)
        || !inside(y, height, header.height)
    {
        return Err("a frame outside the canvas");
    }
    Ok(Control { width, height, x, y, delay_num, delay_den, dispose, blend })
}

/// Inflates an ancillary chunk's zlib data, paying first for the most it could produce.
fn inflate_metadata(data: &[u8], meter: &mut Meter) -> Result<Option<Vec<u8>>, Error> {
    let input = u64::try_from(data.len()).unwrap_or(u64::MAX);
    let most = input
        .saturating_mul(DEFLATE_MAX_RATIO)
        .min(u64::try_from(MAX_METADATA).unwrap_or(u64::MAX));
    meter.inflate(input, most)?;
    let decoded = meter.zlib(&[data], MAX_METADATA, false)?;
    Ok(decoded.problem.is_none().then_some(decoded.data))
}

/// Copies `data`, failing instead of aborting when memory is short.
fn copy(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
    v.extend_from_slice(data);
    Ok(v)
}

/// `iCCP` (§11.3.2.3): a name of 1 to 79 bytes, a zero, compression method 0, zlib data.
fn read_icc(data: &[u8], meter: &mut Meter) -> Result<Option<Vec<u8>>, Error> {
    let Some(end) = data.iter().position(|&b| b == 0) else { return Ok(None) };
    if !(1..=79).contains(&end) {
        return Ok(None);
    }
    match data.get(end.saturating_add(1)..).and_then(<[u8]>::split_first) {
        Some((0, compressed)) => inflate_metadata(compressed, meter),
        Some(_) | None => Ok(None),
    }
}

/// The keyword of an XMP packet in `iTXt` (XMP specification part 3, §1.1.5).
const XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp\0";

/// `iTXt` (§11.3.3.4) with the XMP keyword: its text, inflated if compressed.
fn read_xmp(data: &[u8], meter: &mut Meter) -> Result<Option<Vec<u8>>, Error> {
    let Some(rest) = data.strip_prefix(XMP_KEYWORD) else { return Ok(None) };
    let Some((&[flag, method], rest)) = rest.split_first_chunk::<2>() else { return Ok(None) };
    // The language tag and the translated keyword, each ended by a zero.
    let mut text = rest;
    for _ in 0..2 {
        let Some(end) = text.iter().position(|&b| b == 0) else { return Ok(None) };
        text = text.get(end.saturating_add(1)..).unwrap_or_default();
    }
    match (flag, method) {
        (0, _) => copy(text).map(Some),
        (1, 0) => inflate_metadata(text, meter),
        _ => Ok(None),
    }
}

/// Walks every chunk, paying for each, and gathers what decoding and probing need.
#[expect(clippy::too_many_lines, reason = "one match over the chunk types, read in order")]
fn parse(data: &[u8], limits: Limits, meter: &mut Meter) -> Result<Parsed, Error> {
    let mut walker = Walker::new(data)?;
    let first = walker.next_chunk().ok_or(Error::Truncated)??;
    if first.cut {
        return Err(Error::Truncated);
    }
    meter.chunk(&first)?;
    let header = read_header(&first, limits)?;
    let mut p = Parsed {
        header,
        doubtful: !first.crc_ok,
        palette: Vec::new(),
        alphas: Vec::new(),
        key: None,
        image_data: Vec::new(),
        image_damaged: false,
        info: Info {
            width: header.width,
            height: header.height,
            bit_depth: header.depth,
            colour: header.colour,
            interlaced: header.interlaced,
            transparency: false,
            icc: None,
            exif: None,
            xmp: None,
            gamma: None,
            density: None,
            srgb: None,
            chromaticities: None,
            cicp: None,
            animation: None,
        },
        frames: Vec::new(),
        animation_problem: None,
    };
    let mut control: Option<Animation> = None;
    // Where the walk is: before the IDAT run, inside it, or past it.
    let (mut seen_idat, mut idat_done) = (false, false);
    // APNG sequence numbers run from 0 over fcTL and fdAT alike.
    let mut sequence = 0u32;
    let mut pending: Option<Control> = None;
    loop {
        let chunk = match walker.next_chunk() {
            None => break,
            Some(Ok(chunk)) => chunk,
            Some(Err(_)) => {
                // Cut short or unreadable: what came before stands.
                if seen_idat && !idat_done {
                    p.image_damaged = true;
                }
                if let Some(frame) = p.frames.last_mut() {
                    frame.damaged = true;
                }
                break;
            }
        };
        meter.chunk(&chunk)?;
        let kind = &chunk.kind;
        if seen_idat && kind != b"IDAT" {
            idat_done = true;
        }
        if chunk.cut {
            // The data ends here: what there is of the image data is kept, and is damaged.
            if kind == b"IDAT" && !idat_done {
                if header.colour == ColourType::Indexed && p.palette.is_empty() {
                    return Err(Error::Corrupt("an indexed image with no PLTE before IDAT"));
                }
                push(&mut p.image_data, chunk.range(0))?;
                p.image_damaged = true;
            } else if kind == b"fdAT"
                && control.is_some()
                && p.animation_problem.is_none()
                && u32_at(chunk.data, 0) == Some(sequence)
                && let Some(frame) = p.frames.last_mut()
            {
                push(&mut frame.data, chunk.range(4))?;
                frame.damaged = true;
            }
            break;
        }
        if !chunk.crc_ok {
            // What the image cannot do without is used as it stands (libpng gives up there, unless
            // told as browsers tell it, PNG_CRC_QUIET_USE); anything else is passed over, as
            // libpng does.
            if kind == b"IDAT" && !idat_done {
                p.image_damaged = true;
            } else if kind == b"PLTE" && !seen_idat {
                p.doubtful = true;
            } else if kind == b"IEND" {
                break;
            } else {
                if kind == b"fdAT"
                    && p.animation_problem.is_none()
                    && let Some(frame) = p.frames.last_mut()
                {
                    // Its sequence number may be what is damaged: taken for the one due.
                    sequence = sequence.saturating_add(1);
                    push(&mut frame.data, chunk.range(4))?;
                    frame.damaged = true;
                }
                continue;
            }
        }
        match kind {
            b"IEND" => break,
            b"IDAT" => {
                if idat_done {
                    continue;
                }
                if header.colour == ColourType::Indexed && p.palette.is_empty() {
                    return Err(Error::Corrupt("an indexed image with no PLTE before IDAT"));
                }
                seen_idat = true;
                push(&mut p.image_data, chunk.range(0))?;
            }
            b"PLTE" => {
                if seen_idat || !p.palette.is_empty() {
                    continue;
                }
                let (entries, rest) = chunk.data.as_chunks::<3>();
                if !rest.is_empty() || entries.is_empty() || entries.len() > 256 {
                    if header.colour == ColourType::Indexed {
                        return Err(Error::Corrupt("a PLTE chunk of other than 1 to 256 entries"));
                    }
                    continue;
                }
                if matches!(header.colour, ColourType::Grey | ColourType::GreyAlpha) {
                    continue;
                }
                p.palette.try_reserve_exact(entries.len()).map_err(|_e| Error::OutOfMemory)?;
                p.palette.extend_from_slice(entries);
            }
            b"tRNS" => {
                if seen_idat || p.info.transparency {
                    continue;
                }
                let d = chunk.data;
                match header.colour {
                    ColourType::Indexed => {
                        if !d.is_empty() && d.len() <= p.palette.len() {
                            p.alphas = copy(d)?;
                            p.info.transparency = true;
                        }
                    }
                    ColourType::Grey => {
                        if let (2, Some(g)) = (d.len(), u16_at(d, 0)) {
                            let g = key_sample(g, header.depth);
                            p.key = Some([g, g, g]);
                            p.info.transparency = true;
                        }
                    }
                    ColourType::Rgb => {
                        if let (6, Some(r), Some(g), Some(b)) =
                            (d.len(), u16_at(d, 0), u16_at(d, 2), u16_at(d, 4))
                        {
                            p.key = Some([r, g, b].map(|v| key_sample(v, header.depth)));
                            p.info.transparency = true;
                        }
                    }
                    ColourType::GreyAlpha | ColourType::Rgba => {}
                }
            }
            b"iCCP" => {
                if p.info.icc.is_none() && !seen_idat {
                    p.info.icc = read_icc(chunk.data, meter)?;
                }
            }
            b"eXIf" => {
                if p.info.exif.is_none() {
                    p.info.exif = Some(copy(chunk.data)?);
                }
            }
            b"iTXt" => {
                if p.info.xmp.is_none() {
                    p.info.xmp = read_xmp(chunk.data, meter)?;
                }
            }
            b"gAMA" => {
                if let (None, Ok(gamma)) = (p.info.gamma, <[u8; 4]>::try_from(chunk.data)) {
                    p.info.gamma = Some(u32::from_be_bytes(gamma));
                }
            }
            b"pHYs" => {
                // §11.3.4.3: two densities and a unit, 0 or 1.
                if let (None, &[a, b, c, d, e, f, g, h, unit @ 0..=1]) =
                    (p.info.density, chunk.data)
                {
                    let (x, y) =
                        (u32::from_be_bytes([a, b, c, d]), u32::from_be_bytes([e, f, g, h]));
                    p.info.density = (x > 0 && y > 0).then_some(Density { x, y, unit });
                }
            }
            b"sRGB" => {
                // §11.3.2.5: one byte, an intent of 0 to 3; anything else says nothing.
                if let (None, &[intent @ 0..=3]) = (p.info.srgb, chunk.data) {
                    p.info.srgb = Some(intent);
                }
            }
            b"cHRM" => {
                if chunk.data.len() == 32 && p.info.chromaticities.is_none() {
                    let mut c = [0u32; 8];
                    for (slot, bytes) in c.iter_mut().zip(chunk.data.as_chunks::<4>().0) {
                        *slot = u32::from_be_bytes(*bytes);
                    }
                    p.info.chromaticities = Some(c);
                }
            }
            b"cICP" => {
                if let (None, Ok(c)) = (p.info.cicp, <[u8; 4]>::try_from(chunk.data)) {
                    p.info.cicp = Some(c);
                }
            }
            b"acTL" => {
                if control.is_none() && !seen_idat {
                    let frames = u32_at(chunk.data, 0).unwrap_or(0);
                    let plays = u32_at(chunk.data, 4).unwrap_or(0);
                    if chunk.data.len() == 8 && frames > 0 {
                        control = Some(Animation { frames, plays, default_is_first: false });
                    }
                }
            }
            b"fcTL" => {
                if control.is_none() || p.animation_problem.is_some() {
                    continue;
                }
                if u32_at(chunk.data, 0) != Some(sequence) {
                    p.animation_problem = Some("APNG sequence numbers out of order");
                    continue;
                }
                sequence = sequence.saturating_add(1);
                match read_control(chunk.data, header) {
                    Err(why) => p.animation_problem = Some(why),
                    Ok(c) if !seen_idat => {
                        // The default image is the first frame, and fills the canvas.
                        if (c.x, c.y, c.width, c.height) != (0, 0, header.width, header.height) {
                            p.animation_problem = Some("a first frame that is not the canvas");
                        }
                        pending = Some(c);
                    }
                    Ok(c) => {
                        let frame = FoundFrame {
                            control: c,
                            data: Vec::new(),
                            damaged: false,
                            default: false,
                        };
                        push(&mut p.frames, frame)?;
                    }
                }
            }
            b"fdAT" => {
                if control.is_none() || p.animation_problem.is_some() {
                    continue;
                }
                if u32_at(chunk.data, 0) != Some(sequence) {
                    p.animation_problem = Some("APNG sequence numbers out of order");
                    continue;
                }
                sequence = sequence.saturating_add(1);
                // Frames are listed only once the image data has begun (a frame control before
                // it waits for the IDAT run), so an fdAT before IDAT finds none.
                match p.frames.last_mut() {
                    Some(frame) => {
                        push(&mut frame.data, chunk.range(4))?;
                    }
                    None => p.animation_problem = Some("an fdAT chunk with no frame"),
                }
            }
            _ => {
                if chunk.critical() {
                    return Err(Error::Unsupported("an unknown critical chunk"));
                }
            }
        }
        // The first frame, when it is the default image, takes the IDAT run as it ends.
        if idat_done && let Some(c) = pending.take() {
            p.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            let frame = FoundFrame {
                control: c,
                data: Vec::new(),
                damaged: p.image_damaged,
                default: true,
            };
            p.frames.insert(0, frame);
        }
    }
    if let Some(c) = pending.take() {
        // The data ended with the IDAT run.
        let frame =
            FoundFrame { control: c, data: Vec::new(), damaged: p.image_damaged, default: true };
        p.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        p.frames.insert(0, frame);
    }
    if let Some(mut animation) = control {
        if p.frames.is_empty() && p.animation_problem.is_none() {
            p.animation_problem = Some("an APNG with no frames");
        }
        animation.default_is_first = p.frames.first().is_some_and(|f| f.default);
        if p.animation_problem.is_none() {
            p.info.animation = Some(animation);
        }
    }
    Ok(p)
}

/// Reads the chunks: the header, the colour and metadata chunks, and APNG's animation control.
///
/// # Errors
/// [`Error::Truncated`] when the data ends inside the signature or header;
/// [`Error::Corrupt`] for a bad signature, header or palette; [`Error::TooLarge`] past `limits`;
/// [`Error::Unsupported`] for an unknown critical chunk; [`Error::WorkLimit`] when walking the
/// chunks (or inflating ICC or XMP) costs more than `limits.max_work`.
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    probe_metered(data, limits, &mut 0)
}

/// [`probe`], adding the work it was charged to `work` as [`decode_metered`] does.
///
/// # Errors
/// As [`probe`].
pub fn probe_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Info, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = parse(data, limits, &mut meter).map(|p| p.info);
    *work = work.saturating_add(meter.spent);
    result
}

/// Decodes the image: for an APNG, the default image.
///
/// # Errors
/// As [`probe`]; [`Error::Truncated`] when there is no image data at all; and
/// [`Error::Corrupt`] when no row of it decodes.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], adding the work it was charged to `work` (units of about a nanosecond, see
/// [`Limits::max_work`]) whether it succeeds or fails: never more than was allowed.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    with_rows(data, limits, work, pixels::decode)
}

/// [`decode`], with samples of 16 bits: those stored so as they are, and all others made so. It adds the work it was
/// charged to `work` as [`decode_metered`] does.
///
/// # Errors
/// As [`decode`].
pub fn decode_deep(data: &[u8], limits: Limits, work: &mut u64) -> Result<DeepImage, Error> {
    with_rows(data, limits, work, |p, parts, size, damaged, meter| {
        if p.header.depth == 16 {
            return pixels::decode_deep(p, parts, size, damaged, meter);
        }
        let (Image { raster, complete }, rows) = pixels::decode(p, parts, size, damaged, meter)?;
        let samples = u64::try_from(raster.samples().len()).unwrap_or(u64::MAX);
        meter.spend(samples.saturating_mul(SAMPLE_WORK))?;
        let deep = Deep::of(&raster).map_err(|_e| Error::OutOfMemory)?;
        Ok((DeepImage { deep, complete }, rows))
    })
}

/// Reads the image, and gives its data to what makes a picture of it, which says too of how many rows.
fn with_rows<T>(
    data: &[u8],
    limits: Limits,
    work: &mut u64,
    make: impl FnOnce(&Parsed, &[&[u8]], (u32, u32), bool, &mut Meter) -> Result<(T, usize), Error>,
) -> Result<T, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = parse(data, limits, &mut meter).and_then(|p| {
        if p.image_data.is_empty() {
            return Err(Error::Truncated);
        }
        let size = (p.header.width, p.header.height);
        let parts = parts(data, &p.image_data)?;
        let (image, rows) = make(&p, &parts, size, p.image_damaged, &mut meter)?;
        // Nothing to show: an error says so, where an empty picture would not.
        if rows == 0 {
            Err(Error::Corrupt("image data of which no row decodes"))
        } else {
            Ok(image)
        }
    });
    *work = work.saturating_add(meter.spent);
    result
}

/// The layout of the decoded samples of `colour`, with an alpha channel for `tRNS`.
fn output_channels(colour: ColourType, transparency: bool) -> Channels {
    match (colour, transparency) {
        (ColourType::Grey, false) => Channels::GREY,
        (ColourType::Rgb | ColourType::Indexed, false) => Channels::RGB,
        (ColourType::Grey, true) | (ColourType::GreyAlpha, _) => {
            Channels::new(2, true).unwrap_or(Channels::RGBA)
        }
        (ColourType::Rgb | ColourType::Indexed, true) | (ColourType::Rgba, _) => Channels::RGBA,
    }
}

/// The pieces of `data` at `ranges` (the walk found them inside it).
fn parts<'d>(data: &'d [u8], ranges: &[Range<usize>]) -> Result<Vec<&'d [u8]>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(ranges.len()).map_err(|_e| Error::OutOfMemory)?;
    out.extend(ranges.iter().filter_map(|r| data.get(r.clone())));
    Ok(out)
}

/// An APNG's frames, decoded one at a time, in order.
///
/// It holds its data as any `D: AsRef<[u8]>`: a borrowed slice, or an owner such as
/// `Arc<[u8]>`, so that a viewer can keep the frames of an animation it plays for as long as a
/// window lives (Cartouche, 2026-12-20). What the walk found is kept as byte ranges into the data,
/// so it borrows nothing from itself.
pub struct Frames<D> {
    data: D,
    parsed: Parsed,
    next: usize,
    meter: Meter,
}

impl<D> fmt::Debug for Frames<D> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frames")
            .field("parsed", &self.parsed)
            .field("next", &self.next)
            .field("meter", &self.meter)
            .finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>> Frames<D> {
    /// The frames of an APNG.
    ///
    /// # Errors
    /// As [`probe`]; [`Error::Unsupported`] for a still PNG; [`Error::Corrupt`] for an APNG whose
    /// frame controls are invalid (show [`decode`]'s default image instead, as browsers do).
    pub fn new(data: D, limits: Limits) -> Result<Self, Error> {
        let mut meter = Meter { spent: 0, max: limits.max_work };
        let parsed = parse(data.as_ref(), limits, &mut meter)?;
        if let Some(why) = parsed.animation_problem {
            return Err(Error::Corrupt(why));
        }
        if parsed.info.animation.is_none() {
            return Err(Error::Unsupported("a still PNG has no frames"));
        }
        Ok(Self { data, parsed, next: 0, meter })
    }

    /// The frames found, in all (a truncated file may hold fewer than its animation control says).
    #[must_use]
    pub fn count(&self) -> usize {
        self.parsed.frames.len()
    }

    /// What the file says about the animation.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.parsed.info
    }

    /// The work charged so far: the walk and every frame decoded.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.meter.spent
    }

    /// The next frame, or `None` after the last.
    ///
    /// # Errors
    /// [`Error::Truncated`] for a frame with no data; [`Error::WorkLimit`] once the frames of
    /// this pass cost more than the allowance; [`Error::OutOfMemory`].
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        let Some(found) = self.parsed.frames.get(self.next) else { return Ok(None) };
        self.next = self.next.saturating_add(1);
        let c = found.control;
        let ranges = if found.default { &self.parsed.image_data } else { &found.data };
        if ranges.is_empty() {
            return Err(Error::Truncated);
        }
        let parts = parts(self.data.as_ref(), ranges)?;
        // A frame of which nothing decodes is still a frame: the ones after it play.
        let (image, _rows) = pixels::decode(
            &self.parsed,
            &parts,
            (c.width, c.height),
            found.damaged,
            &mut self.meter,
        )?;
        Ok(Some(Frame {
            x: c.x,
            y: c.y,
            image,
            delay_num: c.delay_num,
            delay_den: c.delay_den,
            dispose: c.dispose,
            blend: c.blend,
        }))
    }
}
