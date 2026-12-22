//! One strip or tile, from the bytes in the file to its samples: decompressed, and its differencing
//! undone.

use crate::layout::{Compression, Layout, Photometric};
use crate::{Error, Limits, Meter, joined};
use paranoid_ccitt::{Coding, Params};
use paranoid_jpeg::{Scale, Transform};
use std::borrow::Cow;

/// Units of work a strip or tile, however small: its decoder set up (LZW's table is the dearest).
const CHUNK_WORK: u64 = 4096;
/// Units of work a byte read.
const INPUT_WORK: u64 = 4;
/// Units of work a byte unpacked, its differencing included.
const OUTPUT_WORK: u64 = 2;

/// A strip or tile unpacked.
pub(crate) struct Unpacked<'a> {
    /// Its samples as the layout has them; for JPEG, 8 bits each, colours converted to RGB. The
    /// file's own bytes when they need nothing done.
    pub(crate) data: Cow<'a, [u8]>,
    /// Bytes of a row.
    pub(crate) stride: usize,
    /// Nothing was missing or damaged.
    pub(crate) whole: bool,
}

/// Unpacks `packed`, a strip or tile of `rows` rows.
///
/// # Errors
/// [`Error::WorkLimit`] and [`Error::OutOfMemory`]; damage only makes it come back short.
pub(crate) fn chunk<'a>(
    packed: &'a [u8],
    tables: &[u8],
    layout: &Layout,
    rows: u32,
    limits: Limits,
    meter: &mut Meter,
) -> Result<Unpacked<'a>, Error> {
    let expected = layout.chunk_bytes(rows);
    let read = u64::try_from(packed.len()).unwrap_or(u64::MAX);
    meter.spend(
        CHUNK_WORK
            .saturating_add(read.saturating_mul(INPUT_WORK))
            .saturating_add(expected.saturating_mul(OUTPUT_WORK)),
    )?;
    let expected = usize::try_from(expected).map_err(|_e| Error::OutOfMemory)?;
    let stride = usize::try_from(layout.row_bytes()).map_err(|_e| Error::OutOfMemory)?;
    // The fax and JPEG decoders see to the order of the bits themselves: for JPEG there is one.
    let own_order = matches!(
        layout.compression,
        Compression::Huffman | Compression::Group3 { .. } | Compression::Group4 | Compression::Jpeg
    );
    // (Differencing is LZW's and deflate's alone: Layout::new.)
    if layout.compression == Compression::None && !layout.reversed {
        let data = Cow::Borrowed(packed.get(..expected).unwrap_or(packed));
        let whole = data.len() >= expected;
        return Ok(Unpacked { data, stride, whole });
    }
    let mut turned = Vec::new();
    let packed = if layout.reversed && !own_order {
        turned = joined(&[packed])?;
        for byte in &mut turned {
            *byte = byte.reverse_bits();
        }
        turned.as_slice()
    } else {
        packed
    };
    let mut sound = true;
    let mut data = match layout.compression {
        Compression::None => joined(&[packed.get(..expected).unwrap_or(packed)])?,
        Compression::PackBits => pack_bits(packed, expected)?,
        Compression::Lzw => lzw(packed, expected)?,
        Compression::Deflate => {
            // Some writers give the last strip all its rows, though the page has fewer.
            let surplus = rows < layout.chunk_height;
            let (data, checked) = deflate(packed, expected, surplus, meter)?;
            sound = checked;
            data
        }
        Compression::Huffman | Compression::Group3 { .. } | Compression::Group4 => {
            return fax(packed, layout, rows, stride, limits, meter);
        }
        Compression::Jpeg => return jpeg(packed, tables, layout, rows, limits, meter),
    };
    drop(turned);
    if layout.differenced {
        undo_differences(&mut data, stride, layout);
    }
    let whole = sound && data.len() >= expected;
    Ok(Unpacked { data: data.into(), stride, whole })
}

/// `PackBits` (TIFF 6.0 §9): a count, then that many bytes and one more as they are, or one byte
/// that many times and once more. At most `limit` bytes of it.
fn pack_bits(packed: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(limit).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = packed;
    while let Some((&count, after)) = rest.split_first() {
        let room = limit.saturating_sub(out.len());
        if room == 0 {
            break;
        }
        rest = after;
        // As a signed byte: 0 to 127 literal, -1 to -127 a run, -128 nothing.
        match count {
            0..=127 => {
                let n = usize::from(count).saturating_add(1);
                let bytes = rest.get(..n).unwrap_or(rest);
                out.extend_from_slice(bytes.get(..room).unwrap_or(bytes));
                rest = rest.get(n..).unwrap_or_default();
            }
            128 => {}
            129..=255 => {
                let Some((&byte, after)) = rest.split_first() else { break };
                rest = after;
                let n = 257usize.saturating_sub(usize::from(count)).min(room);
                out.resize(out.len().saturating_add(n), byte);
            }
        }
    }
    Ok(out)
}

/// LZW: TIFF 6.0's, or the one before it, whose codes are packed least significant bit first. Both
/// begin with a clear code (256, 9 bits), which tells them apart, as libtiff does.
fn lzw(packed: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let old = matches!(packed, [0, second, ..] if second & 1 == 1);
    let variant = paranoid_lzw::Variant { msb_first: !old, literal_bits: 8, early_change: true };
    let decoded = paranoid_lzw::decode(packed, variant, limit);
    if decoded.problem == Some(paranoid_lzw::Error::AllocationFailed) {
        return Err(Error::OutOfMemory);
    }
    Ok(decoded.data)
}

/// Deflate in a zlib stream: its bytes, and whether it ended as it should, its checksum included.
/// More data than there is room for is damage, unless `surplus`.
fn deflate(
    packed: &[u8],
    limit: usize,
    surplus: bool,
    meter: &mut Meter,
) -> Result<(Vec<u8>, bool), Error> {
    let options = paranoid_inflate::Options {
        limit,
        max_work: meter.left(),
        reserve: limit,
        // TIFF has no checksum of its own, so this one is all that tells of damage.
        verify: true,
        accept_raw: false,
    };
    let mut blocks = 0;
    let decoded = paranoid_inflate::zlib_with(packed, options, &mut blocks);
    meter.spend(blocks)?;
    match decoded.problem {
        Some(paranoid_inflate::Error::AllocationFailed) => Err(Error::OutOfMemory),
        Some(paranoid_inflate::Error::OutputLimit { .. }) => Ok((decoded.data, surplus)),
        problem => Ok((decoded.data, problem.is_none())),
    }
}

fn fax(
    packed: &[u8],
    layout: &Layout,
    rows: u32,
    stride: usize,
    limits: Limits,
    meter: &mut Meter,
) -> Result<Unpacked<'static>, Error> {
    let coding = if layout.compression == Compression::Group4 {
        Coding::Group4
    } else if layout.compression == (Compression::Group3 { two_d: true }) {
        Coding::Group3TwoD
    } else {
        Coding::Group3
    };
    let params = Params {
        coding,
        columns: layout.chunk_width,
        rows: Some(rows),
        byte_align: layout.compression == Compression::Huffman,
        lsb_first: layout.reversed,
    };
    let limits = paranoid_ccitt::Limits {
        max_side: limits.max_side,
        max_pixels: limits.max_pixels,
        max_work: meter.left(),
    };
    let mut work = 0;
    let result = paranoid_ccitt::decode_metered(packed, params, limits, &mut work);
    meter.spend(work)?;
    match result {
        Ok(image) => {
            let decoded = usize::try_from(image.rows).unwrap_or(0).saturating_mul(image.stride);
            let mut data = image.data;
            data.truncate(decoded);
            Ok(Unpacked { data: data.into(), stride, whole: image.complete && image.rows == rows })
        }
        Err(paranoid_ccitt::Error::WorkLimit) => Err(Error::WorkLimit),
        Err(paranoid_ccitt::Error::OutOfMemory) => Err(Error::OutOfMemory),
        Err(paranoid_ccitt::Error::Corrupt | paranoid_ccitt::Error::TooLarge { .. }) => {
            Ok(Unpacked { data: Cow::Borrowed(&[]), stride, whole: false })
        }
    }
}

/// JPEG (supplement 2): each strip or tile a JPEG of its own, its tables perhaps in the page's
/// `JPEGTables` field, a JPEG of nothing but tables.
fn jpeg(
    packed: &[u8],
    tables: &[u8],
    layout: &Layout,
    rows: u32,
    limits: Limits,
    meter: &mut Meter,
) -> Result<Unpacked<'static>, Error> {
    let samples = usize::from(layout.chunk_samples());
    let stride = usize::try_from(layout.chunk_width).unwrap_or(usize::MAX).saturating_mul(samples);
    let nothing = Unpacked { data: Cow::Borrowed(&[]), stride, whole: false };
    // The tables, without their end marker, then the image, without its start marker.
    let both;
    let stream = match (tables.strip_suffix(&[0xFF, 0xD9]), packed.strip_prefix(&[0xFF, 0xD8])) {
        (Some(tables), Some(image)) => {
            both = joined(&[tables, image])?;
            both.as_slice()
        }
        _ => packed,
    };
    // What the colours are is the page's to say, not the JPEG's own markers'.
    let transform = if layout.photometric == Photometric::YCbCr && !layout.planar {
        Transform::Force
    } else {
        Transform::None
    };
    let limits = paranoid_jpeg::Limits {
        max_side: limits.max_side,
        max_pixels: limits.max_pixels,
        max_work: meter.left(),
    };
    let mut work = 0;
    let result =
        paranoid_jpeg::decode_metered(stream, Scale::Full, transform, false, limits, &mut work);
    meter.spend(work)?;
    let image = match result {
        Ok(image) => image,
        Err(paranoid_jpeg::Error::WorkLimit) => return Err(Error::WorkLimit),
        Err(paranoid_jpeg::Error::OutOfMemory) => return Err(Error::OutOfMemory),
        Err(_) => return Ok(nothing),
    };
    let size = image.raster.size();
    if image.raster.channels().count() != samples || size.width() != layout.chunk_width {
        return Ok(nothing);
    }
    let whole = image.complete && size.height() >= rows;
    Ok(Unpacked { data: image.raster.into_samples().into(), stride, whole })
}

/// Undoes horizontal differencing (TIFF 6.0 §14): each sample was stored less the one before it of
/// the same kind, in its row. A row cut short is undone as far as it goes.
fn undo_differences(data: &mut [u8], stride: usize, layout: &Layout) {
    let samples = usize::from(layout.chunk_samples());
    for row in data.chunks_mut(stride.max(1)) {
        if layout.bits == 16 {
            let order = layout.order;
            let row = row.as_chunks_mut::<2>().0;
            for i in samples..row.len() {
                let before = row.get(i.wrapping_sub(samples)).copied().unwrap_or_default();
                if let Some(value) = row.get_mut(i) {
                    *value = order.bytes(order.u16(*value).wrapping_add(order.u16(before)));
                }
            }
        } else {
            match samples {
                1 => add_left::<1>(row),
                3 => add_left::<3>(row),
                4 => add_left::<4>(row),
                _ => {
                    for i in samples..row.len() {
                        let before = row.get(i.wrapping_sub(samples)).copied().unwrap_or(0);
                        if let Some(value) = row.get_mut(i) {
                            *value = value.wrapping_add(before);
                        }
                    }
                }
            }
        }
    }
}

/// Adds to each pixel of `N` bytes the one before it.
fn add_left<const N: usize>(row: &mut [u8]) {
    let mut left = [0u8; N];
    let (pixels, rest) = row.as_chunks_mut::<N>();
    for pixel in pixels {
        for (value, before) in pixel.iter_mut().zip(left) {
            *value = value.wrapping_add(before);
        }
        left = *pixel;
    }
    for (value, before) in rest.iter_mut().zip(left) {
        *value = value.wrapping_add(before);
    }
}
