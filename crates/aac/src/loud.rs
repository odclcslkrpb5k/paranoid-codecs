//! How loud a stream of USAC says that it is (ISO/IEC 23003-3, 5.2; ISO/IEC 23003-4, 7.3, `loudnessInfoSet`).

use crate::bits::Bits;
use crate::setup::long;

/// The kind of what follows a stream's setup that says how loud it is (`ID_CONFIG_EXT_LOUDNESS_INFO`).
const IS_LOUDNESS: usize = 2;
/// The kind of what is added to that and says it in the later form (`UNIDRCLOUDEXT_EQ`).
const IS_LATER: usize = 1;
/// The way of measuring that gives the loudness of all of it (`methodDefinition`), and the one that gives that of its speech.
const OF_ALL: u8 = 1;
/// See [`OF_ALL`].
const OF_SPEECH: u8 = 2;
/// The number by which a way of making it more even (`drcSetId`) stands for any and none.
const ANY_WAY: u8 = 63;
/// The same of a way of making fewer channels (`downmixId`).
const ANY_MIX: u8 = 127;

/// How loud all of a stream is, as it says itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// In LUFS (ITU-R BS.1770): 0 is about as loud as sound can be, and -23 is what television has. To play all streams equally loud, make this
    /// one louder by what is wanted less this, in decibels.
    pub level: f32,
    /// The loudest moment, in decibels of full loudness, if it says so: it may be above 0.
    pub peak: Option<f32>,
}

/// Reads what follows a stream's setup. What is wrong there does no harm: then nothing is known.
pub(crate) fn read(bits: &mut Bits<'_>) -> Option<Loudness> {
    if !bits.flag() {
        return None;
    }
    let mut best = Best::default();
    for _ in 0..=long(bits, [2, 4, 8]) {
        let kind = long(bits, [4, 8, 16]);
        let size = long(bits, [4, 8, 16]);
        let mut own = bits.part(size.saturating_mul(8));
        if bits.is_over() {
            break;
        }
        if kind == IS_LOUDNESS {
            // (It ends early where something has a size that is not known.)
            let _is_whole = all(&mut own, &mut best);
        }
    }
    best.all.or(best.speech)
}

/// The first of each kind that was found.
#[derive(Clone, Copy, Debug, Default)]
struct Best {
    all: Option<Loudness>,
    speech: Option<Loudness>,
}

/// Reads a `loudnessInfoSet`.
fn all(bits: &mut Bits<'_>, best: &mut Best) -> Option<()> {
    set(bits, false, best)?;
    if bits.flag() {
        loop {
            let kind = bits.count(4);
            if kind == 0 || bits.is_over() {
                break;
            }
            let width = bits.small(4).saturating_add(4);
            let size = bits.count(width);
            let mut own = bits.part(size.saturating_add(1));
            if kind == IS_LATER {
                set(&mut own, true, best)?;
            }
        }
    }
    Some(())
}

/// Reads how loud the album is that it is of, which nobody asks for, and how loud it is itself.
fn set(bits: &mut Bits<'_>, is_later: bool, best: &mut Best) -> Option<()> {
    let (albums, own) = (bits.count(6), bits.count(6));
    for _ in 0..albums {
        one(bits, is_later, &mut Best::default())?;
    }
    for _ in 0..own {
        one(bits, is_later, best)?;
    }
    Some(())
}

/// Reads a `loudnessInfo`: what was measured of the sound as it is, or as it is once something was done to it.
fn one(bits: &mut Bits<'_>, is_later: bool, best: &mut Best) -> Option<()> {
    let way = bits.small(6);
    let shape = if is_later { bits.small(6) } else { 0 };
    let mix = bits.small(7);
    let is_as_it_is = matches!(way, 0 | ANY_WAY) && shape == 0 && matches!(mix, 0 | ANY_MIX);
    let sample = if bits.flag() { peak(bits) } else { None };
    let mut between = None;
    if bits.flag() {
        between = peak(bits);
        // (How that was measured, and how sure it is.)
        bits.skip(6);
    }
    for _ in 0..bits.count(4) {
        let method = bits.small(4);
        let value = bits.small(match method {
            0..=6 | 9 => 8,
            7 => 5,
            8 => 2,
            _ => return None,
        });
        bits.skip(6);
        if bits.is_over() {
            return None;
        }
        let to = match method {
            OF_ALL => &mut best.all,
            OF_SPEECH => &mut best.speech,
            _ => continue,
        };
        if is_as_it_is && to.is_none() {
            // (Quarters of a decibel.)
            let level = f32::from(value) * 0.25 - 57.75;
            *to = Some(Loudness { level, peak: between.or(sample) });
        }
    }
    Some(())
}

/// The loudest moment, in 32nds of a decibel below 20; 0 if it is not known.
fn peak(bits: &mut Bits<'_>) -> Option<f32> {
    let own = u16::try_from(bits.read(12)).ok().filter(|own| *own > 0)?;
    Some(20.0 - f32::from(own) / 32.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bits of numbers, each in so many, the first bit first.
    fn packed(all: &[(u32, u32)]) -> Vec<u8> {
        let bits: Vec<u8> = all
            .iter()
            .flat_map(|(size, own)| (0..*size).rev().map(move |at| u8::from(own >> at & 1 != 0)))
            .collect();
        bits.chunks(8)
            .map(|own| (0..8).fold(0, |all, at| all << 1 | own.get(at).copied().unwrap_or(0)))
            .collect()
    }

    /// What follows a setup and has these numbers in one part of a kind.
    fn told(kind: u32, inside: &[(u32, u32)]) -> Option<Loudness> {
        let own = packed(inside);
        let mut all = vec![(1, 1), (2, 1), (4, 0), (4, 2), (8, 0xA5), (8, 0xA5)];
        let size = u32::from(u8::try_from(own.len()).unwrap_or(0).wrapping_sub(15));
        all.extend([(4, kind), (4, 15), (8, size)]);
        all.extend(own.iter().map(|own| (8, u32::from(*own))));
        read(&mut Bits::new(&packed(&all)))
    }

    #[test]
    fn a_stream_says_how_loud_it_is() {
        // An album; the sound once it was made more even; and the sound itself, by three measures: that of its speech, one that is not
        // asked for, and that of all of it.
        let album = [(6, 0), (7, 0), (1, 0), (1, 0), (4, 1), (4, 1), (8, 1), (6, 8)];
        let even = [(6, 1), (7, 0), (1, 0), (1, 0), (4, 1), (4, 1), (8, 2), (6, 8)];
        let mut own = vec![(6, 0), (7, 0), (1, 1), (12, 672), (1, 1), (12, 608), (6, 8), (4, 3)];
        own.extend([(4, 2), (8, 100), (6, 8), (4, 8), (2, 1), (6, 0), (4, 1), (8, 139), (6, 8)]);
        let all = [&[(6, 1), (6, 2)][..], &album, &even, &own, &[(1, 0)], &[(8, 0); 9]].concat();
        let level = Some(Loudness { level: -23.0, peak: Some(1.0) });
        assert_eq!(told(2, &all), level);
        assert_eq!(told(3, &all), None);
        // The later form, after something that is not known: a way of changing how it sounds has a number there too.
        let one = [(6, 0), (6, 0), (7, 0), (1, 1), (12, 672), (1, 0), (4, 1), (4, 1), (8, 151)];
        let mut other = one;
        (other[1], other[8]) = ((6, 1), (8, 9));
        let later = [&[(6, 0), (6, 2)][..], &other, &[(6, 8)], &one, &[(6, 8)]].concat();
        let size: u32 = later.iter().map(|own| own.0).sum();
        let mut all = vec![(12, 0), (1, 1), (4, 5), (4, 0), (4, 2), (3, 7)];
        all.extend([(4, 1), (4, 4), (8, size - 1)]);
        all.extend(later);
        all.extend([(4, 0), (8, 0), (32, 0), (32, 0), (32, 0)]);
        assert_eq!(told(2, &all), Some(Loudness { level: -20.0, peak: Some(-1.0) }));
        // Cut anywhere, it says that or nothing, but never something else.
        let whole = packed(&[(1, 1), (2, 0), (4, 2), (4, 15), (8, 20)]);
        assert_eq!(read(&mut Bits::new(&whole)), None);
        assert_eq!(read(&mut Bits::new(&[])), None);
    }
}
