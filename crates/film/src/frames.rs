//! What frames of sound begin with that say themselves how long they are, for files that have nothing else in them: MPEG's of all three
//! layers, AAC with a head of its own (ADTS), AC-3 and what came after it, and DTS. And AMR, whose frames say so little that only the file's first bytes
//! tell what they are.

use crate::Sound;
use crate::boxes::four;

/// So many bytes of a frame are looked at.
pub(crate) const HEAD: usize = 16;
/// The longest frame that is looked for where it is not known where one begins: a core of DTS. (Of the others none is longer.)
pub(crate) const LONGEST: usize = 1 << 14;
/// So many bytes tell whether frames begin at their first.
pub(crate) const ENOUGH: usize = LONGEST * SEEN + HEAD;
/// So many frames have to follow each other where a file begins; and more where they begin after something else.
const SEEN: usize = 3;
const SEEN_LATER: usize = 5;

/// Thousands of bits a second of MPEG-1's three layers, and of the first and the other two of MPEG-2 (ISO/IEC 11172-3, 2.4.2.3; 13818-3, 2.4.2.3).
const SPEEDS: [[u16; 14]; 5] = [
    [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
    [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];
/// Samples a second of MPEG-1.
const RATES: [u32; 3] = [44_100, 48_000, 32_000];
/// Those of AAC (ISO/IEC 14496-3, table 1.18).
const AAC_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];
/// Channels for each number that ADTS has; 0 is that the sound itself tells.
const AAC_CHANNELS: [u32; 8] = [0, 1, 2, 3, 4, 5, 6, 8];
/// Thousands of bits a second for each two codes of AC-3 (ETSI TS 102 366, table 4.13), its samples a second, and the channels of each mode.
const AC3_SPEEDS: [u32; 19] =
    [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
const AC3_RATES: [u32; 3] = [48_000, 44_100, 32_000];
const AC3_CHANNELS: [u32; 8] = [2, 1, 2, 3, 3, 4, 4, 5];
/// What sound of AAC is like, by what sets its decoder up (ISO/IEC 14496-3, 1.6.2.1): its kind, and then its samples a second and its channels, if they are
/// told by a number.
pub(crate) fn aac(setup: &[u8]) -> Option<Sound> {
    let own = u16::from_be_bytes(*setup.first_chunk()?);
    let rate = of(&AAC_RATES, u32::from(own.wrapping_shr(7) & 15))?;
    let channels = of(&AAC_CHANNELS, u32::from(own.wrapping_shr(3) & 15))?;
    Some(Sound { channels, rate, bits: 0 })
}

/// What a core of DTS begins with, and what follows it if there is more (ETSI TS 102 114, 5.3.1 and 7.4.1).
const DTS: u32 = 0x7FFE_8001;
const DTS_MORE: u32 = 0x6458_2025;
/// Samples a second of a core for each code, 0 for those that none has (table 5-5); and channels of each mode (table 5-4).
const DTS_RATES: [u32; 16] = [
    0, 8_000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000, 96_000,
    192_000,
];
const DTS_CHANNELS: [u32; 16] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 6, 7, 8, 8];
/// What the length of a frame of DTS without a core is counted in (table 7-3).
const DTS_CLOCKS: [u32; 3] = [32_000, 44_100, 48_000];

/// Bytes of a frame of AMR after the first, by its kind (RFC 4867, 5.3; TS 26.101 and 26.201): speech, noise, and nothing. 0xFF for those that nobody has.
const AMR: [u8; 16] = [12, 13, 15, 17, 19, 20, 26, 31, 5, 6, 5, 5, NONE, NONE, NONE, 0];
/// The same of the wide one.
const AMR_WIDE: [u8; 16] = [17, 23, 32, 36, 40, 46, 50, 58, 60, 5, NONE, NONE, NONE, NONE, 0, 0];
/// No frame is of this kind.
const NONE: u8 = 0xFF;
/// What a file of AMR begins with, and of the wide one (RFC 4867, 5.1).
const AMR_MARKS: [(Form, &[u8]); 2] = [(Form::Amr, b"#!AMR\n"), (Form::AmrWide, b"#!AMR-WB\n")];

/// Whose frames they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Mpeg,
    Adts,
    Ac3,
    Dts,
    /// Without a core.
    DtsMore,
    Amr,
    AmrWide,
}

/// What a frame says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) codec: [u8; 4],
    pub(crate) size: u32,
    /// How many samples each channel has.
    pub(crate) moments: u32,
    pub(crate) rate: u32,
    pub(crate) channels: u32,
    /// It belongs to the frame before it.
    pub(crate) is_more: bool,
    /// Its number among those of a frame, if a frame can begin with another than 0.
    number: Option<u32>,
    /// What no frame of a file has otherwise than the others, with its rate.
    kind: u8,
}

impl Head {
    /// Whether one can follow the other in a file.
    pub(crate) fn is_like(&self, own: &Self) -> bool {
        self.is_more || own.is_more || (self.rate, self.kind) == (own.rate, own.kind)
    }

    /// The same in a file that begins with some frame: one of its number is the first of a frame as well. (Such sound was to be heard with
    /// that of another stream, which has the numbers before.)
    pub(crate) fn among(self, first: &Self) -> Self {
        let is_first = self.number.is_some() && self.number == first.number;
        Self { is_more: self.is_more && !is_first, ..self }
    }
}

/// The 64 bits from this byte on.
fn all(own: &[u8], at: usize) -> Option<u64> {
    own.get(at..)?.first_chunk().map(|own| u64::from_be_bytes(*own))
}

/// So many bits of these, up to 32, after so many others.
pub(crate) fn part(own: u64, from: u32, count: u32) -> u32 {
    let own = own.wrapping_shl(from).wrapping_shr(64u32.wrapping_sub(count));
    u32::try_from(own).unwrap_or(0)
}

fn of<T: Copy>(table: &[T], own: u32) -> Option<T> {
    table.get(usize::try_from(own).ok()?).copied()
}

fn mpeg(own: &[u8]) -> Option<Head> {
    let own = four(own, 0)?;
    let bits = |from: u32, count: u32| part(u64::from(own).wrapping_shl(32), from, count);
    if bits(0, 11) != 0x7FF {
        return None;
    }
    // (1 is none; the first is called MPEG-2.5.)
    let halves = match bits(11, 2) {
        0 => 2,
        2 => 1,
        3 => 0u32,
        _ => return None,
    };
    let layer = 4u32.wrapping_sub(bits(13, 2));
    let table = match (halves, layer) {
        (_, 4) => return None,
        (0, own) => own.wrapping_sub(1),
        (_, 1) => 3,
        _ => 4,
    };
    let speed = u32::from(of(&of(&SPEEDS, table)?, bits(16, 4).checked_sub(1)?)?);
    let rate = of(&RATES, bits(20, 2))?.wrapping_shr(halves);
    let padding = bits(22, 1);
    // How many samples there are, and how many bytes are counted at once.
    let (moments, unit) = match layer {
        1 => (384u32, 4),
        3 if halves > 0 => (576, 1),
        _ => (1152, 1),
    };
    let bytes = moments.wrapping_mul(125).wrapping_mul(speed);
    let units = bytes.checked_div(rate.wrapping_mul(unit))?;
    Some(Head {
        codec: *b"mpga",
        size: units.wrapping_add(padding).wrapping_mul(unit),
        moments,
        rate,
        channels: if bits(24, 2) == 3 { 1 } else { 2 },
        is_more: false,
        number: None,
        kind: u8::try_from(layer).unwrap_or(0),
    })
}

fn adts(own: &[u8]) -> Option<Head> {
    let own = all(own, 0)?;
    // (Twelve 1, a bit of no matter, and two 0.)
    if part(own, 0, 12) != 0xFFF || part(own, 13, 2) != 0 {
        return None;
    }
    let size = part(own, 30, 13);
    // (Its head has 7 bytes, or 9 with a sum.)
    let least = if part(own, 15, 1) == 1 { 7 } else { 9 };
    (size > least).then_some(Head {
        codec: *b"adts",
        size,
        moments: part(own, 54, 2).wrapping_add(1).wrapping_mul(1024),
        rate: of(&AAC_RATES, part(own, 18, 4))?,
        channels: of(&AAC_CHANNELS, part(own, 23, 3))?,
        is_more: false,
        number: None,
        kind: u8::try_from(part(own, 16, 2)).unwrap_or(0),
    })
}

fn ac3(own: &[u8]) -> Option<Head> {
    let own = all(own, 0)?;
    if part(own, 0, 16) != 0x0B77 {
        return None;
    }
    // (The version is at the same place in both.)
    let (code, version) = (part(own, 32, 2), part(own, 40, 5));
    if version <= 8 {
        let (rate, size) = (of(&AC3_RATES, code)?, part(own, 34, 6));
        let speed = of(&AC3_SPEEDS, size.wrapping_shr(1))?;
        let words = match code {
            0 => speed.wrapping_mul(2),
            // (96,000 / 44,100, and every other one has a word more.)
            1 => speed.wrapping_mul(320).wrapping_div(147).wrapping_add(size & 1),
            _ => speed.wrapping_mul(3),
        };
        let mode = part(own, 48, 3);
        // Levels of the centre, of those behind, and of two that have more in them.
        let has_centre = mode & 1 == 1 && mode != 1;
        let levels = [has_centre, mode & 4 > 0, mode == 2];
        let skip = levels.iter().fold(0, |all: u32, own| all.wrapping_add(u32::from(*own)));
        let low = part(own, skip.wrapping_mul(2).wrapping_add(51), 1);
        return Some(Head {
            codec: *b"ac-3",
            size: words.wrapping_mul(2),
            moments: 1536,
            rate,
            channels: of(&AC3_CHANNELS, mode)?.wrapping_add(low),
            is_more: false,
            number: None,
            kind: 0,
        });
    }
    if !(11..=16).contains(&version) {
        return None;
    }
    let (kind, number) = (part(own, 16, 2), part(own, 18, 3));
    let second = part(own, 34, 2);
    let (rate, blocks) = if code == 3 {
        (of(&AC3_RATES, second)?.wrapping_shr(1), 6)
    } else {
        (of(&AC3_RATES, code)?, if second == 3 { 6 } else { second.wrapping_add(1) })
    };
    let size = part(own, 21, 11).wrapping_add(1).wrapping_mul(2);
    (kind < 3 && size > 8).then_some(Head {
        codec: *b"ec-3",
        size,
        moments: blocks.wrapping_mul(256),
        rate,
        channels: of(&AC3_CHANNELS, part(own, 36, 3))?.wrapping_add(part(own, 39, 1)),
        // (More channels, or another programme.)
        is_more: kind == 1 || number > 0,
        number: None,
        kind: 0,
    })
}

fn dts(own: &[u8]) -> Option<Head> {
    if four(own, 0)? != DTS {
        return None;
    }
    let own = all(own, 4)?;
    let (blocks, size) = (part(own, 7, 7).wrapping_add(1), part(own, 14, 14).wrapping_add(1));
    let rate = of(&DTS_RATES, part(own, 34, 4)).filter(|own| *own > 0)?;
    let channels = of(&DTS_CHANNELS, part(own, 28, 6)).unwrap_or(0);
    let low = u32::from(matches!(part(own, 53, 2), 1 | 2));
    (blocks >= 6 && size >= 96).then_some(Head {
        codec: *b"dtsc",
        size,
        moments: blocks.wrapping_mul(32),
        rate,
        channels: channels.wrapping_add(low),
        is_more: false,
        number: None,
        kind: 0,
    })
}

fn dts_more(own: &[u8], is_alone: bool) -> Option<Head> {
    if four(own, 0)? != DTS_MORE {
        return None;
    }
    let own = all(own, 5)?;
    let (head, long) = if part(own, 2, 1) == 1 { (12, 20) } else { (8, 16) };
    let after = 3u32.wrapping_add(head).wrapping_add(long);
    // (What follows begins at a multiple of four bytes.)
    let size = part(own, 3u32.wrapping_add(head), long).wrapping_add(4) & !3;
    let first = part(own, 3, head).wrapping_add(1);
    let is_more = !is_alone || part(own, 0, 2) > 0;
    let is_told = part(own, after, 1) == 1;
    let own = Head {
        codec: *b"dtsc",
        size,
        moments: if is_told {
            part(own, after.wrapping_add(3), 3).wrapping_add(1).wrapping_mul(512)
        } else {
            0
        },
        rate: of(&DTS_CLOCKS, part(own, after.wrapping_add(1), 2)).unwrap_or(0),
        channels: 0,
        is_more,
        number: is_alone.then(|| part(own, 0, 2)),
        kind: is_told.into(),
    };
    // (One that begins a frame has to say how long that is.)
    (size > first && (is_more || is_told && own.rate != 0)).then_some(own)
}

/// (The first byte has the kind, one bit for whether it is whole, and three that are 0.)
fn amr(own: &[u8], is_wide: bool) -> Option<Head> {
    let first = *own.first()?;
    let kind = usize::from(first.wrapping_shr(3) & 15);
    let long = if is_wide { &AMR_WIDE } else { &AMR }.get(kind).filter(|own| **own != NONE)?;
    (first & 0x83 == 0).then_some(Head {
        codec: if is_wide { *b"sawb" } else { *b"samr" },
        size: u32::from(*long).wrapping_add(1),
        moments: if is_wide { 320 } else { 160 },
        rate: if is_wide { 16_000 } else { 8_000 },
        channels: 1,
        is_more: false,
        number: None,
        kind: 0,
    })
}

impl Form {
    /// Those that can be told by their frames.
    const ALL: [Self; 5] = [Self::Mpeg, Self::Adts, Self::Ac3, Self::Dts, Self::DtsMore];

    /// What the frame says that these begin with; `None` if they begin with none.
    pub(crate) fn read(self, own: &[u8]) -> Option<Head> {
        let own = own.get(..HEAD).unwrap_or(own);
        match self {
            Self::Mpeg => mpeg(own),
            Self::Adts => adts(own),
            Self::Ac3 => ac3(own),
            Self::Dts => dts(own).or_else(|| dts_more(own, false)),
            Self::DtsMore => dts_more(own, true),
            Self::Amr | Self::AmrWide => amr(own, self == Self::AmrWide),
        }
    }

    /// Whether so many frames follow each other from here on, or fewer up to the very end if `is_all` that there is.
    fn is_here(self, own: &[u8], count: usize, is_all: bool) -> bool {
        let first = self.read(own).map(|own| own.among(&own));
        let Some(first) = first.filter(|own| !own.is_more && own.moments > 0 && own.rate > 0)
        else {
            return false;
        };
        let mut rest = own;
        for _ in 0..count {
            let head = self.read(rest).map(|own| own.among(&first));
            // (One with a lower number would be the first of a frame, and this the rest of one.)
            let Some(head) = head.filter(|own| own.is_like(&first) && own.number >= first.number)
            else {
                return false;
            };
            let after = usize::try_from(head.size).ok().and_then(|size| rest.get(size..));
            let Some(after) = after else { return false };
            if after.is_empty() {
                return is_all;
            }
            rest = after;
        }
        true
    }

    /// What frames these are, and where the first begins.
    pub(crate) fn find(own: &[u8], is_all: bool) -> Option<(Self, usize)> {
        if let Some((form, mark)) = AMR_MARKS.iter().find(|mark| own.starts_with(mark.1)) {
            return Some((*form, mark.len()));
        }
        let here = Self::ALL.into_iter().find(|form| form.is_here(own, SEEN, is_all));
        if let Some(form) = here {
            return Some((form, 0));
        }
        for form in Self::ALL {
            if let Some(at) = form.next(own, own.len(), |own| form.is_here(own, SEEN_LATER, false))
            {
                return Some((form, at));
            }
        }
        None
    }

    /// The first place, of so many, where frames begin and `is_one` says so.
    fn next(self, own: &[u8], most: usize, is_one: impl Fn(&[u8]) -> bool) -> Option<usize> {
        let first = match self {
            Self::Mpeg | Self::Adts => Some(0xFF),
            Self::Ac3 => Some(0x0B),
            Self::Dts => Some(0x7F),
            Self::DtsMore => Some(0x64),
            Self::Amr | Self::AmrWide => None,
        };
        let mut all = own.iter().take(most).zip(0..usize::MAX);
        all.find(|(byte, at)| {
            first.is_none_or(|first| **byte == first) && own.get(*at..).is_some_and(&is_one)
        })
        .map(|own| own.1)
    }

    /// The next place, of so many, where a frame begins like this one, and another after it; or where others begin, as in what was joined
    /// from pieces with rates of their own.
    pub(crate) fn again(
        self,
        own: &[u8],
        most: usize,
        first: &Head,
        is_all: bool,
    ) -> Option<usize> {
        self.next(own, most, |own| {
            let head = self.read(own).map(|own| own.among(first));
            let head = head.filter(|own| own.is_like(first) && !own.is_more);
            let size = head.and_then(|own| usize::try_from(own.size).ok());
            let after = size.filter(|own| *own <= LONGEST).and_then(|size| own.get(size..));
            after.is_some_and(|after| {
                is_all && after.is_empty() || self.read(after).is_some_and(|own| own.is_like(first))
            }) || {
                let all = own.get(..ENOUGH).unwrap_or(own);
                self.is_here(all, SEEN, is_all && all.len() == own.len())
            }
        })
    }
}
