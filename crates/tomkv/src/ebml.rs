//! Elements: a name, how long it is, and what is in it (RFC 8794).

use crate::{Error, reserve};

/// The most bytes of a name and a length together.
pub(crate) const HEAD: usize = 12;
/// What stands for a length that is not known (yet), in eight bytes: all that are in the file belong to it.
pub(crate) const UNKNOWN: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
/// The name of an element that only fills up.
const VOID: u32 = 0xEC;

/// Writes a name: its first byte says how long it is, so that only noughts before it are left out.
fn name(own: u32, to: &mut Vec<u8>) {
    let bytes = own.to_be_bytes();
    let from = bytes.iter().position(|own| *own > 0).unwrap_or(0);
    to.extend_from_slice(bytes.get(from..).unwrap_or_default());
}

/// A length in eight bytes.
pub(crate) fn long(own: u64) -> [u8; 8] {
    let mut all = own.to_be_bytes();
    all[0] = 0x01;
    all
}

/// Writes a length in as few bytes as it takes: seven bits of each are of it. (All ones would be a length that is not known.)
fn length(own: u64, to: &mut Vec<u8>) {
    for count in 1u32..8 {
        let end = 1u64.wrapping_shl(count.wrapping_mul(7));
        if own < end.wrapping_sub(1) {
            let all = (own | end).to_be_bytes();
            let from = usize::try_from(8u32.wrapping_sub(count)).unwrap_or(0);
            to.extend_from_slice(all.get(from..).unwrap_or_default());
            return;
        }
    }
    to.extend_from_slice(&long(own));
}

/// Writes the name and the length of an element, and makes room for what is in it.
pub(crate) fn head(id: u32, count: usize, to: &mut Vec<u8>) -> Result<(), Error> {
    reserve(to, count.saturating_add(HEAD))?;
    name(id, to);
    length(u64::try_from(count).unwrap_or(u64::MAX), to);
    Ok(())
}

pub(crate) fn bytes(id: u32, own: &[u8], to: &mut Vec<u8>) -> Result<(), Error> {
    head(id, own.len(), to)?;
    to.extend_from_slice(own);
    Ok(())
}

/// A number that is not below 0, in as few bytes as it takes.
pub(crate) fn number(id: u32, own: u64, to: &mut Vec<u8>) -> Result<(), Error> {
    let all = own.to_be_bytes();
    let from = all.iter().position(|own| *own > 0).unwrap_or(7);
    bytes(id, all.get(from..).unwrap_or_default(), to)
}

/// One in eight bytes, which can be written over by any other.
pub(crate) fn place(id: u32, own: u64, to: &mut Vec<u8>) -> Result<(), Error> {
    bytes(id, &own.to_be_bytes(), to)
}

pub(crate) fn float(id: u32, own: f64, to: &mut Vec<u8>) -> Result<(), Error> {
    bytes(id, &own.to_be_bytes(), to)
}

/// Fills up to a length, which is 2 to 128 more than it is, or none more.
pub(crate) fn fill(to: &mut Vec<u8>, long: usize) -> Result<(), Error> {
    let Some(rest) = long.checked_sub(to.len()).and_then(|own| own.checked_sub(2)) else {
        return Ok(());
    };
    head(VOID, rest, to)?;
    to.resize(to.len().saturating_add(rest), 0);
    Ok(())
}
