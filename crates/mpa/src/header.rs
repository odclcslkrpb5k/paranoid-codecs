//! What the four bytes before each frame say (ISO/IEC 11172-3, 2.4.1.3; ISO/IEC 13818-3, 2.4.2.3).

/// How many bytes a header has.
pub(crate) const HEADER: usize = 4;

/// Thousands of bits a second for each code from 1 on, of layer I and of the others: in MPEG-1, and with the lower rates of MPEG-2.
const RATES: [[u16; 14]; 4] = [
    [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];
/// And of layer III in MPEG-1, which has rates of its own.
const THIRD: [u16; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
/// Samples a second, in MPEG-1; those of MPEG-2 are half of them, and a fourth of them came later.
const SAMPLES: [u32; 3] = [44_100, 48_000, 32_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    First,
    Second,
    Third,
}

/// What is the same in all frames of a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kind {
    pub(crate) layer: Layer,
    /// With the rates of MPEG-1.
    pub(crate) is_one: bool,
    /// Samples a second.
    pub(crate) rate: u32,
    pub(crate) channels: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Header {
    pub(crate) kind: Kind,
    /// Thousands of bits a second.
    pub(crate) speed: u16,
    /// A sum over the first bits follows.
    pub(crate) has_sum: bool,
    /// From this band on both channels have the same samples.
    pub(crate) joint: usize,
    /// Of layer III: the channels are the sum and the difference of left and right.
    pub(crate) is_apart: bool,
    /// Of layer III: higher sounds are stored once, with their places between left and right.
    pub(crate) is_placed: bool,
    /// Bytes of the frame, with these.
    pub(crate) size: usize,
}

impl Header {
    /// `None` if these are none, or if they do not say how long the frame is, which hardly any do not.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let &[0xFF, kind, speed, mode, ..] = bytes else { return None };
        // (The sync word's last bit is 0 in what is called MPEG-2.5.)
        let (is_one, halves) = match kind.wrapping_shr(3) {
            0b11111 => (true, 0),
            0b11110 => (false, 1),
            0b11100 => (false, 2),
            _ => return None,
        };
        let layer = match kind.wrapping_shr(1) & 3 {
            3 => Layer::First,
            2 => Layer::Second,
            1 => Layer::Third,
            _ => return None,
        };
        let code = usize::from(speed.wrapping_shr(4)).checked_sub(1)?;
        let [first, others, low_first, low] = &RATES;
        let all = match (is_one, layer) {
            (true, Layer::First) => first,
            (true, Layer::Second) => others,
            (true, Layer::Third) => &THIRD,
            (false, Layer::First) => low_first,
            (false, Layer::Second | Layer::Third) => low,
        };
        let padding = usize::from(speed.wrapping_shr(1) & 1);
        let speed_of = *all.get(code)?;
        let rate = SAMPLES.get(usize::from(speed.wrapping_shr(2) & 3))?.wrapping_shr(halves);
        // How many thousands of bytes for so many bits a second there are in a frame: an eighth of its samples.
        let (samples, unit) = match layer {
            Layer::First => (12_000u32, 4),
            Layer::Third if !is_one => (72_000, 1),
            Layer::Second | Layer::Third => (144_000, 1),
        };
        let units = u32::from(speed_of).saturating_mul(samples).checked_div(rate)?;
        let size = usize::try_from(units).ok()?.saturating_add(padding).saturating_mul(unit);
        let joint = match mode.wrapping_shr(6) {
            1 => usize::from(mode.wrapping_shr(4) & 3).saturating_mul(4).saturating_add(4),
            _ => 32,
        };
        let channels = if mode.wrapping_shr(6) == 3 { 1 } else { 2 };
        let kind_of = Kind { layer, is_one, rate, channels };
        let is_joint = mode.wrapping_shr(6) == 1;
        Some(Self {
            kind: kind_of,
            speed: speed_of,
            has_sum: kind & 1 == 0,
            joint,
            is_apart: is_joint && mode & 0x20 > 0,
            is_placed: is_joint && mode & 0x10 > 0,
            size,
        })
    }
}
