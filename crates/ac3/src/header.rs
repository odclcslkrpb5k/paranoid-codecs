//! What comes before the sound of each frame (ETSI TS 102 366, 4.3 and E.1.2): how long it is, which speakers it is for, and how it is
//! meant to be mixed.

use crate::bits::Bits;

/// So many bytes are enough to know what a frame is and how long: with all that can come before it, the last bit is in the seventh.
pub(crate) const HEADER: usize = 7;
/// What every frame begins with.
const SYNC: [u8; 2] = [0x0B, 0x77];
/// Thousands of bits a second for each two codes of AC-3 (Table 4.13).
const SPEEDS: [u16; 19] =
    [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
/// Samples a second for each code (Table E.1.2).
const RATES: [u32; 3] = [48_000, 44_100, 32_000];
/// The last version of AC-3 that is read, and the first and the last of Enhanced AC-3 (E.1.3.1.6).
const VERSIONS: (u8, u8, u8) = (8, 11, 16);
/// Blocks of a frame at the most.
pub(crate) const BLOCKS: usize = 6;
/// Channels of a frame at the most, that for low sounds being the last.
pub(crate) const CHANNELS: usize = 6;

/// How loud a sound for many speakers' centre is in one for two (Tables 4.4 and D.1.6).
const THIRD: f32 = std::f32::consts::FRAC_1_SQRT_2;
const FOURTH: f32 = 0.594_603_54;
/// That for each code of Enhanced AC-3, whose surround has none before the fourth (Tables D.1.2 and D.1.3).
const LEVELS: [f32; 8] =
    [std::f32::consts::SQRT_2, 1.189_207_1, 1.0, 0.840_896_4, THIRD, FOURTH, 0.5, 0.0];

/// Where a channel's speaker is. They are in the order in which players and files have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Left,
    Right,
    Center,
    /// Low sounds only: the ".1" of 5.1.
    Low,
    BackLeft,
    BackRight,
    /// Between the left one and the centre.
    LeftOfCenter,
    RightOfCenter,
    BackCenter,
    SideLeft,
    SideRight,
    /// Above the listener.
    Top,
    TopFrontLeft,
    TopFrontCenter,
    TopFrontRight,
    TopSideLeft,
    TopSideRight,
    WideLeft,
    WideRight,
    /// Of the side, where a side has several.
    DirectLeft,
    DirectRight,
    /// A second one for low sounds.
    SecondLow,
}

/// How many places there are.
pub(crate) const PLACES: usize = 22;

/// Those of each mode, in the order in which the channels are stored (Table 4.3). The first has two programmes of one channel each.
const MODES: [&[Place]; 8] = [
    &[Place::Left, Place::Right],
    &[Place::Center],
    &[Place::Left, Place::Right],
    &[Place::Left, Place::Center, Place::Right],
    &[Place::Left, Place::Right, Place::BackCenter],
    &[Place::Left, Place::Center, Place::Right, Place::BackCenter],
    &[Place::Left, Place::Right, Place::SideLeft, Place::SideRight],
    &[Place::Left, Place::Center, Place::Right, Place::SideLeft, Place::SideRight],
];

/// Those of each bit of a map, the first being the highest (Table E.1.4).
const MAP: [&[Place]; 16] = [
    &[Place::Left],
    &[Place::Center],
    &[Place::Right],
    &[Place::SideLeft],
    &[Place::SideRight],
    &[Place::LeftOfCenter, Place::RightOfCenter],
    &[Place::BackLeft, Place::BackRight],
    &[Place::BackCenter],
    &[Place::Top],
    &[Place::DirectLeft, Place::DirectRight],
    &[Place::WideLeft, Place::WideRight],
    &[Place::TopFrontLeft, Place::TopFrontRight],
    &[Place::TopFrontCenter],
    &[Place::TopSideLeft, Place::TopSideRight],
    &[Place::SecondLow],
    &[Place::Low],
];

/// What a frame is of its stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// The first programme, or all there is.
    Main,
    /// More channels for the programme before it.
    More,
    /// Another programme.
    Other,
}

#[derive(Clone, Copy, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "as many flags as the header has")]
pub(crate) struct Header {
    /// Bytes of the frame, with these.
    pub(crate) size: usize,
    /// Samples a second of each channel.
    pub(crate) rate: u32,
    /// The code of the rate, or of twice the rate if it is half of one.
    pub(crate) code: usize,
    pub(crate) is_half: bool,
    /// How many times 256 samples there are.
    pub(crate) blocks: usize,
    /// The code of its channels: 0 is for two programmes.
    pub(crate) mode: usize,
    /// It has a channel for low sounds.
    pub(crate) has_low: bool,
    pub(crate) is_enhanced: bool,
    pub(crate) role: Role,
    /// Of a stream on its own that was not AC-3 before: it has some numbers more, for those who make AC-3 of it.
    pub(crate) is_first_kind: bool,
}

impl Header {
    /// `None` if these are none.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.get(..HEADER)?;
        if !bytes.starts_with(&SYNC) {
            return None;
        }
        // (The version is at the same place in both.)
        let version = bytes.get(5)?.wrapping_shr(3);
        let (plain, first, last) = VERSIONS;
        if version <= plain {
            Self::plain(bytes)
        } else if (first..=last).contains(&version) {
            Self::enhanced(bytes)
        } else {
            None
        }
    }

    fn plain(bytes: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(bytes);
        bits.skip(32);
        let code = bits.count(2);
        let rate = *RATES.get(code)?;
        let size = bits.count(6);
        let speed = usize::from(*SPEEDS.get(size.wrapping_shr(1))?);
        let words = match code {
            0 => speed.saturating_mul(2),
            // (96,000 / 44,100, and every other one has a word more.)
            1 => speed.saturating_mul(320).checked_div(147).unwrap_or(0).saturating_add(size & 1),
            _ => speed.saturating_mul(3),
        };
        bits.skip(8);
        let mode = bits.count(3);
        let is_two = mode == 2;
        bits.skip(if is_two { 2 } else { levels(mode).saturating_mul(2) });
        Some(Self {
            size: words.saturating_mul(2),
            rate,
            code,
            is_half: false,
            blocks: BLOCKS,
            mode,
            has_low: bits.flag(),
            is_enhanced: false,
            role: Role::Main,
            is_first_kind: false,
        })
    }

    fn enhanced(bytes: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(bytes);
        bits.skip(16);
        let kind = bits.read(2);
        let number = bits.read(3);
        let size = bits.count(11).saturating_add(1).saturating_mul(2);
        let code = bits.count(2);
        let second = bits.count(2);
        // (Half of a rate is in the place of how many blocks there are, of which there are always six then.)
        let (code, is_half) = if code == 3 { (second, true) } else { (code, false) };
        let blocks = match second {
            own @ 0..=2 if !is_half => own.saturating_add(1),
            _ => BLOCKS,
        };
        let rate = RATES.get(code)?.wrapping_shr(u32::from(is_half));
        let role = match (kind, number) {
            (0 | 2, 0) => Role::Main,
            (0 | 2, _) => Role::Other,
            (1, _) => Role::More,
            _ => return None,
        };
        let mode = bits.count(3);
        let has_low = bits.flag();
        Some(Self {
            size,
            rate,
            code,
            is_half,
            blocks,
            mode,
            has_low,
            is_enhanced: true,
            role,
            is_first_kind: kind == 0,
        })
        .filter(|own| own.size > HEADER)
    }

    /// How many channels it has but that for low sounds.
    pub(crate) fn full(&self) -> usize {
        MODES.get(self.mode).map_or(0, |own| own.len())
    }

    /// Places of its channels, in the order in which they are stored, by a map if it has one that fits.
    pub(crate) fn places(&self, map: Option<u16>) -> impl Iterator<Item = Place> + Clone {
        let own = map.unwrap_or(0);
        let mapped = MAP
            .iter()
            .zip(0u32..)
            .filter(move |(_, at)| own.wrapping_shl(*at) & 0x8000 != 0)
            .flat_map(|(own, _)| own.iter().copied());
        let low = self.has_low.then_some(Place::Low);
        let count = self.full().saturating_add(usize::from(self.has_low));
        let is_mapped = map.is_some() && mapped.clone().map(|_| 1usize).sum::<usize>() == count;
        let mode = MODES.get(self.mode).copied().unwrap_or_default();
        let all = mode.iter().copied().chain(low).filter(move |_| !is_mapped);
        mapped.filter(move |_| is_mapped).chain(all)
    }
}

/// How many of the centre and the surround a mode has: AC-3 has a level for each.
fn levels(mode: usize) -> usize {
    usize::from(has_center(mode)).saturating_add(usize::from(mode & 4 != 0))
}

/// Whether there is a centre with others beside it.
fn has_center(mode: usize) -> bool {
    mode & 1 != 0 && mode > 1
}

/// The rest of what comes before the sound.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Info {
    /// How far below the loudest that can be speech is, in dB, from 1 to 31.
    pub(crate) speech: u8,
    /// How loud the centre and the surround are in two channels.
    pub(crate) center: f32,
    pub(crate) surround: f32,
    /// Which places the channels have.
    pub(crate) map: Option<u16>,
}

impl Info {
    /// Leaves the bits where the sound begins.
    pub(crate) fn read(header: &Header, bits: &mut Bits<'_>) -> Self {
        let mut own = Self { speech: 31, center: THIRD, surround: THIRD, map: None };
        if header.is_enhanced {
            own.enhanced(header, bits);
        } else {
            own.plain(header.mode, bits);
        }
        // (0 means 31.)
        if own.speech == 0 {
            own.speech = 31;
        }
        let is_more = bits.flag();
        if is_more {
            let bytes = bits.count(6);
            bits.skip(bytes.saturating_add(1).saturating_mul(8));
        }
        own
    }

    fn plain(&mut self, mode: usize, bits: &mut Bits<'_>) {
        bits.skip(40);
        let version = bits.read(5);
        bits.skip(6);
        if has_center(mode) {
            self.center = match bits.read(2) {
                0 => THIRD,
                2 => 0.5,
                _ => FOURTH,
            };
        }
        if mode & 4 != 0 {
            self.surround = match bits.read(2) {
                0 => THIRD,
                2 => 0.0,
                _ => 0.5,
            };
        }
        if mode == 2 {
            bits.skip(2);
        }
        bits.skip(1);
        self.speech = bits.small(5);
        for programme in 0..if mode == 0 { 2 } else { 1 } {
            if programme == 1 {
                bits.skip(5);
            }
            // How loud it is for those who hear it at night; in which language it is; how it was made.
            for long in [8, 8, 7] {
                skip_if_told(bits, long);
            }
        }
        bits.skip(2);
        let first = bits.flag().then(|| bits.read(14));
        // (In version 6 what was meant for a time says how it is mixed.)
        if let Some(own) = first.filter(|_| version == 6) {
            self.center = level(own.wrapping_shr(3), 0);
            self.surround = level(own, 3);
        }
        skip_if_told(bits, 14);
    }

    fn enhanced(&mut self, header: &Header, bits: &mut Bits<'_>) {
        let mode = header.mode;
        bits.skip(45);
        self.speech = bits.small(5);
        skip_if_told(bits, 8);
        if mode == 0 {
            bits.skip(5);
            skip_if_told(bits, 8);
        }
        if header.role == Role::More && bits.flag() {
            self.map = Some(bits.read(16));
        }
        if bits.flag() {
            self.mixing(header, bits);
        }
        if bits.flag() {
            // (What the programme is, and whose.)
            bits.skip(5);
            bits.skip(match mode {
                2 => 4,
                6.. => 2,
                _ => 0,
            });
            for _ in 0..if mode == 0 { 2 } else { 1 } {
                skip_if_told(bits, 8);
            }
            bits.skip(usize::from(!header.is_half));
        }
        if header.is_first_kind && header.blocks != BLOCKS {
            bits.skip(1);
        }
        // (It was AC-3 before.)
        if header.role != Role::More && !header.is_first_kind {
            let is_first = header.blocks == BLOCKS || bits.flag();
            bits.skip(if is_first { 6 } else { 0 });
        }
    }

    fn mixing(&mut self, header: &Header, bits: &mut Bits<'_>) {
        let mode = header.mode;
        bits.skip(if mode > 2 { 2 } else { 0 });
        if has_center(mode) {
            bits.skip(3);
            self.center = level(bits.read(3), 0);
        }
        if mode & 4 != 0 {
            bits.skip(3);
            self.surround = level(bits.read(3), 3);
        }
        if header.has_low {
            skip_if_told(bits, 5);
        }
        if !header.is_first_kind {
            return;
        }
        let programmes = if mode == 0 { 2 } else { 1 };
        for _ in 0..programmes {
            skip_if_told(bits, 6);
        }
        skip_if_told(bits, 6);
        match bits.read(2) {
            0 => {}
            1 => bits.skip(5),
            2 => bits.skip(12),
            _ => {
                let bytes = bits.count(5);
                bits.skip(bytes.saturating_add(2).saturating_mul(8));
            }
        }
        if mode < 2 {
            for _ in 0..programmes {
                skip_if_told(bits, 14);
            }
        }
        if bits.flag() {
            if header.blocks == 1 {
                bits.skip(5);
            } else {
                for _ in 0..header.blocks {
                    skip_if_told(bits, 5);
                }
            }
        }
    }
}

/// The level of a code of three bits; codes below the first that there is mean that one.
fn level(code: u16, first: u16) -> f32 {
    LEVELS.get(usize::from((code & 7).max(first))).copied().unwrap_or(THIRD)
}

/// So many bits that are not of use here, if a bit says that they are there.
fn skip_if_told(bits: &mut Bits<'_>, long: usize) {
    if bits.flag() {
        bits.skip(long);
    }
}
