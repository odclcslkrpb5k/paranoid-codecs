//! What a page's fields say of its pixels (TIFF 6.0), checked against each other and the limits.

use crate::ifd::{Fields, Order};
use crate::{Colour, Error, Limits};

/// How strips and tiles are compressed (TIFF 6.0, and its supplements 1 and 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compression {
    None,
    /// CCITT modified Huffman: Group 3 rows on whole bytes, without end-of-line codes.
    Huffman,
    /// CCITT Group 3, two-dimensional when so.
    Group3 {
        two_d: bool,
    },
    Group4,
    Lzw,
    Jpeg,
    Deflate,
    PackBits,
}

/// What the samples mean (`PhotometricInterpretation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Photometric {
    WhiteIsZero,
    BlackIsZero,
    Rgb,
    Palette,
    Cmyk,
    YCbCr,
}

/// A page's layout.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) order: Order,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Bits a sample: 1, 2, 4, 8 or 16.
    pub(crate) bits: u8,
    /// Samples a pixel, extra ones included.
    pub(crate) samples: u16,
    pub(crate) compression: Compression,
    pub(crate) photometric: Photometric,
    /// Which sample is alpha.
    pub(crate) alpha: Option<Alpha>,
    /// Each sample in strips or tiles of its own (`PlanarConfiguration` 2).
    pub(crate) planar: bool,
    /// Horizontal differencing (`Predictor` 2).
    pub(crate) differenced: bool,
    /// The bits of each byte are least significant first (`FillOrder` 2).
    pub(crate) reversed: bool,
    /// What it is cut into, and the size of one.
    pub(crate) chunks: Chunks,
    pub(crate) chunk_width: u32,
    pub(crate) chunk_height: u32,
    /// Pixels to a chroma sample, across and down.
    pub(crate) subsampling: (u32, u32),
}

/// What a page is cut into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chunks {
    /// As wide as the page; the last may have fewer rows.
    Strips,
    /// All one size: those at the edges reach past the page.
    Tiles,
}

/// An alpha sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Alpha {
    /// The colours are multiplied by it (`ExtraSamples` 1), to be divided out.
    pub(crate) associated: bool,
}

/// The first value of a field, or `default` without one.
fn first(field: Option<crate::ifd::Field<'_>>, default: u64) -> u64 {
    field.and_then(|f| f.get(0)).unwrap_or(default)
}

fn compression(fields: &Fields<'_>) -> Result<Compression, Error> {
    Ok(match first(fields.compression, 1) {
        1 => Compression::None,
        2 => Compression::Huffman,
        3 => Compression::Group3 { two_d: first(fields.t4_options, 0) & 1 == 1 },
        4 => Compression::Group4,
        5 => Compression::Lzw,
        6 => return Err(Error::Unsupported("old-style JPEG compression")),
        7 => Compression::Jpeg,
        // Adobe's number, and the one before it.
        8 | 32946 => Compression::Deflate,
        32773 => Compression::PackBits,
        _ => return Err(Error::Unsupported("a compression method")),
    })
}

fn photometric(fields: &Fields<'_>, samples: u16) -> Result<Photometric, Error> {
    // Required, and left out by some writers: libtiff then takes three samples or more for RGB.
    let missing = if samples >= 3 { 2 } else { 1 };
    Ok(match first(fields.photometric, missing) {
        0 => Photometric::WhiteIsZero,
        1 => Photometric::BlackIsZero,
        2 => Photometric::Rgb,
        3 => Photometric::Palette,
        5 if first(fields.ink_set, 1) == 1 => Photometric::Cmyk,
        5 => return Err(Error::Unsupported("inks other than CMYK")),
        6 => Photometric::YCbCr,
        8..=10 => return Err(Error::Unsupported("CIE Lab colour")),
        _ => return Err(Error::Unsupported("a colour interpretation")),
    })
}

impl Photometric {
    /// Colour samples a pixel.
    pub(crate) fn colours(self) -> u16 {
        match self {
            Self::WhiteIsZero | Self::BlackIsZero | Self::Palette => 1,
            Self::Rgb | Self::YCbCr => 3,
            Self::Cmyk => 4,
        }
    }
}

impl Layout {
    pub(crate) fn new(fields: &Fields<'_>, order: Order, limits: Limits) -> Result<Self, Error> {
        let side = |field, what| {
            u32::try_from(first(field, 0)).ok().filter(|&v| v > 0).ok_or(Error::Corrupt(what))
        };
        let width = side(fields.width, "no image width")?;
        let height = side(fields.length, "no image height")?;
        let check = |w: u32, h: u32| {
            let pixels = u64::from(w).saturating_mul(u64::from(h));
            if w.max(h) > limits.max_side || pixels > limits.max_pixels {
                return Err(Error::TooLarge { width: w, height: h });
            }
            Ok(())
        };
        check(width, height)?;
        let samples = u16::try_from(first(fields.samples, 1))
            .ok()
            .filter(|&n| n > 0)
            .ok_or(Error::Corrupt("no samples a pixel"))?;
        let compression = compression(fields)?;
        let photometric = photometric(fields, samples)?;
        if samples < photometric.colours() {
            return Err(Error::Corrupt("fewer samples than its colours"));
        }
        let bits = Self::bits(fields, compression, photometric, samples)?;
        let planar = first(fields.planar, 1) == 2 && samples > 1;
        let tiled = fields.tile_width.is_some() || fields.tile_offsets.is_some();
        let (chunk_width, chunk_height) = if tiled {
            let w = side(fields.tile_width, "no tile width")?;
            let h = side(fields.tile_length, "no tile height")?;
            check(w, h)?;
            (w, h)
        } else {
            // The default is one strip for the whole image: 2^32 - 1 rows.
            let rows = first(fields.rows_per_strip, u64::from(u32::MAX));
            // (Not `clamp`, which has a panic for a height of 0.)
            (width, u32::try_from(rows).unwrap_or(u32::MAX).min(height).max(1))
        };
        // Differencing is LZW's and deflate's alone, as libtiff has it.
        let predicts = matches!(compression, Compression::Lzw | Compression::Deflate);
        let differenced = match first(fields.predictor, 1) {
            _ if !predicts => false,
            2 if bits >= 8 => true,
            2 => return Err(Error::Unsupported("differencing below 8 bits a sample")),
            3 => return Err(Error::Unsupported("floating-point differencing")),
            _ => false,
        };
        Ok(Self {
            order,
            width,
            height,
            bits,
            samples,
            compression,
            photometric,
            alpha: Self::alpha(fields, photometric, samples),
            planar,
            differenced,
            reversed: first(fields.fill_order, 1) == 2,
            chunk_width,
            chunk_height,
            chunks: if tiled { Chunks::Tiles } else { Chunks::Strips },
            subsampling: Self::subsampling(fields, photometric, compression, planar)?,
        })
    }

    /// Bits a sample, one number for them all.
    fn bits(
        fields: &Fields<'_>,
        compression: Compression,
        photometric: Photometric,
        samples: u16,
    ) -> Result<u8, Error> {
        let bits = first(fields.bits, 1);
        let used = usize::from(samples).min(fields.bits.map_or(0, |f| f.len()));
        if (0..used).any(|i| fields.bits.and_then(|f| f.get(i)) != Some(bits)) {
            return Err(Error::Unsupported("samples of different depths"));
        }
        // 1 is unsigned integers; 4 is "undefined", read as those.
        if !matches!(first(fields.sample_format, 1), 1 | 4) {
            return Err(Error::Unsupported("signed or floating-point samples"));
        }
        let grey = photometric.colours() == 1;
        let fax = matches!(
            compression,
            Compression::Huffman | Compression::Group3 { .. } | Compression::Group4
        );
        match bits {
            1 if grey && samples == 1 => Ok(1),
            _ if fax => Err(Error::Corrupt("fax data of more than a bit a pixel")),
            8 => Ok(8),
            _ if compression == Compression::Jpeg => {
                Err(Error::Unsupported("JPEG samples of other than 8 bits"))
            }
            _ if photometric == Photometric::YCbCr => {
                Err(Error::Unsupported("YCbCr samples of other than 8 bits"))
            }
            2 if grey && samples == 1 => Ok(2),
            4 if grey && samples == 1 => Ok(4),
            16 => Ok(16),
            _ => Err(Error::Unsupported("a sample depth")),
        }
    }

    /// The alpha sample, if the first extra one is. `ExtraSamples` 1 and 2 say so; 0 says it is
    /// something else (a mask, a spot colour); and without the tag, a fourth sample beside RGB, or
    /// a second beside grey, is taken for alpha. (A fifth beside CMYK is more often a spot colour.)
    fn alpha(fields: &Fields<'_>, photometric: Photometric, samples: u16) -> Option<Alpha> {
        let one_more = samples > photometric.colours();
        if !one_more || photometric == Photometric::Palette {
            return None;
        }
        match fields.extra_samples.and_then(|f| f.get(0)) {
            Some(1) => Some(Alpha { associated: true }),
            Some(2) => Some(Alpha { associated: false }),
            None if photometric != Photometric::Cmyk => Some(Alpha { associated: false }),
            Some(_) | None => None,
        }
    }

    fn subsampling(
        fields: &Fields<'_>,
        photometric: Photometric,
        compression: Compression,
        planar: bool,
    ) -> Result<(u32, u32), Error> {
        // JPEG data says it for itself.
        if photometric != Photometric::YCbCr || compression == Compression::Jpeg {
            return Ok((1, 1));
        }
        let value = |i| fields.ycbcr_subsampling.map_or(Some(2), |f| f.get(i));
        let factors = match (value(0), value(1)) {
            (Some(h @ (1 | 2 | 4)), Some(v @ (1 | 2 | 4))) => (h, v),
            _ => return Err(Error::Corrupt("chroma subsampling other than 1, 2 or 4")),
        };
        let factors =
            (u32::try_from(factors.0).unwrap_or(1), u32::try_from(factors.1).unwrap_or(1));
        if planar && factors != (1, 1) {
            return Err(Error::Unsupported("subsampled chroma in planes of its own"));
        }
        Ok(factors)
    }

    pub(crate) fn colour(&self) -> Colour {
        match self.photometric {
            Photometric::WhiteIsZero | Photometric::BlackIsZero => Colour::Grey,
            Photometric::Rgb | Photometric::Palette | Photometric::YCbCr => Colour::Rgb,
            Photometric::Cmyk => Colour::Cmyk,
        }
    }

    /// Strips or tiles across.
    pub(crate) fn across(&self) -> u32 {
        self.width.div_ceil(self.chunk_width.max(1))
    }

    /// Strips or tiles down.
    pub(crate) fn down(&self) -> u32 {
        self.height.div_ceil(self.chunk_height.max(1))
    }

    /// The rows of the strip or tile that starts at row `y`, as stored.
    pub(crate) fn chunk_rows(&self, y: u32) -> u32 {
        if self.chunks == Chunks::Tiles {
            self.chunk_height
        } else {
            self.chunk_height.min(self.height.saturating_sub(y))
        }
    }

    /// That it is too large to be read here.
    pub(crate) fn too_large(&self) -> Error {
        Error::TooLarge { width: self.width, height: self.height }
    }

    /// Samples a pixel in one strip or tile.
    pub(crate) fn chunk_samples(&self) -> u16 {
        if self.planar { 1 } else { self.samples }
    }

    /// Bytes a row of a strip or tile, unpacked (of whole samples: not of subsampled `YCbCr`).
    pub(crate) fn row_bytes(&self) -> u64 {
        u64::from(self.chunk_width)
            .saturating_mul(u64::from(self.chunk_samples()))
            .saturating_mul(u64::from(self.bits))
            .div_ceil(8)
    }

    /// Bytes of a strip or tile of `rows` rows, unpacked.
    pub(crate) fn chunk_bytes(&self, rows: u32) -> u64 {
        let (h, v) = self.subsampling;
        if (h, v) == (1, 1) {
            return self.row_bytes().saturating_mul(u64::from(rows));
        }
        // Blocks of h × v lumas, then a Cb and a Cr (TIFF 6.0 §21).
        let blocks = u64::from(self.chunk_width.div_ceil(h.max(1)))
            .saturating_mul(u64::from(rows.div_ceil(v.max(1))));
        blocks.saturating_mul(u64::from(h).saturating_mul(u64::from(v)).saturating_add(2))
    }
}
