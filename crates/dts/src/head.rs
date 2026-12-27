//! The head of a frame of the core (5.4).

use crate::bits::Bits;

/// What a frame of the core begins with.
pub(crate) const MARK: u32 = 0x7FFE_8001;
/// Bytes of a frame at the least (`FSIZE`).
const LEAST: usize = 96;
/// Numbers of each band that a frame has at the least (`NBLKS`).
const LEAST_TIMES: usize = 6;
/// Numbers of each band that come together: a frame has some of these, unless it is the last one before a film's end.
pub(crate) const EIGHT: usize = 8;

/// Samples a second, by `SFREQ` (table 5-5). 0 is not allowed.
const RATES: [u32; 16] =
    [0, 8000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000, 0, 0];

/// `RATE` of sound with finer steps (5.6).
const FINE: u32 = 31;

/// Kinds of frames with the channels of the core alone (`AMODE`, table 5-4): 10 and above have more than five of them.
const MODES: usize = 10;

/// What more a frame has after its own sound (`EXT_AUDIO_ID`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Inner {
    /// One channel behind the listener (XCH).
    Center,
    /// Sound of twice as many samples a second (X96).
    Higher,
    /// More channels (XXCH).
    Channels,
}

#[expect(clippy::struct_excessive_bools, reason = "each is a bit of the stream")]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    /// Numbers of each band; each makes 32 samples.
    pub(crate) times: usize,
    /// Bytes of the frame.
    pub(crate) size: usize,
    pub(crate) mode: usize,
    pub(crate) rate: u32,
    pub(crate) is_fine: bool,
    pub(crate) has_sums: bool,
    pub(crate) has_range: bool,
    pub(crate) has_time: bool,
    pub(crate) more: Option<Inner>,
    /// Two bytes after every eight numbers are 1, not only after each part.
    pub(crate) has_marks: bool,
    /// How many times two numbers the low channel has for eight of the others; 0 if there is none.
    pub(crate) low: usize,
    /// What is foretold goes on from the frame before.
    pub(crate) goes_on: bool,
    pub(crate) is_exact: bool,
    /// The channel behind is in the two at the sides as well.
    pub(crate) is_mixed: bool,
    /// The first of two is their sum, and the second how much more the left one is.
    pub(crate) is_front_sum: bool,
    pub(crate) is_side_sum: bool,
}

impl Head {
    /// Reads the head, or returns `None` if there is none that can be right.
    pub(crate) fn read(bits: &mut Bits<'_>) -> Option<Self> {
        if bits.read(32) != MARK {
            return None;
        }
        // (Of the last frame before a film's end fewer than 32 samples can count. No stream is known that has one.)
        bits.skip(1);
        let short = bits.read(5);
        let has_sums = bits.flag();
        let times = bits.count(7).wrapping_add(1);
        let size = bits.count(14).wrapping_add(1);
        let mode = bits.count(6);
        let rate = RATES.get(bits.count(4)).copied().unwrap_or(0);
        let is_fine = bits.read(5) == FINE;
        // (A bit that is always 0.)
        let is_wrong = bits.flag();
        let has_range = bits.flag();
        let has_time = bits.flag();
        // Notes, which come after the sound, and how loud it was made for discs.
        bits.skip(2);
        let after = match bits.read(3) {
            0 => Some(Inner::Center),
            2 => Some(Inner::Higher),
            6 => Some(Inner::Channels),
            _ => None,
        };
        let after = after.filter(|_| bits.flag());
        Self {
            times,
            size,
            mode,
            rate,
            is_fine,
            has_sums,
            has_range,
            has_time,
            more: after,
            has_marks: bits.flag(),
            low: bits.count(2),
            goes_on: bits.flag(),
            is_exact: false,
            is_mixed: false,
            is_front_sum: false,
            is_side_sum: false,
        }
        .rest(bits)
        .filter(|own| {
            let is_whole =
                short == 31 && own.times >= LEAST_TIMES && own.times.is_multiple_of(EIGHT);
            is_whole && !is_wrong && own.size >= LEAST && own.mode < MODES && own.rate > 0
        })
    }

    fn rest(mut self, bits: &mut Bits<'_>) -> Option<Self> {
        if self.has_sums {
            bits.skip(16);
        }
        self.is_exact = bits.flag();
        // Who wrote it, and whether it may be copied.
        bits.skip(6);
        // How many bits its samples had once: 16, 20 or 24.
        let depth = bits.read(3);
        self.is_mixed = depth & 1 == 1;
        self.is_front_sum = bits.flag();
        self.is_side_sum = bits.flag();
        // How loud speech is.
        bits.skip(4);
        (!bits.is_over() && self.low < 3 && depth != 4 && depth != 7).then_some(self)
    }
}
