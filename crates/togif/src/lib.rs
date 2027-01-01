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
//! Writes GIF files (GIF89a): a picture, or a short film that goes round.
//!
//! - [`encode`] makes a file of one picture, [`Writer`] of many, one after the other.
//! - A GIF has 256 colours at the most in each picture. If there are more, those are chosen that lie nearest to them, and what is between is mixed of dots.
//! - Of later pictures only what is new is written.
//! - What they make is read by any reader of GIF, `paranoid-gif` among them.

mod choice;
mod lzw;
mod paint;

use choice::{Few, Near};
use std::fmt;

/// Why no file is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Memory could not be reserved.
    AllocationFailed,
    /// A side of 0, or of more than 65,535.
    BadSize,
    /// Other samples than the picture should have, or another size than the pictures before.
    BadSamples,
    /// Not one picture was given.
    Empty,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "memory could not be reserved",
            Self::BadSize => "a GIF cannot have this size",
            Self::BadSamples => "these are not the samples of such a picture",
            Self::Empty => "a GIF without a picture is none",
        })
    }
}

impl std::error::Error for Error {}

/// A picture, whose samples are row by row, those of a pixel together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    /// Samples of a pixel: 1 is grey, 2 is grey and how opaque it is, 3 is red, green and blue, and 4 is these and how opaque it is. GIF only knows
    /// opaque and clear: what is less than half opaque is clear.
    pub channels: u8,
    pub samples: &'a [u8],
}

/// How colours are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ways {
    /// How many there can be in each picture, 2 to 256, what is clear among them. What is lower or higher counts as one of these.
    pub colours: u16,
    /// Colours that are not there are mixed of dots. Else slopes have steps; but files are smaller.
    pub is_dithered: bool,
}

impl Default for Ways {
    /// 256 colours, and dots.
    fn default() -> Self {
        Self { colours: 256, is_dithered: true }
    }
}

/// Makes room for so many more.
pub(crate) fn reserve<T>(to: &mut Vec<T>, more: usize) -> Result<(), Error> {
    to.try_reserve(more).map_err(|_e| Error::AllocationFailed)
}

/// So many that are all the same.
pub(crate) fn many<T: Clone>(count: usize, own: T) -> Result<Vec<T>, Error> {
    let mut all = Vec::new();
    reserve(&mut all, count)?;
    all.resize(count, own);
    Ok(all)
}

/// Red, green, blue, and 255; or four zeros for a pixel that is clear.
pub(crate) type Pixel = [u8; 4];
/// Of a pixel that is clear.
pub(crate) const CLEAR: Pixel = [0; 4];

/// A place in the picture: from where on, and how large.
#[derive(Clone, Copy)]
struct Place {
    left: usize,
    top: usize,
    wide: usize,
    high: usize,
}

/// Makes a file picture by picture.
pub struct Writer {
    size: (u16, u16),
    ways: Ways,
    /// How often all is shown again: `None` for once in all.
    again: Option<u16>,
    /// The colours that all pictures have that do not say others; none before the first is written.
    usual: Option<paint::Palette>,
    /// What was given last, and for how many hundredths of a second it is shown. It is not written before it is known what comes after it.
    last: Option<u16>,
    pixels: Vec<Pixel>,
    /// What is seen before it.
    before: Vec<Pixel>,
    /// The next one.
    next: Vec<Pixel>,
    near: Option<Near>,
}

impl fmt::Debug for Writer {
    /// (What it is made of is long, and says nothing.)
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer").field("size", &self.size).finish_non_exhaustive()
    }
}

impl Writer {
    /// For pictures of this size. `again` says how often all is shown again after the first time, 0 for ever, and `None` not at all.
    ///
    /// # Errors
    ///
    /// If there is no such GIF, or no memory.
    pub fn new(width: u32, height: u32, again: Option<u16>, ways: Ways) -> Result<Self, Error> {
        let size = (u16::try_from(width), u16::try_from(height));
        let (Ok(width @ 1..), Ok(height @ 1..)) = size else { return Err(Error::BadSize) };
        let count = usize::from(width).checked_mul(height.into()).ok_or(Error::BadSize)?;
        Ok(Self {
            size: (width, height),
            ways: Ways { colours: ways.colours.clamp(2, 256), ..ways },
            again,
            usual: None,
            last: None,
            pixels: many(count, CLEAR)?,
            before: many(count, CLEAR)?,
            next: many(count, CLEAR)?,
            near: None,
        })
    }

    /// The next picture, which is shown for so many hundredths of a second. What comes of the one before is put behind what is in `to`. (Most programs show one of
    /// less than two hundredths for ten.)
    ///
    /// # Errors
    ///
    /// If it is not as large as the GIF, or has other samples than it says: then nothing was done, and another can be given. Or if there is no memory.
    pub fn picture(
        &mut self,
        own: &Picture<'_>,
        hundredths: u16,
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let count = usize::from(own.channels);
        let all = self.next.len().checked_mul(count);
        let size = (u32::from(self.size.0), u32::from(self.size.1));
        if !(1..=4).contains(&count) || all != Some(own.samples.len()) {
            return Err(Error::BadSamples);
        }
        if size != (own.width, own.height) {
            return Err(Error::BadSamples);
        }
        for (to, own) in self.next.iter_mut().zip(own.samples.chunks_exact(count)) {
            *to = match *own {
                [grey] | [grey, 128..=255] => [grey, grey, grey, 255],
                [r, g, b] | [r, g, b, 128..=255] => [r, g, b, 255],
                _ => CLEAR,
            };
        }
        if let Some(shown) = self.last {
            // The same again is only shown longer.
            if self.next == self.pixels
                && let Some(both) = shown.checked_add(hundredths)
            {
                self.last = Some(both);
                return Ok(());
            }
            // What is clear now and was not before has to be taken away, which the picture before says.
            let mut pairs = self.next.iter().zip(&self.pixels);
            let is_emptied = pairs.any(|(next, own)| *next == CLEAR && *own != CLEAR);
            self.write(shown, is_emptied, to)?;
            if is_emptied {
                self.before.fill(CLEAR);
            } else {
                std::mem::swap(&mut self.before, &mut self.pixels);
            }
        }
        std::mem::swap(&mut self.pixels, &mut self.next);
        self.last = Some(hundredths);
        Ok(())
    }

    /// Puts the last picture behind what is in `to`, and the end of the file.
    ///
    /// # Errors
    ///
    /// If there was no picture, or there is no memory.
    pub fn finish(mut self, to: &mut Vec<u8>) -> Result<(), Error> {
        let shown = self.last.ok_or(Error::Empty)?;
        self.write(shown, false, to)?;
        put(to, b";")
    }

    /// Where the picture is another than what is seen before it.
    fn place(&self) -> Place {
        let wide = usize::from(self.size.0);
        let (mut left, mut right, mut top, mut bottom) = (wide, 0usize, usize::MAX, 0usize);
        let lines =
            self.pixels.chunks_exact(wide.max(1)).zip(self.before.chunks_exact(wide.max(1)));
        for (y, (own, before)) in (0..usize::MAX).zip(lines) {
            let mut pairs = own.iter().zip(before);
            if let Some(from) = pairs.position(|(own, before)| own != before) {
                let mut pairs = own.iter().zip(before);
                let to = pairs.rposition(|(own, before)| own != before).unwrap_or(from);
                left = left.min(from);
                right = right.max(to);
                top = top.min(y);
                bottom = y;
            }
        }
        if top == usize::MAX {
            // (There has to be something.)
            return Place { left: 0, top: 0, wide: 1, high: 1 };
        }
        let size = |from: usize, to: usize| to.saturating_sub(from).saturating_add(1);
        Place { left, top, wide: size(left, right), high: size(top, bottom) }
    }

    /// Writes the last picture. If it is emptied after it all is clear then.
    fn write(&mut self, shown: u16, is_emptied: bool, to: &mut Vec<u8>) -> Result<(), Error> {
        let (wide, high) = (usize::from(self.size.0), usize::from(self.size.1));
        let place = if is_emptied { Place { left: 0, top: 0, wide, high } } else { self.place() };
        // The pixels of the place, clear where nothing is new.
        let mut own = Vec::new();
        reserve(&mut own, place.wide.saturating_mul(place.high))?;
        let lines =
            self.pixels.chunks_exact(wide.max(1)).zip(self.before.chunks_exact(wide.max(1)));
        for (line, before) in lines.skip(place.top).take(place.high) {
            let pairs = line.iter().zip(before).skip(place.left).take(place.wide);
            own.extend(pairs.map(|(own, before)| if own == before { CLEAR } else { *own }));
        }
        let has_clear = own.contains(&CLEAR);
        let most = usize::from(self.ways.colours).saturating_sub(usize::from(has_clear));
        let mut numbers = Vec::new();
        reserve(&mut numbers, own.len())?;
        let mut palette = if let Some(few) = Few::of(&own, most, &mut numbers) {
            few
        } else {
            numbers.clear();
            if self.near.is_none() {
                self.near = Some(Near::new()?);
            }
            let Some(near) = &mut self.near else { return Err(Error::AllocationFailed) };
            let palette = choice::choose(&own, most)?;
            near.begin(&palette);
            paint::paint(&own, place.wide, self.ways.is_dithered, near, &mut numbers)?;
            palette
        };
        // What is clear has the number after the last colour.
        let clear = u8::try_from(palette.count).unwrap_or(255);
        for (to, _) in numbers.iter_mut().zip(&own).filter(|own| *own.1 == CLEAR) {
            *to = clear;
        }
        // (Also if nothing is clear but all will be after it: some programs, `FFmpeg` among them, put the background's colour there else.)
        let has_clear = has_clear || (is_emptied && palette.count < paint::MOST);
        palette.count = palette.count.saturating_add(usize::from(has_clear));
        self.begin(&palette, to)?;
        let is_usual = self.usual.as_ref() == Some(&palette);
        // How long it is shown, what is done after it, and what is clear.
        let marks = (if is_emptied { 2u8 } else { 1 }).wrapping_shl(2) | u8::from(has_clear);
        let [low, high] = shown.to_le_bytes();
        put(to, &[0x21, 0xF9, 4, marks, low, high, if has_clear { clear } else { 0 }, 0])?;
        let at = [place.left, place.top, place.wide, place.high];
        put(to, b",")?;
        for own in at {
            put(to, &u16::try_from(own).unwrap_or(0).to_le_bytes())?;
        }
        let bits = palette.bits();
        if is_usual {
            put(to, &[0])?;
        } else {
            put(to, &[0x80 | bits.saturating_sub(1)])?;
            palette.write(to)?;
        }
        lzw::write(&numbers, bits.max(2), to)
    }

    /// Writes the beginning, if it is not written yet: with the colours of the first picture.
    fn begin(&mut self, palette: &paint::Palette, to: &mut Vec<u8>) -> Result<(), Error> {
        if self.usual.is_some() {
            return Ok(());
        }
        put(to, b"GIF89a")?;
        put(to, &self.size.0.to_le_bytes())?;
        put(to, &self.size.1.to_le_bytes())?;
        // Colours of 8 bits; no colour behind the picture, and pixels that are as wide as high.
        put(to, &[0x80 | 0x70 | palette.bits().saturating_sub(1), 0, 0])?;
        palette.write(to)?;
        if let Some(again) = self.again {
            let [low, high] = again.to_le_bytes();
            put(to, b"\x21\xFF\x0BNETSCAPE2.0\x03\x01")?;
            put(to, &[low, high, 0])?;
        }
        self.usual = Some(*palette);
        Ok(())
    }
}

/// Puts bytes behind others.
pub(crate) fn put(to: &mut Vec<u8>, own: &[u8]) -> Result<(), Error> {
    reserve(to, own.len())?;
    to.extend_from_slice(own);
    Ok(())
}

/// Makes a GIF of one picture.
///
/// # Errors
///
/// If there are not as many samples as it says, or there is no such GIF, or no memory.
pub fn encode(own: &Picture<'_>, ways: Ways) -> Result<Vec<u8>, Error> {
    let mut writer = Writer::new(own.width, own.height, None, ways)?;
    let mut to = Vec::new();
    writer.picture(own, 0, &mut to)?;
    writer.finish(&mut to)?;
    Ok(to)
}
