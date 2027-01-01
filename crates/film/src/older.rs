//! What the headers of MPEG-4 Part 2 (ISO/IEC 14496-2, 6.2) and of VC-1 (SMPTE ST 421, 6 and 7) say, as far as an index of their pictures needs it. Both have start
//! codes as MPEG-2 has them.

use crate::facts::Bits;
use crate::pictures::Sequence;

/// Which codec a stream is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum What {
    /// MPEG-1 and MPEG-2.
    #[default]
    Mpeg,
    /// MPEG-4 Part 2.
    Mpeg4,
    Vc1,
}

/// What a start code begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// Headers of what comes: a picture begins with the first of them.
    Head,
    Picture,
    /// A part of a picture, or what is of no use here.
    Other,
}

/// What a picture says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Told {
    pub(crate) begins: bool,
    /// Others are made of it.
    pub(crate) is_anchor: bool,
    /// For how many fields' time it is shown.
    pub(crate) fields: u32,
}

/// How many bytes after a start code tell all that is wanted here: of a sequence of VC-1, the longest, they are 15 without those that are put between.
pub(crate) const WANTED: usize = 32;

impl What {
    pub(crate) fn of(codec: [u8; 4]) -> Option<Self> {
        match &codec {
            b"mpgv" => Some(Self::Mpeg),
            b"mp4v" => Some(Self::Mpeg4),
            b"vc-1" => Some(Self::Vc1),
            _ => None,
        }
    }

    pub(crate) fn part(self, code: u8) -> Part {
        match (self, code) {
            // (The film, its objects, their layers, and a group of pictures.)
            (Self::Mpeg4, 0..=0x2F | 0xB0 | 0xB3 | 0xB5) | (Self::Vc1, 0x0E | 0x0F) => Part::Head,
            (Self::Mpeg4, 0xB6) | (Self::Vc1, 0x0D) => Part::Picture,
            _ => Part::Other,
        }
    }

    /// Reads a header that tells how large pictures are, if this is one.
    pub(crate) fn head(self, code: u8, own: &[u8]) -> Option<Sequence> {
        match (self, code) {
            (Self::Mpeg4, 0x20..=0x2F) => layer(own),
            (Self::Vc1, 0x0F) => sequence(own),
            _ => None,
        }
    }

    pub(crate) fn picture(self, own: &[u8], sequence: Sequence) -> Option<Told> {
        match self {
            Self::Mpeg => None,
            Self::Mpeg4 => {
                // (Whole, made of those before, of those on both sides, and of one that is bent.)
                let kind = own.first()?.wrapping_shr(6);
                Some(Told { begins: kind == 0, is_anchor: kind != 2, fields: 2 })
            }
            Self::Vc1 => frame(own, sequence.marks),
        }
    }
}

/// A layer of MPEG-4 (6.2.3), of the usual kind: pictures without a shape.
fn layer(own: &[u8]) -> Option<Sequence> {
    let mut bits = Bits::new(own);
    bits.skip(9)?;
    if bits.flag()? {
        bits.skip(7)?;
    }
    // (How wide pixels are: 15 if two numbers tell.)
    if bits.read(4)? == 15 {
        bits.skip(16)?;
    }
    if bits.flag()? {
        bits.skip(3)?;
        if bits.flag()? {
            bits.skip(79)?;
        }
    }
    if bits.read(2)? != 0 {
        return None;
    }
    bits.skip(1)?;
    let units = bits.read(16)?.max(1);
    bits.skip(1)?;
    let mut rate = (units, 1);
    if bits.flag()? {
        // (As many bits as the largest number below `units` has.)
        let long = 32u32.wrapping_sub(units.wrapping_sub(1).leading_zeros()).max(1);
        rate.1 = bits.read(long)?.max(1);
    } else if units > FASTEST {
        // (It says how fine times are told, and not how many pictures there are.)
        rate = (25, 1);
    }
    bits.skip(1)?;
    let wide = bits.read(13)?;
    bits.skip(1)?;
    let size = (wide, bits.read(13)?);
    Some(Sequence { size, rate, ..Sequence::default() })
}

/// No film has more pictures a second, if it does not say how many there are.
const FASTEST: u32 = 60;

/// What a sequence of VC-1 says of the headers of its pictures: they tell how often they are shown; can have fields; have a number; and films of whole pictures are
/// stored as if they had fields.
const PULLED: u8 = 1;
const WOVEN: u8 = 2;
const COUNTED: u8 = 4;
const SEGMENTED: u8 = 8;

/// The first bytes of a header without the 3 that is put between two zeros and what could be taken for a start code (Annex E).
fn plain(own: &[u8]) -> [u8; WANTED] {
    let mut all = [0; WANTED];
    let mut to = all.iter_mut();
    let mut zeros = 0u32;
    for own in own {
        if *own == 3 && zeros >= 2 {
            zeros = 0;
            continue;
        }
        zeros = if *own == 0 { zeros.saturating_add(1) } else { 0 };
        if let Some(to) = to.next() {
            *to = *own;
        }
    }
    all
}

/// A sequence of VC-1's advanced profile (6.1): the only one that is stored with start codes.
fn sequence(own: &[u8]) -> Option<Sequence> {
    /// Pictures a second, by their numbers (6.1.14.4.2), and what they are divided by, times 1000.
    const RATES: [u32; 7] = [24, 25, 30, 50, 60, 48, 72];
    let own = plain(own);
    let mut bits = Bits::new(&own);
    if bits.read(2)? != 3 {
        return None;
    }
    bits.skip(14)?;
    let mut next = || bits.read(12).map(|own| own.saturating_add(1).saturating_mul(2));
    let size = (next()?, next()?);
    let mut marks = 0;
    for mark in [PULLED, WOVEN, COUNTED] {
        marks |= if bits.flag()? { mark } else { 0 };
    }
    bits.skip(2)?;
    marks |= if bits.flag()? { SEGMENTED } else { 0 };
    let mut rate = (25, 1);
    if bits.flag()? {
        bits.skip(28)?;
        // (How wide pixels are, as in MPEG-4.)
        if bits.flag()? && bits.read(4)? == 15 {
            bits.skip(16)?;
        }
        if bits.flag()? {
            if bits.flag()? {
                rate = (bits.read(16)?.saturating_add(1), 32);
            } else {
                let count = usize::try_from(bits.read(8)?).ok()?;
                let over = if bits.read(4)? == 2 { 1001 } else { 1000 };
                if let Some(count) = count.checked_sub(1).and_then(|own| RATES.get(own)) {
                    rate = (count.saturating_mul(1000), over);
                }
            }
        }
    }
    Some(Sequence { size, rate, marks, ..Sequence::default() })
}

/// A frame of VC-1's advanced profile (7.1.1): two fields, or both at once.
fn frame(own: &[u8], marks: u8) -> Option<Told> {
    let own = plain(own);
    let mut bits = Bits::new(&own);
    let has = |mark| marks & mark != 0;
    let is_fields = has(WOVEN) && bits.flag()? && bits.flag()?;
    let (begins, is_anchor);
    if is_fields {
        // (Both of the first kind, one of each, both of the second; and the same of those that no others are made of.)
        let kind = bits.read(3)?;
        (begins, is_anchor) = (kind < 2, kind < 4);
    } else {
        // (Made of others, of those on both sides, whole, the same but no others are made of it, and the one before once more.)
        let mut kind = 0u32;
        while kind < 4 && bits.flag()? {
            kind = kind.saturating_add(1);
        }
        (begins, is_anchor) = (kind == 2, !matches!(kind, 1 | 3));
        if kind == 4 {
            return Some(Told { begins, is_anchor, fields: 2 });
        }
    }
    if has(COUNTED) {
        bits.skip(8)?;
    }
    let mut fields = 2;
    if has(PULLED) {
        if has(WOVEN) && !has(SEGMENTED) {
            bits.skip(1)?;
            fields = if bits.flag()? { 3 } else { 2 };
        } else {
            fields = bits.read(2)?.saturating_add(1).saturating_mul(2);
        }
    }
    Some(Told { begins, is_anchor, fields })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bits as they are written here, to whole bytes.
    fn bits(own: &str) -> Vec<u8> {
        let own: Vec<u8> = own.bytes().filter(|own| matches!(own, b'0' | b'1')).collect();
        own.chunks(8)
            .map(|own| (0..8).fold(0, |to, at| to << 1 | own.get(at).map_or(0, |own| own & 1)))
            .collect()
    }

    #[test]
    fn layers_of_mpeg_4() {
        // 40 by 24 pixels: 30000 units a second, of which each picture takes 1001.
        let own = bits(
            "0 00000001 0 0001 0 00 1 0111010100110000 1 1 000001111101001 1 0000000101000 1 0000000011000 1",
        );
        let own = What::Mpeg4.head(0x20, &own).unwrap();
        assert_eq!((own.size, own.rate), ((40, 24), (30_000, 1001)));
        // With all that may be there; and not said how many pictures there are.
        let more = "0".repeat(79);
        let own = bits(&format!(
            "0 00000001 1 0010001 1111 0000000100000001 1 011 1 {more} 00 1 0111010100110000 1 0 1 0000000101000 1 0000000011000 1"
        ));
        let own = What::Mpeg4.head(0x2F, &own).unwrap();
        assert_eq!((own.size, own.rate), ((40, 24), (25, 1)));
        // Of any shape, and cut off.
        assert_eq!(What::Mpeg4.head(0x20, &bits("0 00000001 0 0001 0 01 1 0111")), None);
        assert_eq!(What::Mpeg4.head(0x20, &[0, 0x84]), None);
        let kinds = [0u8, 0x40, 0x80, 0xC0].map(|own| {
            let own = What::Mpeg4.picture(&[own], Sequence::default()).unwrap();
            (own.begins, own.is_anchor)
        });
        assert_eq!(kinds, [(true, true), (false, true), (false, false), (false, true)]);
    }

    #[test]
    fn sequences_and_frames_of_vc_1() {
        let head = |more: &str| {
            let own = bits(&format!("11 011 01 000 00000 0 000000010011 000000001011 {more}"));
            What::Vc1.head(0x0F, &own).unwrap()
        };
        let own = head(
            "1 1 0 0 1 0 1 00000000100111 00000000010111 1 1111 0000000100000001 1 0 00000011 0010 0",
        );
        assert_eq!((own.size, own.rate), ((40, 24), (30_000, 1001)));
        assert_eq!(own.marks, PULLED | WOVEN);
        let other = head("1 0 1 0 1 1 1 00000000100111 00000000010111 0 1 1 0000001100011111 0");
        assert_eq!((other.rate, other.marks), ((800, 32), PULLED | COUNTED | SEGMENTED));
        assert_eq!(head("0 0 0 0 1 0 0").rate, (25, 1));
        assert_eq!(What::Vc1.head(0x0F, &[0x40; 16]), None);
        let told = |own: &str, marks| {
            let own =
                What::Vc1.picture(&bits(own), Sequence { marks, ..Sequence::default() }).unwrap();
            (own.begins, own.is_anchor, own.fields)
        };
        // Whole pictures: P, B, I, BI, and one that is skipped.
        for (own, all) in [
            ("0", (false, true, 2)),
            ("10", (false, false, 2)),
            ("110", (true, true, 2)),
            ("1110", (false, false, 2)),
            ("1111", (false, true, 2)),
        ] {
            assert_eq!(told(own, 0), all, "{own}");
        }
        // With fields: of one kind and the other, shown again, and with a number.
        assert_eq!(told("0 110 1 1", PULLED | WOVEN), (true, true, 3));
        assert_eq!(told("10 110 1 0", PULLED | WOVEN), (true, true, 2));
        assert_eq!(told("11 001 11111111 1 1", PULLED | WOVEN | COUNTED), (true, true, 3));
        assert_eq!(told("11 010 0 1", PULLED | WOVEN), (false, true, 3));
        assert_eq!(told("11 100 0 0", PULLED | WOVEN), (false, false, 2));
        assert_eq!(told("0 0 10", PULLED), (false, true, 4));
        assert_eq!(told("0 0 01", PULLED | WOVEN | SEGMENTED), (false, true, 4));
        // What is put between is left out.
        assert_eq!(plain(&[7, 0, 0, 3, 1, 3, 0, 0, 0, 3, 3])[..9], [7, 0, 0, 1, 3, 0, 0, 0, 3]);
    }
}
