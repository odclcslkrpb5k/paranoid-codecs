//! What is said before a frame's samples (RFC 9639, 9.1), and before all frames (8.2).

/// What a file says of all its sound (`STREAMINFO`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// The fewest samples of each channel that a frame has, but for the last, and the most.
    pub sizes: (u32, u32),
    /// Samples a second.
    pub rate: u32,
    pub channels: usize,
    /// Bits a sample.
    pub depth: u32,
    /// Samples of each channel in all, if that is known.
    pub samples: Option<u64>,
}

/// How long the block is that has it.
const INFO: usize = 34;

impl Info {
    /// Of a file's first bytes, as they are in Matroska too (`fLaC`); or of what is in the `dfLa` of an MP4; or of the block alone.
    pub(crate) fn read(own: &[u8]) -> Option<Self> {
        let blocks = match own.strip_prefix(b"fLaC") {
            Some(blocks) => Some(blocks),
            // (A version and flags are 0 there, and the block's kind too.)
            None if own.len() > INFO => own.strip_prefix(&[0; 4]),
            None => None,
        };
        let own = match blocks {
            Some(mut blocks) => loop {
                let ([kind, a, b, c], own) = blocks.split_first_chunk::<4>()?;
                // (It has to be the first, and nearly always is: its kind is 0, or 128 if it is the last too.)
                if kind.trailing_zeros() >= 7 {
                    break own;
                }
                let long = usize::try_from(u32::from_be_bytes([0, *a, *b, *c])).ok()?;
                blocks = own.get(long..)?;
            },
            None => own,
        };
        let own = own.first_chunk::<INFO>()?;
        let [s0, s1, l0, l1, _, _, _, _, _, _, rest @ ..] = *own;
        let all = u64::from_be_bytes(*rest.first_chunk::<8>()?);
        let part =
            |from: u32, bits: u32| all.wrapping_shr(from) & 1u64.wrapping_shl(bits).wrapping_sub(1);
        let small = |own: u64| u32::try_from(own).unwrap_or(0);
        let samples = part(0, 36);
        let own = Self {
            sizes: (u16::from_be_bytes([s0, s1]).into(), u16::from_be_bytes([l0, l1]).into()),
            rate: small(part(44, 20)),
            channels: usize::try_from(part(41, 3)).unwrap_or(0).wrapping_add(1),
            depth: small(part(36, 5)).wrapping_add(1),
            samples: (samples > 0).then_some(samples),
        };
        (own.depth >= 4).then_some(own)
    }
}

/// How two channels are stored (4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pair {
    Apart,
    /// The left one, and by how much it is above the right.
    LeftSide,
    /// The same, and the right one.
    SideRight,
    /// Their mean, and the same.
    MiddleSide,
}

/// What a frame begins with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    /// Samples of each channel.
    pub(crate) count: usize,
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    pub(crate) pair: Pair,
    pub(crate) depth: u32,
    /// Its number, and whether that is of its first sample and not of itself.
    pub(crate) number: u64,
    pub(crate) is_sample: bool,
    /// How many bytes this is.
    pub(crate) long: usize,
}

/// A checksum of 8 bits (9.1.8).
fn sum(own: &[u8]) -> u8 {
    own.iter().fold(0, |sum, own| {
        (0..8).fold(sum ^ own, |sum: u8, _| {
            sum.wrapping_shl(1) ^ if sum & 0x80 > 0 { 0x07 } else { 0 }
        })
    })
}

/// Bytes of a header, one after the other.
struct Bytes<'a> {
    own: &'a [u8],
    at: usize,
}

impl Bytes<'_> {
    fn next(&mut self) -> Option<u8> {
        let own = self.own.get(self.at).copied()?;
        self.at = self.at.wrapping_add(1);
        Some(own)
    }

    fn two(&mut self) -> Option<u32> {
        Some(u16::from_be_bytes([self.next()?, self.next()?]).into())
    }

    /// (9.1.5)
    fn number(&mut self) -> Option<u64> {
        let first = self.next()?;
        let more = match first.leading_ones() {
            0 => return Some(first.into()),
            own @ 2..=7 => own.wrapping_sub(1),
            _ => return None,
        };
        let mut all = u64::from(first & 0x3Fu8.wrapping_shr(more));
        for _ in 0..more {
            let own = self.next()?;
            if own & 0xC0 != 0x80 {
                return None;
            }
            all = all.wrapping_shl(6) | u64::from(own & 0x3F);
        }
        Some(all)
    }
}

impl Head {
    /// `None` if there is no frame. What it does not say is as in `info`.
    pub(crate) fn read(own: &[u8], info: Option<&Info>) -> Option<Self> {
        let mut bytes = Bytes { own, at: 0 };
        let [first, second, sizes, kinds] =
            [bytes.next()?, bytes.next()?, bytes.next()?, bytes.next()?];
        if first != 0xFF || second & 0xFE != 0xF8 || kinds & 1 != 0 {
            return None;
        }
        let number = bytes.number()?;
        let count = match sizes.wrapping_shr(4) {
            0 => return None,
            1 => 192,
            own @ 2..=5 => 144u32.wrapping_shl(own.into()),
            6 => u32::from(bytes.next()?).wrapping_add(1),
            7 => bytes.two()?.wrapping_add(1),
            own => 1u32.wrapping_shl(own.into()),
        };
        let rate = match sizes & 15 {
            0 => info?.rate,
            1 => 88_200,
            2 => 176_400,
            3 => 192_000,
            4 => 8_000,
            5 => 16_000,
            6 => 22_050,
            7 => 24_000,
            8 => 32_000,
            9 => 44_100,
            10 => 48_000,
            11 => 96_000,
            12 => u32::from(bytes.next()?).wrapping_mul(1000),
            13 => bytes.two()?,
            14 => bytes.two()?.wrapping_mul(10),
            _ => return None,
        };
        let (channels, pair) = match kinds.wrapping_shr(4) {
            own @ 0..=7 => (usize::from(own).wrapping_add(1), Pair::Apart),
            8 => (2, Pair::LeftSide),
            9 => (2, Pair::SideRight),
            10 => (2, Pair::MiddleSide),
            _ => return None,
        };
        let depth = match kinds.wrapping_shr(1) & 7 {
            0 => info?.depth,
            1 => 8,
            2 => 12,
            4 => 16,
            5 => 20,
            6 => 24,
            7 => 32,
            _ => return None,
        };
        let is_sum = sum(own.get(..bytes.at)?) == bytes.next()?;
        // (Where that is right and the file says otherwise of all frames, the frame is believed: there are streams that change on the way.)
        is_sum.then_some(Self {
            count: usize::try_from(count).ok()?,
            rate,
            channels,
            pair,
            depth,
            number,
            // (Files from before 2007 have no such flag: they have frames of more than one size.)
            is_sample: second & 1 == 1 || info.is_some_and(|own| own.sizes.0 != own.sizes.1),
            long: bytes.at,
        })
    }
}
