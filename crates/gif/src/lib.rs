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
//! A GIF decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every
//! length checked, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] walks the blocks: the logical screen, the global palette, the number of images, the
//! first image's rectangle and the loop count. [`Frames`] decodes the images in order, each with
//! the graphic control that applies to it: its palette indices (de-interlaced), the palette they
//! index, its transparent index, delay and disposal. [`Frame::rgba`] turns one into RGBA.
//! Composing frames on the screen is the caller's.
//!
//! The indices equal giflib's (`DGifSlurp`), checked in the gate. Damage is not all-or-nothing:
//! image data that ends early, or holds a code that names nothing, decodes to where it breaks,
//! and [`Frame::decoded`] says how far that was.

use paranoid_lzw::Variant;
pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;
use std::num::NonZeroUsize;

/// Why a GIF could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header or the logical screen descriptor.
    Truncated,
    /// A valid GIF this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid GIF.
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
            Self::Truncated => f.write_str("the GIF data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported GIF: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt GIF: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} GIF is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the GIF needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the GIF"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest width or height, of the screen or of any image.
    pub max_side: u32,
    /// The most pixels of the screen, and of any image.
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond: bytes walked, and each image's data and
    /// pixels, charged before the image is decoded. For [`Frames`] it covers every image of one
    /// pass; past it, [`Error::WorkLimit`].
    pub max_work: u64,
}

impl Default for Limits {
    /// GIF's own largest side (its fields are 16 bits), 200 MP (Cartouche's default), and 2^34
    /// units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 65_535, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// An image's place on the logical screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: u16,
    pub top: u16,
    pub width: u16,
    pub height: u16,
}

/// What [`probe`] learns from the blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// The logical screen.
    pub width: u16,
    pub height: u16,
    /// The background colour's index in the global palette.
    pub background: u8,
    pub global_palette: Option<Vec<[u8; 3]>>,
    /// Images in the file (those whose descriptor is whole).
    pub images: usize,
    /// The first image's rectangle.
    pub first: Option<Rect>,
    /// The NETSCAPE2.0 (or ANIMEXTS1.0) loop count: repeats after the first pass, 0 forever;
    /// `None` without one.
    pub loops: Option<u16>,
}

/// What to do with an image's rectangle before the next is drawn (the `GIF89a` specification, §23).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispose {
    /// 0: no disposal specified.
    Unspecified,
    /// 1: left in place.
    Keep,
    /// 2: restored to the background.
    Background,
    /// 3: restored to what was there before.
    Previous,
    /// 4 to 7, which the `GIF89a` specification leaves undefined.
    Reserved(u8),
}

/// One image, with the graphic control before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub rect: Rect,
    pub interlaced: bool,
    /// The palette the indices refer to: the image's own, or the global one; empty when there is
    /// neither.
    pub palette: Vec<[u8; 3]>,
    pub transparent: Option<u8>,
    /// Hundredths of a second.
    pub delay: u16,
    pub dispose: Dispose,
    pub user_input: bool,
    /// Palette indices, `width × height`, in display order (de-interlaced). Pixels past
    /// [`Frame::decoded`] are 0.
    pub indices: Vec<u8>,
    /// Pixels decoded, in the order they were stored (interlaced or not): all of them unless the
    /// data broke off.
    pub decoded: usize,
}

impl Frame {
    /// Every pixel decoded.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.decoded == self.indices.len()
    }

    /// The image as RGBA: the transparent index and pixels never decoded are transparent black;
    /// an index past the palette is opaque black.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`]; [`Error::Corrupt`] for an image of no pixels.
    pub fn rgba(&self) -> Result<Raster, Error> {
        let size = Size::new(u32::from(self.rect.width), u32::from(self.rect.height))
            .ok_or(Error::Corrupt("an image of no pixels"))?;
        let mut out = Vec::new();
        out.try_reserve_exact(self.indices.len().saturating_mul(4))
            .map_err(|_e| Error::OutOfMemory)?;
        // Each index's RGBA, looked up once a frame rather than once a pixel.
        let mut lut = [[0u8, 0, 0, 255]; 256];
        for (slot, &[r, g, b]) in lut.iter_mut().zip(&self.palette) {
            *slot = [r, g, b, 255];
        }
        if let Some(slot) = self.transparent.and_then(|t| lut.get_mut(usize::from(t))) {
            *slot = [0, 0, 0, 0];
        }
        out.resize(self.indices.len().saturating_mul(4), 0);
        for (px, &index) in out.as_chunks_mut::<4>().0.iter_mut().zip(&self.indices) {
            *px = lut.get(usize::from(index)).copied().unwrap_or_default();
        }
        if !self.complete() {
            let width = usize::from(self.rect.width);
            // Counted by hand: `enumerate` carries an overflow panic.
            let mut stored = 0usize;
            for row in rows(self.rect.height, self.interlaced) {
                let first = stored.saturating_mul(width);
                stored = stored.saturating_add(1);
                let keep = self.decoded.saturating_sub(first).min(width);
                let start = row.saturating_mul(width).saturating_add(keep).saturating_mul(4);
                let end = row.saturating_add(1).saturating_mul(width).saturating_mul(4);
                if let Some(missing) = out.get_mut(start..end) {
                    missing.fill(0);
                }
            }
        }
        Raster::new(size, Channels::RGBA, out).map_err(|_e| Error::OutOfMemory)
    }
}

/// The display row of each stored row, in stored order (the `GIF89a` specification, appendix
/// E: rows 0, 8, 16, ...; then 4, 12, ...; then 2, 6, ...; then 1, 3, ...).
fn rows(height: u16, interlaced: bool) -> Rows {
    let passes: &'static [(usize, usize)] =
        if interlaced { &[(0, 8), (4, 8), (2, 4), (1, 2)] } else { &[(0, 1)] };
    Rows { passes, pass: 0, next: 0, height: usize::from(height) }
}

/// The rows of [`rows`], stepped by hand: `step_by` carries a panic for a step of 0.
struct Rows {
    /// Each pass's first row and step.
    passes: &'static [(usize, usize)],
    pass: usize,
    next: usize,
    height: usize,
}

impl Iterator for Rows {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        loop {
            let &(_, step) = self.passes.get(self.pass)?;
            if self.next < self.height {
                let row = self.next;
                self.next = self.next.saturating_add(step);
                return Some(row);
            }
            self.pass = self.pass.saturating_add(1);
            self.next = self.passes.get(self.pass).map_or(usize::MAX, |&(first, _)| first);
        }
    }
}

/// Units of work per byte walked: block headers read and sub-blocks skipped or copied.
const BYTE_WORK: u64 = 1;
/// Units of work per sub-block or block, however short.
const BLOCK_WORK: u64 = 8;
/// Units of work per byte of image data: LZW codes read.
const DATA_WORK: u64 = 4;
/// Units of work per pixel of an image: its LZW string written, de-interlaced and placed. Noisy
/// images, whose codes are short, cost the most a pixel (tests/meter.rs).
const PIXEL_WORK: u64 = 6;
/// Units of work per image, however small: its buffers, palette and decoder set up.
const FRAME_WORK: u64 = 256;

/// The GIF signatures (the `GIF89a` specification, §17).
const SIGNATURES: [&[u8; 6]; 2] = [b"GIF87a", b"GIF89a"];

/// Work counted against an allowance.
#[derive(Debug)]
struct Meter {
    spent: u64,
    max: u64,
}

impl Meter {
    fn spend(&mut self, units: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.max { Err(Error::WorkLimit) } else { Ok(()) }
    }

    /// The cost of walking `bytes` bytes in `blocks` pieces.
    fn walk(&mut self, bytes: usize, blocks: usize) -> Result<(), Error> {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        let blocks = u64::try_from(blocks).unwrap_or(u64::MAX);
        self.spend(
            bytes.saturating_mul(BYTE_WORK).saturating_add(blocks.saturating_mul(BLOCK_WORK)),
        )
    }
}

/// A copy of `palette`, failing instead of aborting when memory is short.
fn copy(palette: &[[u8; 3]]) -> Result<Vec<[u8; 3]>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(palette.len()).map_err(|_e| Error::OutOfMemory)?;
    v.extend_from_slice(palette);
    Ok(v)
}

/// A reader over the data, every read checked.
#[derive(Debug, Clone)]
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos = self.pos.saturating_add(1);
        Some(b)
    }

    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let out = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.bytes(2)?;
        Some(u16::from_le_bytes([*b.first()?, *b.get(1)?]))
    }

    /// A colour table of `2^(size + 1)` entries, where it lies.
    fn palette(&mut self, size: u8) -> Option<&'a [[u8; 3]]> {
        let entries = 1usize.checked_shl(u32::from(size & 7).saturating_add(1))?;
        let bytes = self.bytes(entries.saturating_mul(3))?;
        Some(bytes.as_chunks::<3>().0)
    }

    /// Skips sub-blocks up to and including their terminator: the bytes and sub-blocks passed,
    /// and whether the terminator was reached.
    fn skip_sub_blocks(&mut self) -> (usize, usize, bool) {
        let (start, mut blocks) = (self.pos, 0usize);
        while let Some(len) = self.byte() {
            blocks = blocks.saturating_add(1);
            if len == 0 {
                return (self.pos.saturating_sub(start), blocks, true);
            }
            if self.bytes(usize::from(len)).is_none() {
                self.pos = self.data.len();
                break;
            }
        }
        (self.pos.saturating_sub(start), blocks, false)
    }
}

/// Reads the header and logical screen descriptor, checked against `limits`.
fn read_screen(data: &[u8], limits: Limits) -> Result<(Reader<'_>, Info), Error> {
    let mut r = Reader { data, pos: 0 };
    let Some(signature) = r.bytes(6) else {
        let partial = SIGNATURES.iter().any(|s| s.starts_with(data));
        return Err(if partial { Error::Truncated } else { Error::Corrupt("not a GIF") });
    };
    if !SIGNATURES.iter().any(|s| s.as_slice() == signature) {
        return Err(Error::Corrupt("not a GIF"));
    }
    let (Some(width), Some(height), Some(packed), Some(background), Some(_aspect)) =
        (r.u16(), r.u16(), r.byte(), r.byte(), r.byte())
    else {
        return Err(Error::Truncated);
    };
    check_size(u32::from(width), u32::from(height), limits)?;
    let global_palette = if packed & 0x80 != 0 {
        Some(copy(r.palette(packed & 7).ok_or(Error::Truncated)?)?)
    } else {
        None
    };
    let info =
        Info { width, height, background, global_palette, images: 0, first: None, loops: None };
    Ok((r, info))
}

fn check_size(width: u32, height: u32, limits: Limits) -> Result<(), Error> {
    if width > limits.max_side
        || height > limits.max_side
        || u64::from(width).saturating_mul(u64::from(height)) > limits.max_pixels
    {
        return Err(Error::TooLarge { width, height });
    }
    Ok(())
}

/// The graphic control extension's fields (the `GIF89a` specification, §23).
#[derive(Clone, Copy, Debug, Default)]
struct Control {
    transparent: Option<u8>,
    delay: u16,
    dispose: u8,
    user_input: bool,
}

/// What an extension held that matters here.
enum Extension {
    Control(Control),
    Loops(u16),
    Other,
}

/// Reads an extension after its introducer (0x21): its label and sub-blocks.
fn read_extension(r: &mut Reader<'_>, meter: &mut Meter) -> Result<Option<Extension>, Error> {
    let Some(label) = r.byte() else { return Ok(None) };
    let start = r.clone();
    let (bytes, blocks, ended) = r.skip_sub_blocks();
    meter.walk(bytes, blocks)?;
    if !ended {
        return Ok(None);
    }
    let mut body = start;
    let first = body.byte().and_then(|len| body.bytes(usize::from(len))).unwrap_or_default();
    Ok(Some(match (label, first) {
        (0xF9, &[packed, d0, d1, index]) => Extension::Control(Control {
            transparent: (packed & 1 != 0).then_some(index),
            delay: u16::from_le_bytes([d0, d1]),
            dispose: (packed >> 2) & 7,
            user_input: packed & 2 != 0,
        }),
        (0xFF, b"NETSCAPE2.0" | b"ANIMEXTS1.0") => {
            match body.byte().and_then(|len| body.bytes(usize::from(len))) {
                Some(&[1, lo, hi]) => Extension::Loops(u16::from_le_bytes([lo, hi])),
                _ => Extension::Other,
            }
        }
        _ => Extension::Other,
    }))
}

/// An image descriptor and its local palette.
struct Descriptor<'a> {
    rect: Rect,
    interlaced: bool,
    local: Option<&'a [[u8; 3]]>,
}

fn read_descriptor<'a>(r: &mut Reader<'a>) -> Option<Descriptor<'a>> {
    let (left, top, width, height, packed) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.byte()?);
    let local = if packed & 0x80 != 0 { Some(r.palette(packed & 7)?) } else { None };
    Some(Descriptor {
        rect: Rect { left, top, width, height },
        interlaced: packed & 0x40 != 0,
        local,
    })
}

/// An image's blocks: its descriptor, LZW code size and data, walked and paid for.
struct Walked<'a> {
    descriptor: Descriptor<'a>,
    min_code_size: Option<u8>,
    /// A reader at the image data's first sub-block.
    data: Reader<'a>,
    /// Bytes of the data's sub-blocks, headers included.
    bytes: usize,
    /// The data's terminator was reached.
    ended: bool,
}

/// One block of the stream, read and paid for.
enum Block<'a> {
    Extension(Extension),
    Image(Walked<'a>),
    /// The trailer, the end of the data, or a byte that starts no block.
    End,
}

/// Reads the next block: the one walk [`probe`] and [`Frames`] share, so that they always agree
/// where each image starts and ends, whatever happens to an image afterwards.
fn next_block<'a>(r: &mut Reader<'a>, meter: &mut Meter) -> Result<Block<'a>, Error> {
    match r.byte() {
        Some(0x21) => Ok(read_extension(r, meter)?.map_or(Block::End, Block::Extension)),
        Some(0x2C) => {
            let Some(descriptor) = read_descriptor(r) else { return Ok(Block::End) };
            let min_code_size = r.byte();
            let data = r.clone();
            let (bytes, blocks, ended) =
                if min_code_size.is_some() { r.skip_sub_blocks() } else { (0, 0, false) };
            meter.walk(bytes, blocks)?;
            Ok(Block::Image(Walked { descriptor, min_code_size, data, bytes, ended }))
        }
        Some(_) | None => Ok(Block::End),
    }
}

/// Walks every block, paying for each.
///
/// # Errors
/// [`Error::Truncated`] when the data ends inside the header or screen descriptor;
/// [`Error::Corrupt`] for a bad signature; [`Error::TooLarge`] for a screen past `limits`;
/// [`Error::WorkLimit`] when the walk costs more than `limits.max_work`.
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let (mut r, mut info) = read_screen(data, limits)?;
    meter.walk(r.pos, 1)?;
    loop {
        match next_block(&mut r, &mut meter)? {
            Block::Extension(Extension::Loops(n)) => info.loops = info.loops.or(Some(n)),
            Block::Extension(Extension::Control(_) | Extension::Other) => {}
            Block::Image(image) => {
                info.first = info.first.or(Some(image.descriptor.rect));
                info.images = info.images.saturating_add(1);
                if !image.ended {
                    break;
                }
            }
            Block::End => break,
        }
    }
    Ok(info)
}

/// A GIF's images, decoded one at a time, in order.
///
/// It holds its data as any `D: AsRef<[u8]>`: a borrowed slice, or an owner such as
/// `Arc<[u8]>`, so that a viewer can keep the frames of an animation it plays for as long as a
/// window lives (Cartouche, 2026-12-20). Between frames it keeps only a position into the data,
/// so it borrows nothing from itself.
pub struct Frames<D> {
    data: D,
    state: State,
}

impl<D> fmt::Debug for Frames<D> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frames").field("state", &self.state).finish_non_exhaustive()
    }
}

/// Where [`Frames`] stands: everything but the data.
#[derive(Debug)]
struct State {
    /// The next byte to read.
    pos: usize,
    info: Info,
    limits: Limits,
    meter: Meter,
    /// The graphic control for the next image.
    control: Option<Control>,
    done: bool,
}

impl<D: AsRef<[u8]>> Frames<D> {
    /// The images of `data`.
    ///
    /// # Errors
    /// As [`probe`].
    pub fn new(data: D, limits: Limits) -> Result<Self, Error> {
        let mut meter = Meter { spent: 0, max: limits.max_work };
        let (pos, info) = {
            let (reader, info) = read_screen(data.as_ref(), limits)?;
            (reader.pos, info)
        };
        meter.walk(pos, 1)?;
        let state = State { pos, info, limits, meter, control: None, done: false };
        Ok(Self { data, state })
    }

    /// The screen and global palette (the counts [`probe`] adds are not filled in here).
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.state.info
    }

    /// The loop count, once the extension carrying it has been passed.
    #[must_use]
    pub fn loops(&self) -> Option<u16> {
        self.state.info.loops
    }

    /// The work charged so far.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.state.meter.spent
    }

    /// The next image; `None` after the trailer, or where the data ends or stops making sense
    /// between images. An image of no pixels (0 wide or high) comes back as a frame, with its
    /// control, and no indices.
    ///
    /// # Errors
    /// [`Error::TooLarge`] for an image past the limits; [`Error::Unsupported`] for an LZW code
    /// size outside 2 to 8; [`Error::WorkLimit`]; [`Error::OutOfMemory`]. After an error the
    /// next call goes on to the following image.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        let mut reader = Reader { data: self.data.as_ref(), pos: self.state.pos };
        let result = self.state.next_frame(&mut reader);
        self.state.pos = reader.pos;
        result
    }
}

impl State {
    fn next_frame(&mut self, reader: &mut Reader<'_>) -> Result<Option<Frame>, Error> {
        while !self.done {
            match next_block(reader, &mut self.meter)? {
                Block::Extension(Extension::Control(c)) => self.control = Some(c),
                Block::Extension(Extension::Loops(n)) => {
                    self.info.loops = self.info.loops.or(Some(n));
                }
                Block::Extension(Extension::Other) => {}
                Block::Image(image) => {
                    if !image.ended {
                        self.done = true;
                    }
                    let control = self.control.take().unwrap_or_default();
                    return self.image(image, control).map(Some);
                }
                Block::End => self.done = true,
            }
        }
        Ok(None)
    }

    /// Decodes an image already walked (and its walk paid for), with the control before it.
    fn image(&mut self, image: Walked<'_>, control: Control) -> Result<Frame, Error> {
        let Walked { descriptor: d, min_code_size, data: start, bytes, ended: _ } = image;
        let (width, height) = (u32::from(d.rect.width), u32::from(d.rect.height));
        check_size(width, height, self.limits)?;
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        self.meter.spend(
            u64::try_from(bytes)
                .unwrap_or(u64::MAX)
                .saturating_mul(DATA_WORK)
                .saturating_add(pixels.saturating_mul(PIXEL_WORK))
                .saturating_add(FRAME_WORK),
        )?;
        let count = usize::try_from(pixels).map_err(|_e| Error::TooLarge { width, height })?;
        let mut data = Vec::new();
        data.try_reserve_exact(bytes).map_err(|_e| Error::OutOfMemory)?;
        let mut blocks = start;
        while let Some(len) = blocks.byte().filter(|&len| len > 0) {
            let Some(part) = blocks.bytes(usize::from(len)) else {
                data.extend_from_slice(blocks.data.get(blocks.pos..).unwrap_or_default());
                break;
            };
            data.extend_from_slice(part);
        }
        let decoded = match min_code_size {
            Some(size) => {
                let variant = Variant::gif(size)
                    .ok_or(Error::Unsupported("an LZW code size outside 2 to 8"))?;
                paranoid_lzw::decode(&data, variant, count)
            }
            // The data ended after the descriptor.
            None => paranoid_lzw::Decoded { data: Vec::new(), problem: None },
        };
        if decoded.problem == Some(paranoid_lzw::Error::AllocationFailed) {
            return Err(Error::OutOfMemory);
        }
        drop(data);
        let stored = decoded.data;
        let decoded = stored.len();
        let indices = if d.interlaced {
            let mut indices = Vec::new();
            indices.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
            indices.resize(count, 0);
            let row = usize::from(d.rect.width);
            let width = NonZeroUsize::new(row).unwrap_or(NonZeroUsize::MIN);
            for (from, to) in stored.chunks(width.get()).zip(rows(d.rect.height, true)) {
                let at = to.saturating_mul(row);
                if let Some(dst) = indices.get_mut(at..at.saturating_add(from.len())) {
                    // A loop, which has no panic for lengths that differ (they do not).
                    for (d, s) in dst.iter_mut().zip(from) {
                        *d = *s;
                    }
                }
            }
            indices
        } else {
            // Already in display order: only the pixels never decoded are added.
            let mut indices = stored;
            indices
                .try_reserve_exact(count.saturating_sub(decoded))
                .map_err(|_e| Error::OutOfMemory)?;
            indices.resize(count, 0);
            indices
        };
        let palette = copy(d.local.or(self.info.global_palette.as_deref()).unwrap_or_default())?;
        let dispose = match control.dispose {
            0 => Dispose::Unspecified,
            1 => Dispose::Keep,
            2 => Dispose::Background,
            3 => Dispose::Previous,
            other => Dispose::Reserved(other),
        };
        Ok(Frame {
            rect: d.rect,
            interlaced: d.interlaced,
            palette,
            transparent: control.transparent,
            delay: control.delay,
            dispose,
            user_input: control.user_input,
            indices,
            decoded,
        })
    }
}
