//! What is said once for all frames (§5.5).

use crate::Error;
use crate::bits::Bits;

/// What a frame's planes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Bits a sample: 8, 10 or 12.
    pub depth: u8,
    /// There is only how light it is, and no colour.
    pub grey: bool,
    /// Colours have half the columns, and half the rows.
    pub halved: (bool, bool),
    /// Numbers for colours, for how light is stored, and for how colours are mixed, as ITU-T H.273 has them.
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    /// All numbers are used, and not only those in the middle.
    pub full: bool,
    /// Where the samples of colours are, if that is known: 1 is at the left, 2 at the corner.
    pub place: u8,
}

/// Whether a tool is used is said for all frames, or for each by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Always(bool),
    Each,
}

/// Ways to use other frames, that a sequence has or not.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
pub(crate) struct Tools {
    /// Another frame, and what is round the block in this one.
    pub(crate) with_intra: bool,
    /// Two frames, each more in one part of the block.
    pub(crate) masks: bool,
    pub(crate) warps: bool,
    /// Filters for up and down of their own.
    pub(crate) two_filters: bool,
    /// Two frames, the nearer in time counting for more.
    pub(crate) by_time: bool,
    /// Vectors of other frames.
    pub(crate) old_vectors: bool,
}

#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
pub(crate) struct Sequence {
    /// There is one frame, whose header leaves out all that such a one does not need.
    pub(crate) reduced: bool,
    /// How many bits a frame's width and height have, and the most these may be.
    pub(crate) bits: (u32, u32),
    pub(crate) most: (u32, u32),
    /// How long the numbers of frames are, if they have any; and how much shorter are those that say how far one is
    /// from another.
    pub(crate) ids: Option<u32>,
    /// Of times: whether pictures come evenly; how many bits a time to be shown has, and a time to be done with.
    pub(crate) even: bool,
    pub(crate) times: Option<(u32, u32)>,
    /// For each way to decode it: which layers are in it, and whether it has times.
    pub(crate) points: [Option<(u32, bool)>; 32],
    /// Squares of 128 by 128, and not 64.
    pub(crate) large: bool,
    pub(crate) filter_intra: bool,
    pub(crate) edge_filter: bool,
    pub(crate) screen: Choice,
    pub(crate) whole_vectors: Choice,
    pub(crate) order_bits: u32,
    /// How much shorter than numbers of frames are those that say how far one is from another.
    pub(crate) far_bits: u32,
    pub(crate) tools: Tools,
    pub(crate) superres: bool,
    pub(crate) cdef: bool,
    pub(crate) restoration: bool,
    pub(crate) format: Format,
    /// The two colours may have steps of their own.
    pub(crate) apart: bool,
    pub(crate) grain: bool,
}

impl Sequence {
    /// Whether a plane has half the columns, and half the rows, as numbers to shift by.
    pub(crate) fn halved(&self, plane: usize) -> (u32, u32) {
        let (x, y) = self.format.halved;
        if plane == 0 { (0, 0) } else { (x.into(), y.into()) }
    }

    #[expect(clippy::too_many_lines, reason = "a header, one thing after the other")]
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let bits = &mut Bits::new(data);
        let profile = bits.small(3)?;
        if profile > 2 {
            return Err(Error::Unsupported("a profile after 2"));
        }
        let _still = bits.flag()?;
        let reduced = bits.flag()?;
        let (mut even, mut times, mut delay_bits) = (false, None, 0);
        let mut points = [None; 32];
        if reduced {
            bits.number(5)?;
            points[0] = Some((0, false));
        } else {
            if bits.flag()? {
                // Ticks: how many units one has, and how many there are in a second.
                bits.number(32)?;
                bits.number(32)?;
                even = bits.flag()?;
                if even {
                    bits.long()?;
                }
                if bits.flag()? {
                    delay_bits = bits.number(5)?.wrapping_add(1);
                    bits.number(32)?;
                    let done = bits.number(5)?.wrapping_add(1);
                    times = Some((bits.number(5)?.wrapping_add(1), done));
                }
            }
            let delays = bits.flag()?;
            let count = bits.number(5)?;
            for (slot, _) in points.iter_mut().zip(0..=count) {
                let layers = bits.number(12)?;
                let level = bits.number(5)?;
                if level > 7 {
                    bits.flag()?;
                }
                let own = times.is_some() && bits.flag()?;
                if own {
                    bits.number(delay_bits)?;
                    bits.number(delay_bits)?;
                    bits.flag()?;
                }
                if delays && bits.flag()? {
                    bits.number(4)?;
                }
                *slot = Some((layers, own));
            }
        }
        let size_bits = (bits.number(4)?.wrapping_add(1), bits.number(4)?.wrapping_add(1));
        let width = bits.number(size_bits.0)?.wrapping_add(1);
        let height = bits.number(size_bits.1)?.wrapping_add(1);
        let (mut ids, mut far_bits) = (None, 0);
        if !reduced && bits.flag()? {
            let apart = bits.number(4)?.wrapping_add(2);
            far_bits = apart;
            ids = Some(bits.number(3)?.wrapping_add(1).wrapping_add(apart));
            if ids > Some(16) {
                return Err(Error::Corrupt("numbers of frames are too long"));
            }
        }
        let large = bits.flag()?;
        let filter_intra = bits.flag()?;
        let edge_filter = bits.flag()?;
        let (mut screen, mut whole_vectors, mut order_bits) = (Choice::Each, Choice::Each, 0);
        let mut tools = Tools::default();
        if !reduced {
            tools.with_intra = bits.flag()?;
            tools.masks = bits.flag()?;
            tools.warps = bits.flag()?;
            tools.two_filters = bits.flag()?;
            let order = bits.flag()?;
            if order {
                tools.by_time = bits.flag()?;
                tools.old_vectors = bits.flag()?;
            }
            if !bits.flag()? {
                screen = Choice::Always(bits.flag()?);
            }
            if screen != Choice::Always(false) && !bits.flag()? {
                whole_vectors = Choice::Always(bits.flag()?);
            }
            if order {
                order_bits = bits.number(3)?.wrapping_add(1);
            }
        }
        let (superres, cdef, restoration) = (bits.flag()?, bits.flag()?, bits.flag()?);
        let (format, apart) = Self::format(bits, profile)?;
        let grain = bits.flag()?;
        Ok(Self {
            reduced,
            bits: size_bits,
            most: (width, height),
            ids,
            even,
            times,
            points,
            large,
            filter_intra,
            edge_filter,
            screen,
            whole_vectors,
            order_bits,
            far_bits,
            tools,
            superres,
            cdef,
            restoration,
            format,
            apart,
            grain,
        })
    }

    /// `color_config` (§5.5.2).
    fn format(bits: &mut Bits<'_>, profile: u8) -> Result<(Format, bool), Error> {
        let high = bits.flag()?;
        let depth = match (high, profile) {
            (false, _) => 8,
            (true, 2) if bits.flag()? => 12,
            (true, _) => 10,
        };
        let grey = profile != 1 && bits.flag()?;
        // (2 is that nothing is said.)
        let (mut primaries, mut transfer, mut matrix) = (2, 2, 2);
        if bits.flag()? {
            (primaries, transfer, matrix) = (bits.small(8)?, bits.small(8)?, bits.small(8)?);
        }
        let mut format = Format {
            depth,
            grey,
            halved: (true, true),
            primaries,
            transfer,
            matrix,
            full: true,
            place: 0,
        };
        if grey {
            format.full = bits.flag()?;
            return Ok((format, false));
        }
        if (primaries, transfer, matrix) == (1, 13, 0) {
            // Red, green and blue as they are.
            if profile == 0 || profile == 2 && depth != 12 {
                return Err(Error::Corrupt("colours that its profile has none of"));
            }
            format.halved = (false, false);
        } else {
            format.full = bits.flag()?;
            format.halved = match profile {
                0 => (true, true),
                1 => (false, false),
                _ if depth == 12 => {
                    let across = bits.flag()?;
                    (across, across && bits.flag()?)
                }
                _ => (true, false),
            };
            if format.halved == (true, true) {
                format.place = bits.small(2)?;
            }
        }
        if matrix == 0 && format.halved != (false, false) {
            return Err(Error::Corrupt("colours that are as they are at fewer places"));
        }
        Ok((format, bits.flag()?))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{Choice, Format, Sequence};
    use crate::Error;
    use crate::bits::Bits;
    use crate::bits::tests::{is_at_end, written};

    /// Frames of 150 by 100, in squares of 64, that use no tool there is: 8 bits, and colours at a quarter of places.
    pub(crate) const PLAIN: &str =
        "3:0 0 0 0 0 5:0 12:0 5:0 4:7 4:7 8:149 8:99 0 000 0000 0 00 000 0 0 0 0 2:0 0 0";

    #[test]
    fn times_are_passed_over() {
        // Ticks that are even, how long buffers wait, and for each of three points how it is to be decoded: levels up to 7
        // have no tier, and only the first and the last of the points have times.
        let text = "3:0 0 0 1 32:9 32:8 1 00110 1 5:3 32:7 5:5 5:2 1 5:2
            12:257 5:7 1 4:9 4:6 1 1 4:9
            12:259 5:8 1 0 0
            12:0 5:31 0 1 4:1 4:2 0 1 4:15
            4:7 4:7 8:149 8:99 0 000 0000 0 00 000 0 0 0 0 2:2 1 1";
        let own = Sequence::read(&written(text)).unwrap();
        assert_eq!((own.even, own.times), (true, Some((3, 6))));
        assert_eq!(own.points[..3], [Some((257, true)), Some((259, false)), Some((0, true))]);
        assert_eq!(own.points[3], None);
        assert_eq!((own.bits, own.most), ((8, 8), (150, 100)));
        assert_eq!((own.format.place, own.apart, own.grain), (2, true, true));
    }

    #[test]
    fn frames_have_numbers_of_up_to_16_bits() {
        let of = |far: u32, more: u32| {
            let text = format!(
                "3:0 0 0 0 0 5:0 12:0 5:0 4:7 4:7 8:149 8:99 1 4:{far} 3:{more} 100 0000 0 11 000 0 0 0 0 2:1 0 1"
            );
            Sequence::read(&written(&text))
        };
        let own = of(12, 1).unwrap();
        assert_eq!((own.ids, own.far_bits, own.large, own.grain), (Some(16), 14, true, true));
        assert_eq!((own.screen, own.whole_vectors), (Choice::Each, Choice::Each));
        assert_eq!(of(0, 0).unwrap().ids, Some(3));
        assert!(matches!(of(12, 2), Err(Error::Corrupt(_))));
        assert!(matches!(of(15, 7), Err(Error::Corrupt(_))));
    }

    #[test]
    fn colours_are_as_the_profile_has_them() {
        let of = |profile: u8, text: &str| {
            let data = written(text);
            let mut bits = Bits::new(&data);
            let (own, _) = Sequence::format(&mut bits, profile)?;
            assert!(is_at_end(&mut bits), "{profile}: {text}");
            Ok::<Format, Error>(own)
        };
        // Red, green and blue as they are, which only profiles 1, and 2 with 12 bits, have; nothing else is said of them.
        let plain = "1 8:1 8:13 8:0 0";
        for (profile, before) in [(0, "0 0"), (2, "0 0"), (2, "10 0")] {
            let found = of(profile, &format!("{before} {plain}"));
            assert!(matches!(found, Err(Error::Corrupt(_))), "{profile} {before}");
        }
        for (profile, before, depth) in [(1, "0", 8), (1, "1", 10), (2, "11 0", 12)] {
            let own = of(profile, &format!("{before} {plain}")).unwrap();
            assert_eq!((own.depth, own.halved, own.full), (depth, (false, false), true));
        }
        // The same mixing, or none, with another way to store light: then more is said. It needs all colours there are.
        assert_eq!(of(1, "0 1 8:1 8:1 8:0 1 0").unwrap().halved, (false, false));
        assert!(matches!(of(0, "0 0 1 8:1 8:1 8:0 1 2:0 0"), Err(Error::Corrupt(_))));
        assert_eq!(of(2, "11 0 1 8:1 8:1 8:0 1 0 0").unwrap().halved, (false, false));
        assert!(matches!(of(2, "11 0 1 8:1 8:1 8:0 1 1 0 0"), Err(Error::Corrupt(_))));
        assert_eq!(of(2, "11 0 0 1 1 0 0").unwrap().halved, (true, false));
        assert_eq!(of(2, "0 0 0 0 0").unwrap().halved, (true, false));
        assert_eq!(of(0, "0 1 0 1").unwrap().halved, (true, true));
    }
}
