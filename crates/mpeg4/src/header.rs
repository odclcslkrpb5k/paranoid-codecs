//! What is said of a film and of each picture (§6.2.3 to §6.2.6).

use crate::bits::Bits;
use crate::real::Real;
use crate::tables::{SCANS, WEIGHTS};
use crate::{Colour, Error, Info, Limits};

/// The last byte of start codes: of a film's general head, of what is said of its pictures, of a group, and of a picture.
pub(crate) const OBJECT: u8 = 0xB5;
pub(crate) const LAYERS: std::ops::RangeInclusive<u8> = 0x20..=0x2F;
pub(crate) const GROUP: u8 = 0xB3;
pub(crate) const PICTURE: u8 = 0xB6;

/// Weights, a row after the other: of blocks that are made of nothing else, and of the others.
pub(crate) type Weights = [[u8; 64]; 2];

/// How pictures are made of a whole earlier one that is turned and stretched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Warp {
    /// How many points say so: 0 to 3.
    pub(crate) points: u8,
    /// Into how many parts a sample is divided, as a power of two: 1 to 4.
    pub(crate) finer: u32,
}

/// What is said of all pictures from some place on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each is a thing of its own that is so or not")]
pub(crate) struct Sequence {
    pub(crate) size: (u32, u32),
    pub(crate) pixel: Option<(u32, u32)>,
    pub(crate) colour: Option<Colour>,
    /// So many moments a second have numbers; and so many of them each picture is shown, if it is always the same.
    pub(crate) second: u32,
    pub(crate) each: Option<u32>,
    pub(crate) has_fields: bool,
    /// Weights, if numbers are multiplied by any.
    pub(crate) weights: Option<Weights>,
    pub(crate) is_quarter: bool,
    pub(crate) warp: Option<Warp>,
    /// Bits before the data of a picture that say how much work it is: of the three kinds.
    pub(crate) guesses: [u32; 3],
    /// New packets can begin within a picture.
    pub(crate) has_markers: bool,
    pub(crate) is_apart: bool,
    pub(crate) is_two_way: bool,
    /// As telephones had it (ITU-T H.263).
    pub(crate) is_short: bool,
    /// As Flash had it, after that, but without groups of rows; and with a second length for numbers that have no code.
    pub(crate) is_flash: bool,
    pub(crate) has_long: bool,
    /// As `RealVideo` 1 and 2 have it, after that too.
    pub(crate) real: Option<Real>,
    /// Bits that a moment within a second has.
    pub(crate) time_bits: u32,
}

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Nothing else.
    Intra,
    /// The one before.
    Forward,
    /// The one before and the one after.
    Both,
    /// The one before, all of which can be turned.
    Warped,
}

/// What a picture says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each is a thing of its own that is so or not")]
pub(crate) struct Head {
    pub(crate) kind: Kind,
    /// Means are made less by a half before they are cut off.
    pub(crate) rounds_down: bool,
    /// From this scale on, first numbers have the codes of all others.
    pub(crate) firsts_until: i32,
    pub(crate) has_fields: bool,
    pub(crate) top_first: bool,
    pub(crate) other_scan: bool,
    pub(crate) scale: i32,
    /// How far motions go, forward and backward: 1 to 7.
    pub(crate) reach: [u32; 2],
    /// Where the corners go, in halves of a sample: across and down.
    pub(crate) corners: [[i32; 2]; 3],
    /// Where the macroblocks begin, in bits after the start code.
    pub(crate) data_at: u32,
    /// Moments since the picture before, of those that others are made of, and from that to the one after; and the same in
    /// fields. (Of pictures between two.)
    pub(crate) times: [i32; 2],
    pub(crate) fields: [i32; 2],
    /// Nothing is made of it.
    pub(crate) is_spare: bool,
}

/// A picture's head as it is read, with its time: whole seconds since the last that was told, and moments.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Told {
    /// None if the picture is as the last.
    pub(crate) head: Option<Head>,
    pub(crate) kind: Kind,
    pub(crate) seconds: u32,
    pub(crate) moment: u32,
}

fn weights(bits: &mut Bits<'_>, usual: [u8; 64]) -> Result<[u8; 64], Error> {
    if !bits.flag() {
        return Ok(usual);
    }
    let mut own = [0u8; 64];
    let [scan, ..] = &SCANS;
    let mut last = 0;
    let mut is_over = false;
    for (number, place) in (0..usize::MAX).zip(scan) {
        if !is_over {
            let next = u8::try_from(bits.read(8)).unwrap_or(0);
            // (0 says that all others are as the last.)
            is_over = next == 0;
            if is_over && number == 0 {
                return Err(Error::Corrupt("weights of 0"));
            }
            last = if is_over { last } else { next };
        }
        // (The place is a column after the other, and these are rows.)
        let place = usize::from(place.wrapping_shr(3) | (place & 7).wrapping_shl(3));
        if let Some(to) = own.get_mut(place) {
            *to = last;
        }
    }
    Ok(own)
}

/// How wide and high a pixel is, by its number (table 6-12).
fn pixel(bits: &mut Bits<'_>) -> Option<(u32, u32)> {
    match bits.read(4) {
        1 => Some((1, 1)),
        2 => Some((12, 11)),
        3 => Some((10, 11)),
        4 => Some((16, 11)),
        5 => Some((40, 33)),
        15 => {
            let own = (bits.read(8), bits.read(8));
            (own.0 > 0 && own.1 > 0).then_some(own)
        }
        _ => None,
    }
}

/// What a film's general head says of colours (§6.2.2).
pub(crate) fn colour(data: &[u8]) -> Option<Colour> {
    let mut bits = Bits::new(data);
    if bits.flag() {
        bits.skip(7);
    }
    // (That it is video.)
    if bits.read(4) != 1 || !bits.flag() {
        return None;
    }
    bits.skip(3);
    let is_full = bits.flag();
    let mut own = Colour { primaries: 1, transfer: 1, matrix: 1, is_full };
    if bits.flag() {
        let mut eight = || u8::try_from(bits.read(8)).unwrap_or(0);
        own = Colour { primaries: eight(), transfer: eight(), matrix: eight(), is_full };
    }
    (!bits.is_over()).then_some(own)
}

/// How many bits of guesses pictures of each kind have (§6.2.4.1).
fn guesses(bits: &mut Bits<'_>) -> Result<[u32; 3], Error> {
    let method = bits.read(2);
    if method > 1 {
        return Err(Error::Unsupported("guesses of an unknown kind"));
    }
    let mut own = [0u32; 3];
    // Which kinds of pictures have each, if it is there; and how many bits.
    let mut group = |bits: &mut Bits<'_>, has: &[([bool; 3], u32)]| {
        if bits.flag() {
            return;
        }
        for (kinds, long) in has {
            let is_there = bits.flag();
            for (own, _) in own.iter_mut().zip(kinds).filter(|own| is_there && *own.1) {
                *own = own.saturating_add(*long);
            }
        }
    };
    let (all, others, both) = ([true; 3], [false, true, true], [false, false, true]);
    group(bits, &[(all, 8); 6]);
    group(bits, &[(all, 8), (others, 8), (others, 8), (all, 8)]);
    bits.skip(1);
    group(bits, &[(all, 8), (all, 8), (all, 8), (all, 4)]);
    group(bits, &[(others, 8), (others, 8), (both, 8), (others, 8), (others, 8), (others, 8)]);
    bits.skip(1);
    if method == 1 {
        group(bits, &[(all, 8), (others, 8)]);
    }
    Ok(own)
}

/// With how many bits the time of a picture is told at most: that of a second in 65535 parts (§6.3.3).
const MOMENT_BITS: u32 = 16;

impl Sequence {
    pub(crate) fn read(data: &[u8], colour: Option<Colour>) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        // (Whether each picture can be entered, and which profile it is.)
        bits.skip(9);
        let is_first = if bits.flag() {
            let version = bits.read(4);
            bits.skip(3);
            version == 1
        } else {
            true
        };
        let pixel = pixel(&mut bits);
        if bits.flag() {
            if bits.read(2) != 1 {
                return Err(Error::Unsupported("other than 4:2:0"));
            }
            bits.skip(1);
            if bits.flag() {
                // (How much a decoder has to keep, and how fast.)
                bits.skip(79);
            }
        }
        if bits.read(2) != 0 {
            return Err(Error::Unsupported("pictures with a shape"));
        }
        bits.skip(1);
        let second = bits.read(16);
        bits.skip(1);
        if second == 0 {
            return Err(Error::Corrupt("a second without moments"));
        }
        let time_bits = 32u32.wrapping_sub(second.wrapping_sub(1).leading_zeros()).max(1);
        let each = bits.flag().then(|| bits.read(time_bits)).filter(|own| *own > 0);
        bits.skip(1);
        let width = bits.read(13);
        bits.skip(1);
        let height = bits.read(13);
        bits.skip(1);
        let has_fields = bits.flag();
        if !bits.flag() {
            return Err(Error::Unsupported("motions that overlap"));
        }
        let warp = match bits.read(if is_first { 1 } else { 2 }) {
            0 => None,
            2 => {
                let own = Warp { points: u8::try_from(bits.read(6)).unwrap_or(0), finer: 0 };
                let own = Warp { finer: bits.read(2).wrapping_add(1), ..own };
                if own.points > 3 || bits.flag() {
                    return Err(Error::Unsupported("pictures in perspective, or made lighter"));
                }
                Some(own)
            }
            _ => return Err(Error::Unsupported("a background that is told once")),
        };
        if bits.flag() {
            return Err(Error::Unsupported("other than 8 bits"));
        }
        let mut own_weights = None;
        if bits.flag() {
            let [intra, inter] = WEIGHTS;
            own_weights = Some([weights(&mut bits, intra)?, weights(&mut bits, inter)?]);
        }
        let is_quarter = !is_first && bits.flag();
        let guesses = if bits.flag() { [0; 3] } else { guesses(&mut bits)? };
        let has_markers = !bits.flag();
        let is_apart = bits.flag();
        let is_two_way = is_apart && bits.flag();
        if !is_first {
            if bits.flag() {
                return Err(Error::Unsupported("pictures that others ask for"));
            }
            if bits.flag() {
                return Err(Error::Unsupported("pictures of half the size"));
            }
        }
        if bits.flag() {
            return Err(Error::Unsupported("a film in layers"));
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        Ok(Self {
            size: (width, height),
            pixel,
            colour,
            second,
            each,
            has_fields,
            weights: own_weights,
            is_quarter,
            warp,
            guesses,
            has_markers,
            is_apart,
            is_two_way,
            is_short: false,
            is_flash: false,
            has_long: false,
            real: None,
            time_bits,
        })
    }

    /// Some films' headers have been changed by programs that did not change their pictures: these tell their times with another number of
    /// bits than the header has. If the bit after the time is not the 1 it has to be, this looks for the number with which a
    /// picture's head is sound.
    pub(crate) fn mend(&mut self, picture: &[u8]) {
        let mut bits = Bits::new(picture);
        let kind = bits.read(2);
        while bits.flag() {}
        bits.skip(1);
        let mut own = bits;
        own.skip(self.time_bits);
        if own.flag() {
            return;
        }
        // (A mark, that there is a picture, how it rounds if it is made of another, and three bits that hardly any film has but as 0.)
        let (long, mask, wanted) =
            if kind == 1 { (6, 0b11_0111, 0b11_0000) } else { (5, 0b1_1111, 0b1_1000) };
        let found = (1..=MOMENT_BITS).find(|&own| {
            let mut bits = bits;
            bits.skip(own);
            bits.read(long) & mask == wanted
        });
        self.time_bits = found.unwrap_or(self.time_bits);
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let (width, height) = self.size;
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("a picture without a size"));
        }
        let (across, down) = self.blocks();
        let pixels = u64::try_from(across.saturating_mul(down)).unwrap_or(u64::MAX);
        if width.max(height) > limits.max_side || pixels.saturating_mul(256) > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    /// How many macroblocks a row has, and how many rows there are.
    pub(crate) fn blocks(&self) -> (usize, usize) {
        let all = |own: u32| usize::try_from(own.div_ceil(16)).unwrap_or(0);
        (all(self.size.0), all(self.size.1))
    }

    pub(crate) fn info(&self) -> Info {
        Info {
            width: self.size.0,
            height: self.size.1,
            pixel: self.pixel,
            rate: self.each.map(|own| (self.second, own)),
            colour: self.colour,
            is_progressive: !self.has_fields,
        }
    }
}

/// How far one of the corners goes (§6.2.6.2, table B-33).
fn far(bits: &mut Bits<'_>) -> Result<i32, Error> {
    let next = bits.next();
    let (long, size) = match next.wrapping_shr(29) {
        0 | 1 => (2, 0),
        own @ 2..=6 => (3, own.wrapping_sub(1)),
        _ => {
            // (111, then so many 1s more, and 0.)
            let more = next.wrapping_shl(3).leading_ones();
            (more.wrapping_add(4), more.wrapping_add(6))
        }
    };
    if size > 14 {
        return Err(Error::Corrupt("a corner too far away"));
    }
    bits.skip(long);
    let own = if size == 0 { 0 } else { signed(bits.read(size), size) };
    bits.skip(1);
    Ok(own)
}

/// How far one of the corners goes, across and down.
pub(crate) fn corner(bits: &mut Bits<'_>) -> Result<[i32; 2], Error> {
    Ok([far(bits)?, far(bits)?])
}

/// A number of so many bits, whose highest is 0 if it is less than 0 (table B-15).
pub(crate) fn signed(own: u32, bits: u32) -> i32 {
    let own = i32::try_from(own).unwrap_or(0);
    let half = 1i32.wrapping_shl(bits.wrapping_sub(1));
    if own < half { own.wrapping_sub(half.wrapping_mul(2)).wrapping_add(1) } else { own }
}

impl Told {
    pub(crate) fn read(data: &[u8], film: &Sequence) -> Result<Self, Error> {
        /// From which scale on first numbers have the codes of others, by three bits (table 6-21).
        const UNTIL: [i32; 8] = [32, 13, 15, 17, 19, 21, 23, 0];
        let mut bits = Bits::new(data);
        let kind = match bits.read(2) {
            0 => Kind::Intra,
            1 => Kind::Forward,
            2 => Kind::Both,
            _ if film.warp.is_some() => Kind::Warped,
            _ => return Err(Error::Corrupt("a picture of a background that is not told")),
        };
        let mut seconds = 0u32;
        while bits.flag() {
            seconds = seconds.saturating_add(1);
        }
        bits.skip(1);
        let moment = bits.read(film.time_bits);
        bits.skip(1);
        let mut own = Self { head: None, kind, seconds, moment };
        if !bits.flag() {
            return if bits.is_over() { Err(Error::Truncated) } else { Ok(own) };
        }
        let mut head = Head {
            kind,
            rounds_down: matches!(kind, Kind::Forward | Kind::Warped) && bits.flag(),
            ..PLAIN
        };
        let [intra, forward, both] = film.guesses;
        bits.skip(match kind {
            Kind::Intra => intra,
            Kind::Forward | Kind::Warped => forward,
            Kind::Both => both,
        });
        let until = usize::try_from(bits.read(3)).unwrap_or(0);
        head.firsts_until = UNTIL.get(until).copied().unwrap_or(0);
        if film.has_fields {
            head.has_fields = true;
            head.top_first = bits.flag();
            head.other_scan = bits.flag();
        }
        if let (Kind::Warped, Some(warp)) = (kind, film.warp) {
            for corner in head.corners.iter_mut().take(warp.points.into()) {
                *corner = self::corner(&mut bits)?;
            }
        }
        head.scale = bits.number(5);
        let [forward, backward] = &mut head.reach;
        if kind != Kind::Intra {
            *forward = bits.read(3);
        }
        if kind == Kind::Both {
            *backward = bits.read(3);
        }
        if head.scale == 0 || head.reach.contains(&0) {
            return Err(Error::Corrupt("a scale of 0"));
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        head.data_at = bits.at();
        own.head = Some(head);
        Ok(own)
    }

    /// As telephones have it (ITU-T H.263 §5.1): the data begins with the start code, of 22 bits.
    pub(crate) fn short(data: &[u8]) -> Result<(Self, Sequence), Error> {
        let mut bits = Bits::new(data);
        if bits.read(22) != 0b10_0000 {
            return Err(Error::Corrupt("no picture"));
        }
        let moment = bits.read(8);
        // (1, 0, and three that say nothing of the picture.)
        if bits.read(2) != 0b10 {
            return Err(Error::Corrupt("no picture"));
        }
        bits.skip(3);
        let size = match bits.read(3) {
            1 => (128, 96),
            2 => (176, 144),
            3 => (352, 288),
            4 => (704, 576),
            5 => (1408, 1152),
            _ => return Err(Error::Unsupported("H.263 with a size of its own")),
        };
        let kind = if bits.flag() { Kind::Forward } else { Kind::Intra };
        if bits.read(4) != 0 {
            return Err(Error::Unsupported("H.263 with more than the simplest"));
        }
        let scale = bits.number(5);
        bits.skip(1);
        while bits.flag() {
            bits.skip(8);
        }
        if bits.is_over() || scale == 0 {
            return Err(Error::Truncated);
        }
        let head = Head { kind, scale, firsts_until: 0, data_at: bits.at(), ..PLAIN };
        let film = Sequence { size, pixel: Some((12, 11)), ..SHORT };
        Ok((Self { head: Some(head), kind, seconds: 0, moment }, film))
    }

    /// As Flash has it (Adobe SWF File Format Specification 19, "Sorenson H.263"): the data begins with the start code, of 17 bits.
    pub(crate) fn flash(data: &[u8]) -> Result<(Self, Sequence), Error> {
        let mut bits = Bits::new(data);
        if bits.read(17) != 1 {
            return Err(Error::Corrupt("no picture"));
        }
        let version = bits.read(5);
        if version > 1 {
            return Err(Error::Unsupported("another version of Flash's H.263"));
        }
        let moment = bits.read(8);
        let size = match bits.read(3) {
            0 => (bits.read(8), bits.read(8)),
            1 => (bits.read(16), bits.read(16)),
            2 => (352, 288),
            3 => (176, 144),
            4 => (128, 96),
            5 => (320, 240),
            6 => (160, 120),
            _ => return Err(Error::Corrupt("no picture")),
        };
        let (kind, is_spare) = match bits.read(2) {
            0 => (Kind::Intra, false),
            1 => (Kind::Forward, false),
            2 => (Kind::Forward, true),
            _ => return Err(Error::Corrupt("no picture")),
        };
        // (Whether whoever shows it had better smooth its blocks: that is not done.)
        bits.skip(1);
        let scale = bits.number(5);
        while bits.flag() {
            bits.skip(8);
        }
        if bits.is_over() || scale == 0 {
            return Err(Error::Truncated);
        }
        let head = Head { kind, scale, firsts_until: 0, data_at: bits.at(), is_spare, ..PLAIN };
        let has_long = version == 1;
        let film = Sequence { size, is_flash: true, has_long, has_markers: false, ..SHORT };
        Ok((Self { head: Some(head), kind, seconds: 0, moment }, film))
    }
}

/// What is not said of the films of telephones: numbers count moments of 30000 / 1001 a second (ITU-T H.263 §5.1.2).
pub(crate) const SHORT: Sequence = Sequence {
    size: (0, 0),
    pixel: None,
    colour: None,
    second: 30_000,
    each: None,
    has_fields: false,
    weights: None,
    is_quarter: false,
    warp: None,
    guesses: [0; 3],
    has_markers: true,
    is_apart: false,
    is_two_way: false,
    is_short: true,
    is_flash: false,
    has_long: false,
    real: None,
    time_bits: 8,
};

/// A head that says nothing.
pub(crate) const PLAIN: Head = Head {
    kind: Kind::Intra,
    rounds_down: false,
    firsts_until: 32,
    has_fields: false,
    top_first: false,
    other_scan: false,
    scale: 1,
    reach: [1; 2],
    corners: [[0; 2]; 3],
    data_at: 0,
    times: [1, 2],
    fields: [1, 2],
    is_spare: false,
};
