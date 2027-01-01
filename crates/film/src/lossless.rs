//! What the heads of DTS-HD and `TrueHD` say of the sound: which kind it is, and which loudspeakers it is for. Nothing is decoded.

use crate::facts::Bits;

/// The loudspeakers of DTS as WAV files have them, by the bits of a mask, the lowest first (ETSI TS 102 114, table 7-10). Those without a place there are 0.
const DTS: [u32; 16] =
    [4, 3, 0x600, 8, 0x100, 0x5000, 0x30, 0x2000, 0x800, 0xC0, 0, 0x600, 0, 0, 0x1_0000, 0x2_8000];
/// Bits of such a mask that stand for two loudspeakers, one on each side.
const PAIRS: u32 = 0xAE66;
/// Two pairs of which one with that at the sides makes 7.1 on discs: one between front and sides, which WAV files have no name for, and another at the
/// sides. Players take the first for the one at the sides, and what was there for the one behind, as `FFmpeg` does.
const FURTHER: u32 = 0xC00;
/// Of the kinds of sound that DTS-HD can have: that without loss, and that of few bytes.
const EXACT: u32 = 0x200;
const FEW: u32 = 0x100;

/// The loudspeakers of `TrueHD`, by the bits of a mask, the lowest first. Those without a place in WAV files are 0.
const TRUE: [u32; 13] = [3, 4, 8, 0x600, 0x5000, 0xC0, 0x30, 0x100, 0x800, 0, 0, 0x2000, 0];
/// Those of MLP, by the number of their arrangement. (From 13 on they are those of before in another order.)
const OLD: [u32; 21] = [
    4, 3, 0x103, 0x603, 0xB, 0x10B, 0x60B, 7, 0x107, 0x607, 0xF, 0x10F, 0x60F, 0x107, 0x607, 0xF,
    0x10F, 0x60F, 0x60B, 0x607, 0x60F,
];
/// What the head of `TrueHD` begins with, after four bytes of the sample; that of MLP has a 1 as its last bit.
const MARK: u32 = 0xF872_6FBA;

/// All that the bits of a mask stand for.
fn all(table: &[u32], mask: u32) -> u32 {
    let own = (0..32u32).zip(table).filter(|own| mask.wrapping_shr(own.0) & 1 == 1);
    own.fold(0, |all, own| all | own.1)
}

/// How many loudspeakers a mask of DTS has.
fn count(mask: u32) -> u32 {
    mask.count_ones().saturating_add((mask & PAIRS).count_ones())
}

/// So many bits for each 1 of a mask of so many bits.
fn skip_each(bits: &mut Bits<'_>, long: u32, times: usize) -> Option<()> {
    let mask = bits.read(long)?;
    bits.skip(usize::try_from(mask.count_ones()).ok()?.checked_mul(times)?)
}

/// Goes over how to play the channels with other loudspeakers than theirs, and gives the mask of theirs.
fn mask(bits: &mut Bits<'_>) -> Option<u32> {
    let (mut long, mut own) = (0, 0);
    if bits.flag()? {
        long = bits.read(2)?.checked_add(1)?.checked_mul(4)?;
        own = bits.read(long)?;
    }
    let mut others = [0; 8];
    let ways = usize::try_from(bits.read(3)?).ok()?;
    for to in others.iter_mut().take(ways) {
        *to = count(bits.read(long)?);
    }
    for other in others.iter().take(ways) {
        let channels = bits.read(5)?.checked_add(1)?;
        for _ in 0..*other {
            skip_each(bits, channels, 5)?;
        }
    }
    Some(own)
}

/// How DTS-HD is to be mixed with other sound: for how many ways to play it, and how many loudspeakers each has.
type Mixes = Option<(usize, [u32; 4])>;

/// Reads the part of DTS after the core, or without one (ETSI TS 102 114, 7.5): the kind of sound, if its first has one that is known, and its loudspeakers.
pub(crate) fn dts(own: &[u8]) -> Option<(Option<&'static str>, u32)> {
    let mut bits = Bits::new(own);
    bits.skip(40)?;
    let index = bits.read(2)?;
    let is_wide = bits.flag()?;
    let long = if is_wide { 20 } else { 16 };
    bits.skip(if is_wide { 32 } else { 24 })?;
    let has_fixed = bits.flag()?;
    let mut mixes = None;
    if has_fixed {
        // Of which clock, and how long a frame is.
        bits.skip(5)?;
        if bits.flag()? {
            bits.skip(36)?;
        }
        // (Several programmes, or several sounds of one: of these no film is known.)
        if bits.read(6)? != 0 {
            return None;
        }
        skip_each(&mut bits, index.checked_add(1)?, 8)?;
        if bits.flag()? {
            bits.skip(2)?;
            let size = bits.read(2)?.checked_add(1)?.checked_mul(4)?;
            let ways = usize::try_from(bits.read(2)?).ok()?.checked_add(1)?;
            let mut each = [0; 4];
            for to in each.iter_mut().take(ways) {
                *to = count(bits.read(size)?);
            }
            mixes = Some((ways, each));
        }
    }
    bits.skip(long)?;
    sound(&mut bits, has_fixed, mixes)
}

/// Reads what is said of one sound (7.5.3).
fn sound(
    bits: &mut Bits<'_>,
    has_fixed: bool,
    mixes: Mixes,
) -> Option<(Option<&'static str>, u32)> {
    // How long this is, and its number.
    bits.skip(12)?;
    let (mut speakers, mut channels, mut has_two) = (0, 0u32, false);
    if has_fixed {
        if bits.flag()? {
            bits.skip(4)?;
        }
        if bits.flag()? {
            // The language.
            bits.skip(24)?;
        }
        if bits.flag()? {
            let text = usize::try_from(bits.read(10)?).ok()?.checked_add(1)?;
            bits.skip(text.checked_mul(8)?)?;
        }
        bits.skip(9)?;
        let own = bits.read(8)?.checked_add(1)?;
        channels = own;
        if bits.flag()? {
            has_two = own > 2 && bits.flag()?;
            let has_six = own > 6 && bits.flag()?;
            channels = channels.checked_add(if has_two { 2 } else { 0 })?;
            channels = channels.checked_add(if has_six { 6 } else { 0 })?;
            let mask = mask(bits)?;
            let is_both = mask & 4 != 0 && mask & FURTHER != 0 && mask & 0x40 == 0;
            speakers = all(&DTS, mask) | if is_both { 0x630 } else { 0 };
        } else {
            bits.skip(3)?;
        }
    }
    let kind = kind(bits, has_two, channels, mixes);
    Some((kind, speakers))
}

/// Goes over how loud all is to be, and says which kind of sound it is.
fn kind(bits: &mut Bits<'_>, has_two: bool, channels: u32, mixes: Mixes) -> Option<&'static str> {
    let has_range = bits.flag()?;
    if has_range {
        bits.skip(8)?;
    }
    if bits.flag()? {
        bits.skip(5)?;
    }
    if has_range && has_two {
        bits.skip(8)?;
    }
    if let Some((ways, each)) = mixes
        && bits.flag()?
    {
        bits.skip(7)?;
        let long = if bits.read(2)? == 3 { 8 } else { 3 };
        bits.skip(long)?;
        let is_each = bits.flag()?;
        for speakers in each.iter().take(ways) {
            let more = if is_each { *speakers } else { 1 };
            bits.skip(usize::try_from(more).ok()?.checked_mul(6)?)?;
        }
        for speakers in each.iter().take(ways) {
            for _ in 0..channels {
                skip_each(bits, *speakers, 6)?;
            }
        }
    }
    let kinds = match bits.read(2)? {
        0 => bits.read(12)?,
        1 => EXACT,
        2 => FEW,
        _ => return None,
    };
    Some(match kinds {
        own if own & EXACT != 0 => "DTS-HD MA",
        own if own & FEW != 0 => "DTS Express",
        _ => "DTS-HD HRA",
    })
}

/// Reads the head of `TrueHD` or MLP, if a sample has one: whether it has things that are not channels (Dolby Atmos), and the loudspeakers.
pub(crate) fn truehd(own: &[u8]) -> Option<(Option<&'static str>, u32)> {
    let mut bits = Bits::new(own.get(4..)?);
    let begin = bits.read(32)?;
    if begin == MARK | 1 {
        bits.skip(27)?;
        let place = usize::try_from(bits.read(5)?).ok()?;
        return OLD.get(place).map(|own| (None, *own));
    }
    if begin != MARK {
        return None;
    }
    bits.skip(12)?;
    let six = bits.read(5)?;
    bits.skip(2)?;
    let more = bits.read(13)?;
    bits.skip(64)?;
    let parts = bits.read(4)?;
    bits.skip(4)?;
    let is_atmos = parts == 4 && bits.flag()?;
    // (The first part of several is for two loudspeakers; one that is alone can be for one.)
    let mask = match parts {
        1 if (six, more) == (2, 2) => 2,
        1 => 1,
        _ if more != 0 => more,
        _ => six,
    };
    Some((is_atmos.then_some("Dolby Atmos"), all(&TRUE, mask)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers, each with its count of bits, one after the other.
    fn bytes(all: &[(u32, u32)]) -> Vec<u8> {
        let bits: Vec<u8> = all
            .iter()
            .flat_map(|own| (0..own.1).rev().map(|bit| u8::from(own.0.wrapping_shr(bit) & 1 == 1)))
            .collect();
        let byte = |own: &[u8]| {
            (0..8usize).fold(0, |to: u8, at| to.wrapping_shl(1) | own.get(at).unwrap_or(&0))
        };
        bits.chunks(8).map(byte).collect()
    }

    /// The part of DTS-HD with a mask, and a way of coding. All that can be there is there, or as little as possible.
    fn substream(mask: u32, is_full: bool, way: &[(u32, u32)]) -> Vec<u8> {
        let mut own = vec![(0x6458_2025, 32), (0, 8), (0, 2), (u32::from(is_full), 1)];
        own.push((0, if is_full { 32 } else { 24 }));
        own.push((1, 1));
        if is_full {
            // A clock with its time; one sound, which is there; and one way of mixing, for two loudspeakers.
            own.extend([(0, 5), (1, 1), (0, 32), (0, 4), (0, 6), (1, 1), (0, 8)]);
            own.extend([(1, 1), (0, 2), (0, 2), (0, 2), (2, 4), (0, 20), (0, 12)]);
            // Its kind, its language, a text of two bytes; eight channels.
            own.extend([(1, 1), (0, 4), (1, 1), (0, 24), (1, 1), (1, 10), (0, 16)]);
            own.extend([(0, 9), (7, 8), (1, 1), (1, 1), (0, 1)]);
            // The mask; and one other way to play it, on two, of which each has one of two channels.
            own.extend([(1, 1), (3, 2), (mask, 16), (1, 3), (2, 16), (1, 5)]);
            own.extend([(1, 2), (0, 5), (2, 2), (0, 5)]);
            // How loud it is; and how it is mixed: one number, and for each of ten channels one of two.
            own.extend([(1, 1), (0, 8), (1, 1), (0, 5), (0, 8), (1, 1), (0, 7), (3, 2), (0, 8)]);
            own.extend([(0, 1), (0, 6)]);
            own.extend([(1, 2), (0, 6)].repeat(10));
        } else {
            own.extend([(0, 5), (0, 1), (0, 6), (0, 1), (0, 1), (0, 16), (0, 12), (0, 3)]);
            own.extend([(0, 9), (5, 8), (1, 1), (0, 1), (1, 1), (3, 2), (mask, 16), (0, 3)]);
            own.extend([(0, 1), (0, 1)]);
        }
        own.extend_from_slice(way);
        bytes(&own)
    }

    #[test]
    fn kinds_and_loudspeakers_of_dts_hd() {
        let exact: &[(u32, u32)] = &[(1, 2)];
        for (mask, wanted) in [
            (0xF, 0x60F),
            (0x1F, 0x70F),
            (0x4B, 0x3F),
            (0x84B, 0x63F),
            (0x40F, 0x63F),
            (0x80F, 0x63F),
            (0xA02F, 0x2_D60F),
        ] {
            for is_full in [false, true] {
                let own = substream(mask, is_full, exact);
                assert_eq!(dts(&own), Some((Some("DTS-HD MA"), wanted)), "{mask:x} {is_full}");
            }
        }
        for (way, wanted) in [
            (&[(0, 2), (0x200, 12)][..], Some("DTS-HD MA")),
            (&[(0, 2), (0x40, 12)], Some("DTS-HD HRA")),
            (&[(2, 2)], Some("DTS Express")),
            (&[(3, 2)], None),
        ] {
            for is_full in [false, true] {
                assert_eq!(dts(&substream(2, is_full, way)), Some((wanted, 3)));
            }
        }
        // (Cut off before its loudspeakers.)
        assert_eq!(dts(&substream(2, true, exact)[..20]), None);
    }

    #[test]
    fn loudspeakers_of_truehd() {
        let sample = |parts: u32, six: u32, more: u32, atmos: u32| {
            bytes(&[
                (0, 32),
                (MARK, 32),
                (0, 12),
                (six, 5),
                (0, 2),
                (more, 13),
                (0, 32),
                (0, 32),
                (parts, 4),
                (0, 4),
                (atmos, 1),
                (0, 7),
            ])
        };
        for ((parts, six, more, atmos), wanted) in [
            ((1, 1, 1, 0), (None, 3)),
            ((1, 2, 2, 0), (None, 4)),
            ((2, 0xF, 0, 0), (None, 0x60F)),
            ((3, 0xF, 0x4F, 0), (None, 0x63F)),
            ((4, 0xF, 0x4F, 1), (Some("Dolby Atmos"), 0x63F)),
            ((4, 0xF, 0x4F, 0), (None, 0x63F)),
        ] {
            assert_eq!(truehd(&sample(parts, six, more, atmos)), Some(wanted));
        }
        let old = |place: u32| bytes(&[(0, 32), (MARK | 1, 32), (0, 27), (place, 5)]);
        assert_eq!(truehd(&old(12)), Some((None, 0x60F)));
        assert_eq!(truehd(&old(1)), Some((None, 3)));
        assert_eq!(truehd(&old(21)), None);
        // (A sample without a head.)
        assert_eq!(truehd(&[0; 40]), None);
    }
}
