//! All that is not the picture itself (T.81, annex B).

use crate::codes::Codes;
use crate::planes::Part;
use crate::scans::Scan;
use crate::turn::Table;
use crate::{Error, Facts, reserve};

/// Writes a piece with its name, and how long it is.
fn piece(name: u8, own: &[&[u8]], to: &mut Vec<u8>) -> Result<(), Error> {
    let size = own.iter().fold(2usize, |sum, own| sum.saturating_add(own.len()));
    let long = u16::try_from(size).map_err(|_e| Error::BadFacts)?;
    reserve(to, size.saturating_add(2))?;
    to.extend_from_slice(&[0xFF, name]);
    to.extend_from_slice(&long.to_be_bytes());
    for own in own {
        to.extend_from_slice(own);
    }
    Ok(())
}

/// Writes the beginning, and what is told of the picture.
pub(crate) fn facts(own: &Facts<'_>, to: &mut Vec<u8>) -> Result<(), Error> {
    /// Bytes of a profile in each piece: what fits in with what is before it.
    const PROFILE: usize = 65_519;
    reserve(to, 2)?;
    to.extend_from_slice(&[0xFF, 0xD8]);
    // JFIF 1.1: no unit, or inches.
    let (x, y) = own.density.unwrap_or((1, 1));
    if x == 0 || y == 0 {
        return Err(Error::BadFacts);
    }
    let unit = [u8::from(own.density.is_some())];
    let [x, y] = [x, y].map(u16::to_be_bytes);
    piece(0xE0, &[b"JFIF\0\x01\x01", &unit, &x, &y, &[0, 0]], to)?;
    if let Some(own) = own.exif {
        piece(0xE1, &[b"Exif\0\0", own], to)?;
    }
    if let Some(own) = own.xmp {
        piece(0xE1, &[b"http://ns.adobe.com/xap/1.0/\0", own.as_bytes()], to)?;
    }
    if let Some(own) = own.icc {
        let count = u8::try_from(own.len().div_ceil(PROFILE)).map_err(|_e| Error::BadFacts)?;
        for (at, own) in (1u8..=count).zip(own.chunks(PROFILE)) {
            piece(0xE2, &[b"ICC_PROFILE\0", &[at, count], own], to)?;
        }
    }
    Ok(())
}

/// Writes what is there for whoever reads it.
pub(crate) fn comment(own: &[u8], to: &mut Vec<u8>) -> Result<(), Error> {
    piece(0xFE, &[own], to)
}

/// Writes how rough waves are, how large the picture is, and what its parts are.
pub(crate) fn frame(
    (width, height): (u16, u16),
    parts: &[Part],
    tables: &[Table; 2],
    is_progressive: bool,
    to: &mut Vec<u8>,
) -> Result<(), Error> {
    for (at, table) in (0u8..).zip(tables).take(parts.len().min(2)) {
        piece(0xDB, &[&[at], &table.said], to)?;
    }
    let mut all = [[0u8; 3]; 3];
    for ((to, part), at) in all.iter_mut().zip(parts).zip(1u8..) {
        let small = |own: usize| u8::try_from(own).unwrap_or(1);
        let size = small(part.across).wrapping_shl(4) | small(part.down);
        *to = [at, size, u8::from(at > 1)];
    }
    let [count, ..] = parts.len().to_le_bytes();
    let all = all.get(..parts.len()).unwrap_or_default().as_flattened();
    let name = if is_progressive { 0xC2 } else { 0xC0 };
    piece(name, &[&[8], &height.to_be_bytes(), &width.to_be_bytes(), &[count], all], to)
}

/// Writes the codes of a pass, and what it is.
pub(crate) fn scan(
    own: &Scan,
    parts: usize,
    codes: &[Codes],
    to: &mut Vec<u8>,
) -> Result<(), Error> {
    // The first two are for the first number of each block, the others for the rest.
    for (codes, name) in codes.iter().zip([0x00u8, 0x01, 0x10, 0x11]) {
        if codes.count() > 0 {
            let mut all = Vec::new();
            codes.say(&mut all)?;
            piece(0xC4, &[&[name], &all], to)?;
        }
    }
    let mut all = [[0u8; 2]; 3];
    let mut count = 0usize;
    for at in (0..parts).filter(|at| own.part.is_none_or(|own| own == *at)) {
        if let Some(to) = all.get_mut(count) {
            let number = u8::try_from(at).unwrap_or(0).saturating_add(1);
            *to = [number, if at > 0 { 0x11 } else { 0 }];
            count = count.saturating_add(1);
        }
    }
    let small = |own: usize| u8::try_from(own).unwrap_or(0);
    let less = u8::try_from(own.before.wrapping_shl(4) | own.less).unwrap_or(0);
    let which = all.get(..count).unwrap_or_default().as_flattened();
    piece(0xDA, &[&[small(count)], which, &[small(own.from), small(own.to), less]], to)
}

/// Writes the end.
pub(crate) fn end(to: &mut Vec<u8>) -> Result<(), Error> {
    reserve(to, 2)?;
    to.extend_from_slice(&[0xFF, 0xD9]);
    Ok(())
}
