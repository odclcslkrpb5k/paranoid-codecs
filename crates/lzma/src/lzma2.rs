//! LZMA2: LZMA in chunks, and others that are not packed.

use crate::model::{Ended, Model, Properties};
use crate::range::Range;
use crate::{Error, Meter, take};
use paranoid_window::Out;

/// What is wrong when a chunk is none.
const BAD: Error = Error::Damaged("a chunk of LZMA2");

/// Units for a chunk, however small.
const CHUNK_WORK: u64 = 200;
/// Units for each packed byte.
const PACKED_WORK: u64 = 2;

/// How far back copies may be from, by the byte that says it.
pub(crate) fn window(byte: u8) -> Option<u64> {
    match byte {
        40 => Some(u32::MAX.into()),
        0..40 => Some(u64::from(2 | (byte % 2)).wrapping_shl(u32::from(byte / 2).wrapping_add(11))),
        _ => None,
    }
}

/// Unpacks all chunks at the beginning of `data`, until the one that says it is the last; what comes after it.
pub(crate) fn unpack<'a>(
    mut data: &'a [u8],
    window: u64,
    out: &mut Out,
    meter: &mut Meter,
) -> Result<&'a [u8], Error> {
    let mut model: Option<Model> = None;
    // What was unpacked must be forgotten first, and what is known of chances told.
    let (mut is_begun, mut is_told) = (false, false);
    loop {
        let [how] = take(&mut data)?;
        meter.spend(1, CHUNK_WORK)?;
        if how == 0 {
            return Ok(data);
        }
        if how == 1 || how >= 0xE0 {
            out.begin_frame(window, None, 0);
            (is_begun, is_told) = (true, false);
        }
        if !is_begun {
            return Err(BAD);
        }
        let [a, b] = take(&mut data)?;
        let size = usize::from(u16::from_be_bytes([a, b]));
        if how < 0x80 {
            if how > 2 {
                return Err(BAD);
            }
            let (own, rest) = data.split_at_checked(size.wrapping_add(1)).ok_or(Error::CutShort)?;
            meter.spend(own.len(), PACKED_WORK)?;
            out.begin_block(own.len())?;
            out.push(own)?;
            data = rest;
            continue;
        }
        let size = usize::from(how % 32).wrapping_shl(16).wrapping_add(size).wrapping_add(1);
        let [a, b] = take(&mut data)?;
        let packed = usize::from(u16::from_be_bytes([a, b])).wrapping_add(1);
        let new = if how >= 0xC0 {
            let [byte] = take(&mut data)?;
            // (More bits than 4 would take much memory for each chunk.)
            Some(Properties::read(byte).filter(|new| new.of_literals() <= 4).ok_or(BAD)?)
        } else {
            None
        };
        match (&mut model, new) {
            (Some(model), Some(new)) => model.reset(new, meter)?,
            (None, Some(new)) => model = Some(Model::new(new, meter)?),
            (Some(model), None) if is_told => {
                if how >= 0xA0 {
                    model.reset(model.properties(), meter)?;
                }
            }
            _ => return Err(BAD),
        }
        is_told = true;
        let Some(model) = &mut model else { return Err(BAD) };
        let (own, rest) = data.split_at_checked(packed).ok_or(Error::CutShort)?;
        data = rest;
        meter.spend(own.len(), PACKED_WORK)?;
        let mut range = Range::new(own).ok_or(BAD)?;
        out.begin_block(size)?;
        let is_full = model.run(&mut range, out, meter)? == Ended::Full;
        if !is_full || !range.is_done() || range.rest() != Some(&[]) {
            return Err(BAD);
        }
    }
}
