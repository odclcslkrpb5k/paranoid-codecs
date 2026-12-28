//! What a film says of itself (section 6 and annex J), and what each picture says before its macroblocks (section 7.1).

use crate::bits::Bits;
use crate::planes::Plane;
use crate::{Colour, Error, Info, Limits};

/// The last byte of the start codes (table 256).
pub(crate) const SLICE: u8 = 0x0B;
pub(crate) const FIELD: u8 = 0x0C;
pub(crate) const PICTURE: u8 = 0x0D;
pub(crate) const ENTRY: u8 = 0x0E;
pub(crate) const SEQUENCE: u8 = 0x0F;

/// Which means a film uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Profile {
    Simple,
    Main,
    Advanced,
}

/// How numbers are multiplied (table 259).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Even {
    /// As the scale of each picture has it.
    ByScale,
    /// As each picture says.
    Told,
    No,
    Yes,
}

impl Even {
    fn read(bits: &mut Bits<'_>) -> Self {
        match bits.read(2) {
            0 => Self::ByScale,
            1 => Self::Told,
            2 => Self::No,
            _ => Self::Yes,
        }
    }
}

/// Whether macroblocks can have scales of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scales {
    One,
    /// As each picture says.
    Told,
    /// Those at the edges have another.
    Edges,
}

impl Scales {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        match bits.read(2) {
            0 => Ok(Self::One),
            1 => Ok(Self::Told),
            2 => Ok(Self::Edges),
            _ => Err(Error::Corrupt("how scales change")),
        }
    }
}

/// What the head of a film of the advanced profile says (§6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "as the standard has them")]
struct Stream {
    most: (u32, u32),
    /// Pictures say how many times they are to be shown.
    repeats: bool,
    interlaced: bool,
    counts: bool,
    /// Fields are only how pictures are stored.
    is_segmented: bool,
    /// Pictures say how they are to be made nicer.
    has_advice: bool,
    /// How many models of a buffer there are, of each of which something is said later.
    buffers: u32,
}

/// What is said of a film, or of a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "as the standard has them")]
pub(crate) struct Sequence {
    pub(crate) profile: Profile,
    /// It was made before the standard was done, and differs from it in two things: which halves of a block have numbers, and what the motion of the first block of a row is guessed from.
    pub(crate) is_old: bool,
    pub(crate) size: (u32, u32),
    stream: Option<Stream>,
    pixel: Option<(u32, u32)>,
    rate: Option<(u32, u32)>,
    colour: Option<Colour>,
    pub(crate) has_filter: bool,
    /// Pictures can be smaller than the film.
    can_shrink: bool,
    /// Motions of colour are only of half samples.
    pub(crate) is_coarse: bool,
    /// Pictures say how far motions go.
    has_reach: bool,
    /// And how far those of fields are from what is expected.
    pub(crate) has_far: bool,
    scales: Scales,
    has_cuts: bool,
    pub(crate) is_smooth: bool,
    pub(crate) has_markers: bool,
    /// Pictures can have half the contrast.
    can_flatten: bool,
    has_between: bool,
    even: Even,
    has_hint: bool,
    has_windows: bool,
    /// How far fields that are made of others are from them is told.
    pub(crate) has_distance: bool,
    /// How much more contrast brightness and colours are shown with, in eighths, less 9.
    pub(crate) contrast: [Option<u8>; 2],
}

/// Table 7: how wide a pixel is, and how high.
const PIXELS: [(u32, u32); 13] = [
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
];
/// Table 8: pictures in a second, or in 1.001 seconds.
const RATES: [u32; 7] = [24, 25, 30, 50, 60, 48, 72];

impl Sequence {
    /// Four bytes that say all of a film that is not of the advanced profile, whose size the container knows (table 263).
    pub(crate) fn short(data: &[u8], size: (u32, u32)) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        let profile = match bits.read(4) {
            0 => Profile::Simple,
            4 => Profile::Main,
            _ => return Err(Error::Unsupported("such a profile")),
        };
        // (How fast it is, for one who makes pictures nicer.)
        bits.skip(8);
        let has_filter = bits.flag();
        let is_full = bits.flag();
        let can_shrink = bits.flag();
        let is_final = bits.flag();
        let is_coarse = bits.flag();
        let has_reach = bits.flag();
        let scales = Scales::read(&mut bits)?;
        let has_cuts = bits.flag();
        let has_tables = bits.flag();
        let is_smooth = bits.flag();
        let has_markers = bits.flag();
        let can_flatten = bits.flag();
        let has_between = bits.read(3) != 0;
        let even = Even::read(&mut bits);
        let has_hint = bits.flag();
        let is_old = !bits.flag();
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        if is_full || has_tables || !is_final {
            // (What these bits meant was changed before there was a standard.)
            return Err(Error::Unsupported("WMV3 of before the standard"));
        }
        if size.0 == 0 || size.1 == 0 {
            return Err(Error::Corrupt("no size"));
        }
        Ok(Self {
            profile,
            is_old,
            size,
            stream: None,
            pixel: None,
            rate: None,
            colour: None,
            has_filter,
            can_shrink,
            is_coarse,
            has_reach,
            has_far: false,
            scales,
            has_cuts,
            is_smooth,
            has_markers,
            can_flatten,
            has_between,
            even,
            has_hint,
            has_windows: false,
            has_distance: false,
            contrast: [None; 2],
        })
    }

    /// The head of a film of the advanced profile (table 3). What is not in it is as it is in the last, if there was one.
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        if bits.read(2) != 3 {
            return Err(Error::Unsupported("such a profile"));
        }
        // (The level.)
        bits.skip(3);
        if bits.read(2) != 1 {
            return Err(Error::Unsupported("such colour"));
        }
        // (How fast it is, for one who makes pictures nicer.)
        bits.skip(8);
        let has_advice = bits.flag();
        let most = size(&mut bits);
        let repeats = bits.flag();
        let interlaced = bits.flag();
        let counts = bits.flag();
        let has_hint = bits.flag();
        bits.skip(1);
        let is_segmented = bits.flag();
        let shown = if bits.flag() { Shown::read(&mut bits) } else { Shown::default() };
        let mut buffers = 0;
        if bits.flag() {
            buffers = bits.read(5);
            bits.skip(8);
            bits.skip(buffers.saturating_mul(32));
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        let stream =
            Stream { most, repeats, interlaced, counts, is_segmented, has_advice, buffers };
        Ok(Self {
            profile: Profile::Advanced,
            is_old: false,
            size: most,
            stream: Some(stream),
            pixel: shown.pixel,
            rate: shown.rate,
            colour: shown.colour,
            has_filter: false,
            can_shrink: false,
            is_coarse: false,
            has_reach: false,
            has_far: false,
            scales: Scales::One,
            has_cuts: false,
            is_smooth: false,
            has_markers: false,
            can_flatten: false,
            has_between: true,
            even: Even::ByScale,
            has_hint,
            has_windows: false,
            has_distance: false,
            contrast: [None; 2],
        })
    }

    /// What is said where a film can be entered (table 14).
    pub(crate) fn enter(&mut self, data: &[u8]) -> Result<(), Error> {
        let stream = self.stream.ok_or(Error::Corrupt("an entry of no film"))?;
        let mut bits = Bits::new(data);
        let mut own = *self;
        // (Whether what is before this is another film than that which was before it once, and whether pictures between others need it:
        // what each is made of says that better.)
        bits.skip(2);
        own.has_windows = bits.flag();
        own.has_distance = bits.flag();
        own.has_filter = bits.flag();
        own.is_coarse = bits.flag();
        own.has_reach = bits.flag();
        own.scales = Scales::read(&mut bits)?;
        own.has_cuts = bits.flag();
        own.is_smooth = bits.flag();
        own.even = Even::read(&mut bits);
        bits.skip(stream.buffers.saturating_mul(8));
        own.size = if bits.flag() { size(&mut bits) } else { stream.most };
        own.has_far = own.has_reach && bits.flag();
        for to in &mut own.contrast {
            *to = bits.flag().then(|| bits.small(3));
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        if own.size.0 > stream.most.0 || own.size.1 > stream.most.1 {
            return Err(Error::Corrupt("a part that is larger than the film"));
        }
        *self = own;
        Ok(())
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let (width, height) = self.size;
        let pixels = u64::from(width.div_ceil(16).saturating_mul(16))
            .saturating_mul(height.div_ceil(16).saturating_mul(16).into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    pub(crate) fn info(&self) -> Info {
        Info {
            width: self.size.0,
            height: self.size.1,
            pixel: self.pixel,
            rate: self.rate,
            colour: self.colour,
            is_progressive: self.stream.is_none_or(|own| !own.interlaced || own.is_segmented),
        }
    }
}

fn size(bits: &mut Bits<'_>) -> (u32, u32) {
    let mut own = || bits.read(12).saturating_mul(2).saturating_add(2);
    (own(), own())
}

/// How a film is to be shown (§6.1.14).
#[derive(Clone, Copy, Debug, Default)]
struct Shown {
    pixel: Option<(u32, u32)>,
    rate: Option<(u32, u32)>,
    colour: Option<Colour>,
}

impl Shown {
    fn read(bits: &mut Bits<'_>) -> Self {
        let mut own = Self::default();
        // (How large it is to be shown: what containers say too, and players know better.)
        bits.skip(28);
        if bits.flag() {
            own.pixel = match bits.read(4) {
                15 => {
                    let wide = bits.read(8).saturating_add(1);
                    Some((wide, bits.read(8).saturating_add(1)))
                }
                kind => usize::try_from(kind)
                    .ok()
                    .and_then(|own| PIXELS.get(own.checked_sub(1)?))
                    .copied(),
            };
        }
        if bits.flag() {
            own.rate = if bits.flag() {
                Some((bits.read(16).saturating_add(1), 32))
            } else {
                let kind = usize::try_from(bits.read(8)).unwrap_or(0);
                let each = match bits.read(4) {
                    1 => Some(1000),
                    2 => Some(1001),
                    _ => None,
                };
                let rate = kind.checked_sub(1).and_then(|own| RATES.get(own));
                rate.zip(each).map(|(rate, each)| (rate.saturating_mul(1000), each))
            };
        }
        if bits.flag() {
            let mut each = || bits.small(8);
            own.colour = Some(Colour {
                primaries: each(),
                transfer: each(),
                matrix: each(),
                is_full: false,
            });
        }
        own
    }
}

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Nothing else.
    Intra,
    /// The one before, of those that others are made of.
    Past,
    /// That and the one after.
    Both,
    /// Nothing else; and no other is made of it.
    Alone,
    /// It is as the one before.
    Same,
}

impl Kind {
    /// Others are made of it.
    pub(crate) fn is_anchor(self) -> bool {
        matches!(self, Self::Intra | Self::Past | Self::Same)
    }

    pub(crate) fn is_apart(self) -> bool {
        matches!(self, Self::Intra | Self::Alone)
    }
}

/// How the lines of a picture are stored (table 41).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Lines {
    #[default]
    Whole,
    /// Together, but each macroblock can have those of both fields apart.
    Mixed,
    /// One field after the other.
    Fields,
}

/// What a picture says before anything of how it is stored: enough to know what it is made of, and when it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Told {
    pub(crate) kind: Kind,
    pub(crate) lines: Lines,
    /// What its two fields are made of, if it is stored as these.
    pub(crate) pair: [Kind; 2],
    /// Of a field: that all of it is only made of the field that has the other lines, or of that which has the same.
    pub(crate) only: Option<bool>,
    /// How many frames lie between it and the one before that others are made of.
    pub(crate) distance: u8,
    pub(crate) top_first: bool,
    /// It has half the contrast.
    pub(crate) is_flat: bool,
    /// How far it is on the way between the two that it is made of, in 256ths.
    pub(crate) way: i32,
    /// Means are rounded down where they are even: of films of the advanced profile, whose pictures say so.
    pub(crate) rounds: bool,
    pub(crate) scale: Scale,
    /// How far motions go, and how they are told.
    pub(crate) reach: Reach,
    pub(crate) mode: Mode,
    /// How far motions are from what is expected can be twice as much: across, and down.
    pub(crate) far: [bool; 2],
    /// By how much the light of the picture before is to be multiplied, and what is added: of its first field, and of its second.
    pub(crate) light: [Option<[u8; 2]>; 2],
    /// It is half as wide, or half as high.
    pub(crate) is_small: [bool; 2],
}

/// Table 40: how far a picture between two others is from the first, as a fraction of how far they are apart: of codes of three bits
/// first, and then of those that begin with 111.
const WAYS: [(i32, usize); 21] = [
    (1, 2),
    (1, 3),
    (2, 3),
    (1, 4),
    (3, 4),
    (1, 5),
    (2, 5),
    (3, 5),
    (4, 5),
    (1, 6),
    (5, 6),
    (1, 7),
    (2, 7),
    (3, 7),
    (4, 7),
    (5, 7),
    (6, 7),
    (1, 8),
    (3, 8),
    (5, 8),
    (7, 8),
];
/// The most ones that say how far a frame is from the one before: 16 frames are the farthest, and 3 need none.
const MOST_DISTANCE: u32 = 13;
/// 256 divided by each number, as figure 70 has it.
const PARTS: [i32; 9] = [0, 256, 128, 85, 64, 51, 43, 37, 32];

/// How far on the way a picture is; none for the last code, which says that it is made of nothing else after all.
fn way(bits: &mut Bits<'_>) -> Result<Option<i32>, Error> {
    let mut code = bits.read(3);
    if code == 7 {
        code = bits.read(4).saturating_add(7);
        if code == 22 {
            return Ok(None);
        }
    }
    let own = WAYS.get(usize::try_from(code).unwrap_or(usize::MAX));
    let (part, of) = own.ok_or(Error::Corrupt("when a picture is"))?;
    Ok(Some(part.saturating_mul(PARTS.get(*of).copied().unwrap_or(0))))
}

impl Told {
    /// A picture that is as the one before.
    const SAME: Self = Self {
        kind: Kind::Same,
        lines: Lines::Whole,
        pair: [Kind::Same; 2],
        only: None,
        distance: 0,
        top_first: true,
        is_flat: false,
        way: 0,
        rounds: false,
        scale: Scale { index: 1, own: 1, has_half: false, is_even: true },
        reach: Reach::LEAST,
        mode: Mode { is_half: false, is_plain: false, has_four: false },
        far: [false; 2],
        light: [None; 2],
        is_small: [false; 2],
    };

    /// Reads it, up to where planes of bits begin.
    pub(crate) fn read(film: &Sequence, bits: &mut Bits<'_>, long: usize) -> Result<Self, Error> {
        let own = Self::start(film, bits, long)?;
        if own.kind == Kind::Same {
            return Ok(own);
        }
        Ok(Self { kind: own.kind, ..own.of(0).rest(film, bits)? })
    }

    /// What a picture says of itself first, before anything that each of two fields says.
    pub(crate) fn start(film: &Sequence, bits: &mut Bits<'_>, long: usize) -> Result<Self, Error> {
        match film.stream {
            Some(stream) => Self::advanced(film, &stream, bits),
            None if long <= 1 => Ok(Self::SAME),
            None => Self::short(film, bits),
        }
    }
    /// What is said of one of its fields: the same, but for what that is made of.
    pub(crate) fn of(self, field: usize) -> Self {
        if self.lines == Lines::Fields {
            Self { kind: self.pair.get(field).copied().unwrap_or(Kind::Same), ..self }
        } else {
            self
        }
    }
    /// What follows on that; or what the second field says, which begins here.
    pub(crate) fn rest(self, film: &Sequence, bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut own =
            Self { far: [false; 2], light: [None; 2], only: None, reach: Reach::LEAST, ..self };
        own.scale = Scale::read(film, bits)?;
        if film.stream.is_some_and(|own| own.has_advice) {
            bits.skip(2);
        }
        if own.kind == Kind::Both && own.lines == Lines::Mixed {
            own.way = way(bits)?.ok_or(Error::Corrupt("when a picture is"))?;
        }
        if own.lines == Lines::Fields && own.kind == Kind::Past && !bits.flag() {
            own.only = Some(!bits.flag());
        }
        // (In pictures that are made of nothing else it says nothing, and there only in films of the main profile.)
        if film.has_reach && (film.stream.is_none() || !own.kind.is_apart()) {
            own.reach = Reach::read(bits);
        }
        if own.lines == Lines::Mixed && !own.kind.is_apart() {
            own.mixed(film, bits);
            return if bits.is_over() { Err(Error::Truncated) } else { Ok(own) };
        }
        if own.lines == Lines::Fields && !own.kind.is_apart() {
            own.far(film, bits);
            (own.mode, own.light) = Mode::read(own.scale, bits, own.kind == Kind::Past, true);
            return if bits.is_over() { Err(Error::Truncated) } else { Ok(own) };
        }
        if film.can_shrink && matches!(own.kind, Kind::Intra | Kind::Past) {
            let small = bits.read(2);
            own.is_small = [small & 1 == 1, small > 1];
        }
        match own.kind {
            Kind::Past => (own.mode, own.light) = Mode::read(own.scale, bits, true, false),
            Kind::Both => {
                let is_plain = !bits.flag();
                own.mode = Mode { is_half: is_plain, is_plain, has_four: false };
            }
            Kind::Intra | Kind::Alone | Kind::Same => {}
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(own) }
    }

    /// How far motions are from what is expected (table 97).
    fn far(&mut self, film: &Sequence, bits: &mut Bits<'_>) {
        if film.has_far {
            let own = bits.ones(3);
            self.far = [own & 1 == 1, own > 1];
        }
    }

    /// The end of tables 83 and 84.
    fn mixed(&mut self, film: &Sequence, bits: &mut Bits<'_>) {
        self.far(film, bits);
        self.mode.has_four = self.kind == Kind::Past && bits.flag();
        // (In pictures between two others it is said, but never so.)
        if bits.flag() && self.kind == Kind::Past {
            self.light = [Some([bits.small(6), bits.small(6)]); 2];
        }
    }

    /// Tables 16, 17, 19 and 21.
    fn short(film: &Sequence, bits: &mut Bits<'_>) -> Result<Self, Error> {
        if film.has_hint {
            bits.skip(1);
        }
        // (The number of the picture, up to 3.)
        bits.skip(2);
        let mut own = Self { is_flat: film.can_flatten && bits.flag(), ..Self::SAME };
        own.kind = if bits.flag() {
            Kind::Past
        } else if !film.has_between || bits.flag() {
            Kind::Intra
        } else {
            match way(bits)? {
                Some(way) => {
                    own.way = way;
                    Kind::Both
                }
                None => Kind::Alone,
            }
        };
        if own.kind.is_apart() {
            // (How full a buffer is.)
            bits.skip(7);
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(own) }
    }

    /// Tables 18, 20, 22, 23 and 82 to 85.
    fn advanced(film: &Sequence, stream: &Stream, bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut own = Self::SAME;
        if stream.interlaced {
            own.lines = match bits.ones(2) {
                0 => Lines::Whole,
                1 => Lines::Mixed,
                _ => Lines::Fields,
            };
        }
        if own.lines == Lines::Fields {
            // (Table 105.)
            let [is_between, first, second] = [bits.flag(), bits.flag(), bits.flag()];
            let kind = |is_one: bool| match (is_between, is_one) {
                (false, false) => Kind::Intra,
                (false, true) => Kind::Past,
                (true, false) => Kind::Both,
                (true, true) => Kind::Alone,
            };
            own.pair = [kind(first), kind(second)];
            own.kind = match own.pair {
                [Kind::Intra, Kind::Intra] => Kind::Intra,
                [Kind::Alone, Kind::Alone] => Kind::Alone,
                _ if is_between => Kind::Both,
                _ => Kind::Past,
            };
        } else {
            own.kind = match bits.ones(4) {
                0 => Kind::Past,
                1 => Kind::Both,
                2 => Kind::Intra,
                3 => Kind::Alone,
                _ => Kind::Same,
            };
        }
        if stream.counts && own.kind != Kind::Same {
            bits.skip(8);
        }
        let by_field = stream.interlaced && !stream.is_segmented;
        let mut windows = if by_field { 2 } else { 1 };
        if stream.repeats {
            if by_field {
                own.top_first = bits.flag();
                windows = u32::from(bits.flag()).saturating_add(2);
            } else {
                windows = bits.read(2).saturating_add(1);
            }
        }
        if film.has_windows && bits.flag() {
            for _ in 0..windows {
                bits.skip(64);
            }
        }
        if own.kind == Kind::Same {
            return if bits.is_over() { Err(Error::Truncated) } else { Ok(own) };
        }
        own.rounds = bits.flag();
        if stream.interlaced {
            // (How colours were made from lines.)
            bits.skip(1);
        }
        if film.has_hint && own.lines == Lines::Whole {
            bits.skip(1);
        }
        let is_pair = own.lines == Lines::Fields;
        let is_between = matches!(own.kind, Kind::Both | Kind::Alone);
        if is_pair && !is_between && film.has_distance {
            own.distance = bits.small(2);
            if own.distance == 3 {
                own.distance = own.distance.saturating_add(low_u8(bits.ones(MOST_DISTANCE)));
            }
        }
        if (is_pair && is_between) || (own.kind == Kind::Both && own.lines == Lines::Whole) {
            own.way = way(bits)?.ok_or(Error::Corrupt("when a picture is"))?;
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(own) }
    }
}

/// What numbers are multiplied with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scale {
    /// As it is said, which some tables go by, and as it is.
    pub(crate) index: u8,
    pub(crate) own: u8,
    pub(crate) has_half: bool,
    /// All steps are of one size; if not, the first is larger.
    pub(crate) is_even: bool,
}

impl Scale {
    fn read(film: &Sequence, bits: &mut Bits<'_>) -> Result<Self, Error> {
        let index = bits.small(5);
        if index == 0 {
            return Err(Error::Corrupt("no scale"));
        }
        let has_half = index <= 8 && bits.flag();
        let is_even = match film.even {
            Even::ByScale => index <= 8,
            Even::Told => bits.flag(),
            Even::No => false,
            Even::Yes => true,
        };
        let own = match index {
            // (Table 36.)
            _ if film.even != Even::ByScale => index,
            0..=8 => index,
            9..=28 => index.wrapping_sub(3),
            29 => 27,
            30 => 29,
            _ => 31,
        };
        Ok(Self { index, own, has_half, is_even })
    }

    /// Which of three sets of tables codes are of: of small scales, of others, and of large ones.
    pub(crate) fn third(self) -> usize {
        match self.own {
            0..=4 => 0,
            5..=12 => 1,
            _ => 2,
        }
    }
}

/// Which macroblocks have another scale (§7.1.1.31).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Change {
    #[default]
    None,
    /// Those at some edges have this: at the left, the top, the right and the bottom.
    Edges([bool; 4], u8),
    /// Each says whether it has this one.
    Either(u8),
    /// Each says its own.
    Any,
}

impl Change {
    fn read(film: &Sequence, scale: Scale, bits: &mut Bits<'_>) -> Result<Self, Error> {
        let edges = match film.scales {
            Scales::One => return Ok(Self::None),
            Scales::Edges => [true; 4],
            Scales::Told => {
                if !bits.flag() {
                    return Ok(Self::None);
                }
                match bits.read(2) {
                    0 => [true; 4],
                    1 => match bits.read(2) {
                        0 => [true, true, false, false],
                        1 => [false, true, true, false],
                        2 => [false, false, true, true],
                        _ => [true, false, false, true],
                    },
                    2 => {
                        let one = bits.read(2);
                        [one == 0, one == 1, one == 2, one == 3]
                    }
                    _ if bits.flag() => [false; 4],
                    _ => return Ok(Self::Any),
                }
            }
        };
        let more = bits.small(3);
        let own = if more == 7 {
            bits.small(5)
        } else {
            scale.own.saturating_add(more).saturating_add(1)
        };
        if own == 0 || own > 31 {
            return Err(Error::Corrupt("a scale"));
        }
        if !crate::is_strict() && film.scales == Scales::Edges {
            return Ok(Self::None);
        }
        Ok(if edges == [false; 4] { Self::Either(own) } else { Self::Edges(edges, own) })
    }
}

/// How motions are told, and samples found that are between others (§7.1.1.32).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mode {
    /// They are of half samples.
    pub(crate) is_half: bool,
    /// Samples between others are only their mean.
    pub(crate) is_plain: bool,
    /// Macroblocks can have four.
    pub(crate) has_four: bool,
}

impl Mode {
    /// The four there are, in the order of table 46, and in that of table 47.
    const ALL: [[Self; 4]; 2] = {
        let plain = Self { is_half: true, is_plain: true, has_four: false };
        let one = Self { is_half: false, is_plain: false, has_four: false };
        let half = Self { is_half: true, is_plain: false, has_four: false };
        let four = Self { is_half: false, is_plain: false, has_four: true };
        [[plain, one, half, four], [one, four, half, plain]]
    };

    /// It, and in how much of its light the picture before is seen, if that is another: each field of it.
    fn read(
        scale: Scale,
        bits: &mut Bits<'_>,
        has_light: bool,
        by_field: bool,
    ) -> (Self, [Option<[u8; 2]>; 2]) {
        let [low, high] = &Self::ALL;
        let all = if scale.own > 12 { low } else { high };
        let own = |at: u32| {
            let own = usize::try_from(at).ok().and_then(|at| all.get(at));
            own.copied().unwrap_or_default()
        };
        // (So many zeros, and then a 1 that is left off after three.)
        let zeros = bits.zeros(3);
        if zeros < 3 || !has_light || !bits.flag() {
            return (own(zeros), [None; 2]);
        }
        let mode = own(bits.zeros(3));
        // (Table 109: of both fields, of the first, or of the second.)
        let is_both = !by_field || bits.flag();
        let is_second = !is_both && bits.flag();
        let light = Some([bits.small(6), bits.small(6)]);
        let lights = if !by_field {
            [light; 2]
        } else if is_both {
            [light, Some([bits.small(6), bits.small(6)])]
        } else if is_second {
            [None, light]
        } else {
            [light, None]
        };
        (mode, lights)
    }
}

/// How far motions go, in quarters of a sample (table 75): how many bits those have that are written out, and how many there are of
/// each sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reach {
    pub(crate) bits: [u32; 2],
    pub(crate) range: [i32; 2],
}

impl Reach {
    /// What holds where nothing is said: motions of 9 bits across and 8 down, in quarters of samples (table 75).
    const LEAST: Self = Self { bits: [9, 8], range: [256, 128] };

    fn read(bits: &mut Bits<'_>) -> Self {
        match bits.ones(3) {
            0 => Self::LEAST,
            1 => Self { bits: [10, 9], range: [512, 256] },
            2 => Self { bits: [12, 10], range: [2048, 512] },
            _ => Self { bits: [13, 11], range: [4096, 1024] },
        }
    }
}

/// Which blocks that are made of nothing else are made smooth where they meet (§8.5).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Smooth {
    #[default]
    None,
    All,
    /// Those of macroblocks that say so.
    Some(Plane),
}

/// What a picture says after that: which macroblocks are special, and which tables of codes are used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) smooth: Smooth,
    pub(crate) change: Change,
    /// Macroblocks that have four motions, that nothing is told of, that are made of both others as a third is of one, and whose
    /// numbers are told by how they differ.
    pub(crate) four: Plane,
    pub(crate) skipped: Plane,
    pub(crate) direct: Plane,
    /// Those of a field between others that are only made of the frame before.
    pub(crate) past: Plane,
    pub(crate) expected: Plane,
    /// And those that have the lines of one field after those of the other.
    pub(crate) lines: Plane,
    /// Which table motions have, and which one the patterns of blocks.
    pub(crate) motions: usize,
    pub(crate) patterns: usize,
    /// Which one what a macroblock is, and which of two motions, and of four, are not as expected: of pictures of two fields.
    pub(crate) kinds: usize,
    pub(crate) twos: usize,
    pub(crate) fours: usize,
    /// How all blocks are cut, if macroblocks do not say.
    pub(crate) cut: Option<u8>,
    /// Which set of codes blocks have: of brightness that are made of nothing else, and all others.
    pub(crate) sets: [usize; 2],
    pub(crate) firsts: usize,
}

impl Head {
    /// Reads it, right after what was [`Told`].
    pub(crate) fn read(
        film: &Sequence,
        told: &Told,
        size: (usize, usize),
        bits: &mut Bits<'_>,
    ) -> Result<Self, Error> {
        let mut own = Self::default();
        let scale = told.scale;
        let is_new = film.profile == Profile::Advanced;
        if film.is_smooth && scale.own > 8 && told.kind != Kind::Both {
            own.smooth = Smooth::All;
        }
        if told.kind.is_apart() {
            own.expected = Plane::Apart;
            if is_new {
                if told.lines == Lines::Mixed {
                    own.lines = Plane::read(size, bits)?;
                }
                own.expected = Plane::read(size, bits)?;
                if film.is_smooth && scale.own <= 8 {
                    own.smooth = match bits.ones(2) {
                        0 => Smooth::None,
                        1 => Smooth::All,
                        _ => Smooth::Some(Plane::read(size, bits)?),
                    };
                }
            }
            let colour = set(scale, bits);
            own.sets = [set(scale, bits), colour];
            own.firsts = bits.flag().into();
            if is_new {
                own.change = Change::read(film, scale, bits)?;
            }
        } else if told.lines == Lines::Fields {
            let table = |bits: &mut Bits<'_>, long| usize::from(bits.small(long));
            if told.kind == Kind::Both {
                own.past = Plane::read(size, bits)?;
            }
            own.kinds = table(bits, 3);
            own.motions = table(bits, if told.only.is_some() { 2 } else { 3 });
            own.patterns = table(bits, 3);
            if told.mode.has_four {
                own.fours = table(bits, 2);
            }
            own.inner(film, scale, bits)?;
        } else {
            if told.mode.has_four && told.lines == Lines::Whole {
                own.four = Plane::read(size, bits)?;
            }
            if told.kind == Kind::Both {
                own.direct = Plane::read(size, bits)?;
            }
            own.skipped = Plane::read(size, bits)?;
            let table = |bits: &mut Bits<'_>| usize::from(bits.small(2));
            if told.lines == Lines::Mixed {
                (own.kinds, own.motions) = (table(bits), table(bits));
                own.patterns = bits.small(3).into();
                own.twos = table(bits);
                if told.kind == Kind::Both || told.mode.has_four {
                    own.fours = table(bits);
                }
            } else {
                (own.motions, own.patterns) = (table(bits), table(bits));
            }
            own.inner(film, scale, bits)?;
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(own) }
    }

    /// What all pictures that are made of others say at the end.
    fn inner(&mut self, film: &Sequence, scale: Scale, bits: &mut Bits<'_>) -> Result<(), Error> {
        self.change = Change::read(film, scale, bits)?;
        self.cut = Some(0);
        if film.has_cuts {
            self.cut = bits.flag().then(|| bits.small(2));
        }
        self.sets = [set(scale, bits); 2];
        self.firsts = bits.flag().into();
        Ok(())
    }
}

fn low_u8(own: u32) -> u8 {
    u8::try_from(own).unwrap_or(0)
}

/// Which of [`crate::tables::SETS`]: the first is another where scales are large.
fn set(scale: Scale, bits: &mut Bits<'_>) -> usize {
    match bits.ones(2) {
        0 if scale.index > 8 => 0,
        0 => 1,
        own => usize::try_from(own).unwrap_or(0).saturating_add(1),
    }
}
