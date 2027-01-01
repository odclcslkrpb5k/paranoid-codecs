//! The pieces of a file, and those before the pixels.

use crate::{Error, Facts, Form, LARGEST, Pixels, reserve};
use paranoid_deflate::{Effort, Zlib};
use paranoid_inflate::crc32;

/// What every PNG begins with.
const BEGIN: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

/// A piece of a file that is being written: how long it is, its name, what is in it, and a sum.
pub(crate) struct Chunk<'a> {
    to: &'a mut Vec<u8>,
    /// Where it begins.
    from: usize,
}

impl<'a> Chunk<'a> {
    /// (So many bytes are expected.)
    pub(crate) fn new(name: [u8; 4], to: &'a mut Vec<u8>, size: usize) -> Result<Self, Error> {
        reserve(to, size.saturating_add(12))?;
        let from = to.len();
        to.extend_from_slice(&[0; 4]);
        to.extend_from_slice(&name);
        Ok(Self { to, from })
    }

    pub(crate) fn put(self, own: &[u8]) -> Result<Self, Error> {
        reserve(self.to, own.len())?;
        self.to.extend_from_slice(own);
        Ok(self)
    }

    /// Numbers of 32 bits.
    fn numbers(self, own: &[u32]) -> Result<Self, Error> {
        own.iter().try_fold(self, |to, own| to.put(&own.to_be_bytes()))
    }

    /// Makes what comes smaller.
    fn small(self, own: &[u8]) -> Result<Self, Error> {
        let mut zlib = Zlib::new(Effort::Small)?;
        zlib.push(own, self.to)?;
        zlib.finish(self.to)?;
        Ok(self)
    }

    /// Says how long it is, and adds the sum.
    pub(crate) fn end(self) -> Result<(), Error> {
        let own = self.to.get_mut(self.from..).and_then(|own| own.split_first_chunk_mut::<4>());
        let (to, own) = own.ok_or(Error::BadFacts)?;
        let size = own.len().checked_sub(4).and_then(|own| u32::try_from(own).ok());
        *to = size.filter(|own| *own <= LARGEST).ok_or(Error::BadFacts)?.to_be_bytes();
        let sum = crc32(&[own]);
        reserve(self.to, 4)?;
        self.to.extend_from_slice(&sum.to_be_bytes());
        Ok(())
    }
}

/// Writes all that is before the pixels.
pub(crate) fn head(form: &Form<'_>, facts: &Facts<'_>, to: &mut Vec<u8>) -> Result<(), Error> {
    reserve(to, BEGIN.len())?;
    to.extend_from_slice(&BEGIN);
    let rest = [form.depth, form.pixels.number(), 0, 0, 0];
    Chunk::new(*b"IHDR", to, 13)?.numbers(&[form.width, form.height])?.put(&rest)?.end()?;
    colours(facts, to)?;
    if let Pixels::Palette(own) = form.pixels {
        let chunk = Chunk::new(*b"PLTE", to, own.len().saturating_mul(3))?;
        own.iter().try_fold(chunk, |to, [r, g, b, _]| to.put(&[*r, *g, *b]))?.end()?;
        // (Those at the end that are opaque need not be told.)
        let opaque = own
            .iter()
            .rev()
            .take_while(|own| own[3] == 255)
            .fold(0usize, |count, _| count.saturating_add(1));
        let clear = own.len().saturating_sub(opaque);
        if clear > 0 {
            let chunk = Chunk::new(*b"tRNS", to, clear)?;
            own.iter().take(clear).try_fold(chunk, |to, own| to.put(&own[3..]))?.end()?;
        }
    }
    if let Some((x, y, is_metre)) = facts.density {
        if x == 0 || y == 0 || x.max(y) > LARGEST {
            return Err(Error::BadFacts);
        }
        Chunk::new(*b"pHYs", to, 9)?.numbers(&[x, y])?.put(&[is_metre.into()])?.end()?;
    }
    if let Some(own) = facts.exif {
        Chunk::new(*b"eXIf", to, own.len())?.put(own)?.end()?;
    }
    if let Some(own) = facts.xmp {
        // Its name; that it is as it is, and no language. (Programs look for it in the file as it is.)
        let chunk = Chunk::new(*b"iTXt", to, own.len())?.put(b"XML:com.adobe.xmp\0\0\0\0\0")?;
        chunk.put(own.as_bytes())?.end()?;
    }
    Ok(())
}

/// Writes what the colours are. (Which of them counts if there are several is told by the standard: the first of these.)
fn colours(facts: &Facts<'_>, to: &mut Vec<u8>) -> Result<(), Error> {
    if let Some(own) = facts.cicp {
        // (PNG has no other pixels than these.)
        if own[2] != 0 || own[3] > 1 {
            return Err(Error::BadFacts);
        }
        Chunk::new(*b"cICP", to, 4)?.put(&own)?.end()?;
    }
    if let Some(own) = facts.icc {
        // (It needs a name, and a way of being made smaller, of which there is one.)
        Chunk::new(*b"iCCP", to, own.len())?.put(b"ICC\0\0")?.small(own)?.end()?;
    } else if let Some(own) = facts.srgb {
        if own > 3 {
            return Err(Error::BadFacts);
        }
        Chunk::new(*b"sRGB", to, 1)?.put(&[own])?.end()?;
    }
    if let Some(own) = facts.mastering {
        let chunk = Chunk::new(*b"mDCV", to, 24)?;
        let chunk = own.colours.iter().try_fold(chunk, |to, own| to.put(&own.to_be_bytes()))?;
        chunk.numbers(&[own.brightest, own.darkest])?.end()?;
    }
    if let Some(own) = facts.light {
        Chunk::new(*b"cLLI", to, 8)?.numbers(&own)?.end()?;
    }
    if let Some(own) = facts.gamma {
        Chunk::new(*b"gAMA", to, 4)?.numbers(&[own])?.end()?;
    }
    if let Some(own) = facts.chromaticities {
        Chunk::new(*b"cHRM", to, 32)?.numbers(&own)?.end()?;
    }
    Ok(())
}
