//! What images are kept in (RFC 9649, 2): chunks, each with a name and a length; and the alpha beside a
//! lossy image.

use crate::{Animation, Blend, Dispose, Error, Meter, long, lossless, lossy};

/// Units of work a pixel whose alpha is put in.
const ALPHA_WORK: u64 = 6;
/// Units of work a byte of the file: its chunks, of eight bytes at least, are walked up to three times, and what it
/// says of itself is copied.
const BYTE_WORK: u64 = 1;

/// A chunk: its name, what is in it, and whether that is all there.
type Chunk<'a> = ([u8; 4], &'a [u8], bool);

/// The first chunk of `data`, which goes on after it.
fn chunk<'a>(data: &mut &'a [u8]) -> Option<Chunk<'a>> {
    let (head, rest) = data.split_first_chunk::<8>()?;
    let [a, b, c, d, len @ ..] = *head;
    let len = long(u32::from_le_bytes(len));
    let (inside, whole) = rest.get(..len).map_or((rest, false), |inside| (inside, true));
    // (An odd length has a byte after it.)
    *data = rest.get(len.saturating_add(len & 1)..).unwrap_or_default();
    Some(([a, b, c, d], inside, whole))
}

fn three([a, b, c]: [u8; 3]) -> u32 {
    u32::from_le_bytes([a, b, c, 0])
}

/// One image's data.
#[derive(Clone, Copy)]
pub(crate) struct Piece<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) lossless: bool,
    /// Alpha for a lossy one.
    pub(crate) alpha: Option<&'a [u8]>,
    pub(crate) whole: bool,
}

/// A frame of an animation, still coded.
pub(crate) struct Found<'a> {
    pub(crate) at: (u32, u32),
    pub(crate) size: (u32, u32),
    pub(crate) duration: u32,
    pub(crate) dispose: Dispose,
    pub(crate) blend: Blend,
    pub(crate) piece: Piece<'a>,
}

/// A file taken apart.
pub(crate) struct File<'a> {
    pub(crate) size: (u32, u32),
    pub(crate) alpha: bool,
    pub(crate) icc: Option<&'a [u8]>,
    pub(crate) exif: Option<&'a [u8]>,
    pub(crate) xmp: Option<&'a [u8]>,
    pub(crate) animation: Option<Animation>,
    /// The image of one that is no animation.
    pub(crate) first: Piece<'a>,
    /// All chunks.
    pub(crate) rest: &'a [u8],
    /// Where they end in the file.
    pub(crate) end: usize,
}

/// A lossless image's own size, and whether it says it has alpha.
fn lossless_size(data: &[u8]) -> Result<((u32, u32), bool), Error> {
    let [mark, a, b, c, d] = *data.first_chunk::<5>().ok_or(Error::Truncated)?;
    let bits = u32::from_le_bytes([a, b, c, d]);
    if mark != 0x2F || bits.wrapping_shr(29) != 0 {
        return Err(Error::Corrupt("no lossless image where one should be"));
    }
    let side = |v: u32| (v & 0x3FFF).wrapping_add(1);
    Ok(((side(bits), side(bits.wrapping_shr(14))), bits & 1 << 28 != 0))
}

impl<'a> Piece<'a> {
    /// The image among these chunks, with the alpha before it.
    fn find(chunks: &'a [u8]) -> Option<Self> {
        let mut rest = chunks;
        let mut alpha = None;
        while let Some((name, inside, whole)) = chunk(&mut rest) {
            match &name {
                b"ALPH" => alpha = alpha.or(Some(inside)),
                b"VP8 " => return Some(Self { data: inside, lossless: false, alpha, whole }),
                b"VP8L" => return Some(Self { data: inside, lossless: true, alpha: None, whole }),
                _ => {}
            }
        }
        None
    }

    fn size(&self) -> Result<((u32, u32), bool), Error> {
        if self.lossless {
            return lossless_size(self.data);
        }
        Ok((lossy::size(self.data)?.0, self.alpha.is_some()))
    }
}

impl<'a> File<'a> {
    pub(crate) fn read(data: &'a [u8], meter: &mut Meter) -> Result<Self, Error> {
        let (head, chunks) = data.split_first_chunk::<12>().ok_or(Error::Truncated)?;
        let [r, i, f, f2, len0, len1, len2, len3, name @ ..] = *head;
        if &[r, i, f, f2] != b"RIFF" || &name != b"WEBP" {
            return Err(Error::Corrupt("it does not begin as a WebP does"));
        }
        // (What is past the length it says is not of it; one that is too long is let be.)
        let len = long(u32::from_le_bytes([len0, len1, len2, len3])).saturating_sub(4);
        let chunks = chunks.get(..len).unwrap_or(chunks);
        meter.each(chunks.len(), BYTE_WORK)?;
        let mut rest = chunks;
        let (name, inside, _) = chunk(&mut rest).ok_or(Error::Truncated)?;
        let nothing = Piece { data: &[], lossless: false, alpha: None, whole: false };
        let mut file = Self {
            size: (0, 0),
            alpha: false,
            icc: None,
            exif: None,
            xmp: None,
            animation: None,
            first: nothing,
            rest: chunks,
            end: chunks.len().saturating_add(head.len()),
        };
        if &name != b"VP8X" {
            file.first = Piece::find(chunks).ok_or(Error::Truncated)?;
            (file.size, file.alpha) = file.first.size()?;
            return Ok(file);
        }
        let head = inside.first_chunk::<10>().ok_or(Error::Truncated)?;
        let [flags, _, _, _, w0, w1, w2, h0, h1, h2] = *head;
        file.size = (three([w0, w1, w2]).wrapping_add(1), three([h0, h1, h2]).wrapping_add(1));
        file.rest = rest;
        file.alpha = flags & 0x10 != 0;
        let mut animation = None;
        let mut frames = 0u32;
        let mut chunks = rest;
        while let Some((name, inside, _)) = chunk(&mut chunks) {
            let slot = match &name {
                b"ICCP" => &mut file.icc,
                b"EXIF" => &mut file.exif,
                b"XMP " => &mut file.xmp,
                b"ANIM" => {
                    if let Some(&[b, g, r, a, p0, p1]) = inside.first_chunk::<6>() {
                        let plays = u16::from_le_bytes([p0, p1]);
                        animation = Some((plays, [r, g, b, a]));
                    }
                    continue;
                }
                b"ANMF" => {
                    frames = frames.saturating_add(1);
                    continue;
                }
                _ => continue,
            };
            *slot = slot.or(Some(inside));
        }
        if flags & 2 != 0 {
            let (plays, background) = animation.unwrap_or((0, [255; 4]));
            file.animation = Some(Animation { frames, plays, background });
            return Ok(file);
        }
        file.first = Piece::find(rest).ok_or(Error::Truncated)?;
        let (own, alpha) = file.first.size()?;
        if own != file.size {
            return Err(Error::Corrupt("the picture is not of the size the file says"));
        }
        file.alpha |= alpha;
        Ok(file)
    }

    pub(crate) fn frames(&self) -> Pieces<'a> {
        Pieces { rest: self.rest, size: self.size }
    }
}

/// The frames of an animation, one after the other.
pub(crate) struct Pieces<'a> {
    pub(crate) rest: &'a [u8],
    pub(crate) size: (u32, u32),
}

impl<'a> Iterator for Pieces<'a> {
    type Item = Found<'a>;

    /// The next that is one and lies within the whole.
    fn next(&mut self) -> Option<Found<'a>> {
        while let Some((name, inside, whole)) = chunk(&mut self.rest) {
            if &name != b"ANMF" {
                continue;
            }
            let Some((head, inside)) = inside.split_first_chunk::<16>() else { continue };
            let [x0, x1, x2, y0, y1, y2, w0, w1, w2, h0, h1, h2, d0, d1, d2, how] = *head;
            let at = (three([x0, x1, x2]).wrapping_mul(2), three([y0, y1, y2]).wrapping_mul(2));
            let size = (three([w0, w1, w2]).wrapping_add(1), three([h0, h1, h2]).wrapping_add(1));
            let within = at.0.saturating_add(size.0) <= self.size.0
                && at.1.saturating_add(size.1) <= self.size.1;
            let Some(mut piece) = Piece::find(inside).filter(|_| within) else { continue };
            piece.whole &= whole;
            if piece.size().ok().map(|own| own.0) != Some(size) {
                continue;
            }
            return Some(Found {
                at,
                size,
                duration: three([d0, d1, d2]),
                dispose: if how & 1 == 0 { Dispose::Keep } else { Dispose::Background },
                blend: if how & 2 == 0 { Blend::Over } else { Blend::Source },
                piece,
            });
        }
        None
    }
}

/// Puts the alpha a chunk has into pixels of four bytes, as many whole rows as are there; whether that was all.
pub(crate) fn see_through(
    chunk: &[u8],
    (width, height): (usize, usize),
    samples: &mut [u8],
    meter: &mut Meter,
) -> Result<bool, Error> {
    let count = width.saturating_mul(height);
    meter.each(count, ALPHA_WORK)?;
    let Some((&how, data)) = chunk.split_first() else { return Ok(false) };
    let line = width.saturating_mul(4).max(1);
    let rows = match how & 3 {
        0 => {
            let rows = data.len().checked_div(width).unwrap_or(0);
            let own = data.iter().take(rows.saturating_mul(width));
            for (pixel, &alpha) in samples.as_chunks_mut::<4>().0.iter_mut().zip(own) {
                pixel[3] = alpha;
            }
            rows
        }
        1 => {
            let decoded = match lossless::decode(data, (width, height), meter) {
                Ok(decoded) => decoded,
                Err(error @ (Error::WorkLimit | Error::OutOfMemory)) => return Err(error),
                // (Without its alpha a picture is still one.)
                Err(_) => return Ok(false),
            };
            let pixels = samples.as_chunks_mut::<4>().0.iter_mut();
            let own = decoded.pixels.iter().take(decoded.rows.saturating_mul(width));
            for (pixel, alpha) in pixels.zip(own) {
                pixel[3] = alpha.to_le_bytes()[1];
            }
            decoded.rows
        }
        _ => return Ok(false),
    };
    // Each may be what it is more than a guess by those before.
    let kind = how.wrapping_shr(2) & 3;
    if kind == 0 {
        return Ok(rows >= height);
    }
    let mut before: Option<&mut [u8]> = None;
    // (Rows that are not there stay opaque.)
    for row in samples.chunks_mut(line).take(rows) {
        let above = before.as_deref().map(|row| row.as_chunks::<4>().0).unwrap_or_default();
        let own = row.as_chunks_mut::<4>().0;
        let mut left = above.first().map_or(0, |pixel| pixel[3]);
        let mut corner = left;
        let mut above_of = above.iter().map(|pixel| pixel[3]);
        for pixel in own {
            let top = above_of.next();
            let guess = match (kind, top) {
                (2, Some(top)) => top,
                (3, Some(top)) => {
                    let slope = i16::from(left).wrapping_add(i16::from(top));
                    let slope = slope.wrapping_sub(i16::from(corner));
                    u8::try_from(slope.max(0)).unwrap_or(u8::MAX)
                }
                _ => left,
            };
            corner = top.unwrap_or(0);
            pixel[3] = pixel[3].wrapping_add(guess);
            left = pixel[3];
        }
        before = Some(row);
    }
    Ok(rows >= height)
}
