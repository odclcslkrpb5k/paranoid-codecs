//! What is said of many pictures at once: the parameters of a sequence and of a picture (§7.3.2, Annex E).

use crate::bits::Bits;
use crate::{Colour, Error, many};

/// The most frames that others are made of (§A.3.1).
pub(crate) const FRAMES: usize = 16;
/// The largest side in macroblocks: 16,384 pixels, as there are none larger in any level, 139 by 8 times that being the limit of the
/// highest (Table A-1).
const SIDE: u32 = 1024;
/// The most kinds of macroblocks a picture's are sorted into (`num_slice_groups_minus1` + 1, §A.2.1).
const GROUPS: usize = 8;

/// Weights of coefficients, in the order in which these are stored: for 4 by 4 (of a picture's own macroblocks, of brightness and
/// the two colours, and then of those made of others), and 8 by 8 (by turns).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weights {
    pub small: [[u8; 16]; 6],
    pub large: [[u8; 64]; 6],
}

/// All coefficients weigh the same (`Flat_4x4_16`).
const FLAT: Weights = Weights { small: [[16; 16]; 6], large: [[16; 64]; 6] };
/// The usual weights (Tables 7-3 and 7-4): of a picture's own macroblocks, and of those made of others.
const SMALL: [[u8; 16]; 2] = [
    [6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42],
    [10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34],
];
/// The same for 8 by 8.
const LARGE: [[u8; 64]; 2] = [
    [
        6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25,
        25, 25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31,
        31, 31, 31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
    ],
    [
        9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22,
        22, 22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27,
        27, 27, 27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
    ],
];
const USUAL: Weights = Weights {
    small: [SMALL[0], SMALL[0], SMALL[0], SMALL[1], SMALL[1], SMALL[1]],
    large: [LARGE[0], LARGE[1], LARGE[0], LARGE[1], LARGE[0], LARGE[1]],
};

impl Weights {
    /// Reads those that are told, `large` of them being of 8 by 8. One that is not is that before it of its kind; the first of a kind
    /// is that of `others` (the fall-back rules of Table 7-2).
    fn read(bits: &mut Bits<'_>, large: usize, others: &Self) -> Self {
        let mut own = *others;
        for at in 0..6usize {
            let usual = USUAL.small.get(at).copied().unwrap_or([16; 16]);
            let before = at.checked_sub(1).filter(|_| at != 3).and_then(|at| own.small.get(at));
            let before = before.copied();
            if let Some(slot) = own.small.get_mut(at) {
                *slot = list(bits, &usual, &before.unwrap_or(*slot));
            }
        }
        for at in 0..6usize {
            let usual = USUAL.large.get(at).copied().unwrap_or([16; 64]);
            let before = at.checked_sub(2).and_then(|at| own.large.get(at)).copied();
            if let Some(slot) = own.large.get_mut(at) {
                let before = before.unwrap_or(*slot);
                *slot = if at < large { list(bits, &usual, &before) } else { before };
            }
        }
        own
    }
}

/// A list of weights, if it is told (§7.3.2.1.1.1).
fn list<const N: usize>(bits: &mut Bits<'_>, usual: &[u8; N], before: &[u8; N]) -> [u8; N] {
    if !bits.flag() {
        return *before;
    }
    let mut own = [0; N];
    let mut last = 8u8;
    let mut is_same = false;
    for (at, to) in own.iter_mut().enumerate() {
        if !is_same {
            // (By its lowest eight bits, as it goes round at 256.)
            let next = last.wrapping_add(bits.signed().to_le_bytes()[0]);
            is_same = next == 0;
            if is_same && at == 0 {
                return *usual;
            }
            last = if is_same { last } else { next };
        }
        *to = last;
    }
    own
}

/// How the order in which pictures are shown is told (§8.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::large_enum_variant, reason = "a `Box` ends the program where there is no memory")]
pub enum Order {
    /// Each picture tells it, in so many bits.
    Told { bits: u32 },
    /// By the count of those before: what is added for each in turn, for all in a round, for one that none are made of, and for the
    /// lower field; and whether pictures say nothing more.
    Counted { steps: [i32; 255], count: u8, round: i32, spare: i32, lower: i32, is_silent: bool },
    /// As they come.
    Same,
}

/// The parameters of a sequence (§7.4.2.1.1), as far as they are of use.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each is a flag of the header")]
#[non_exhaustive]
pub struct Sequence {
    pub id: u8,
    pub profile: u8,
    /// The six bits after it, the first being the highest.
    pub constraints: u8,
    pub level: u8,
    /// How samples of colour are stored: 0 none, 1 for each four pixels, 2 for each two, 3 for each.
    pub chroma: u8,
    /// All three planes are stored like brightness, each in slices of its own.
    pub is_apart: bool,
    /// Bits of a sample, of brightness and colour.
    pub depths: [u8; 2],
    /// The finest quantizer is none at all, and there is no transform.
    pub has_lossless: bool,
    pub weights: Option<Weights>,
    /// A frame's number has so many bits.
    pub number_bits: u32,
    pub order: Order,
    /// The most frames that are held to make others of.
    pub frames: u8,
    /// Numbers of frames may be left out.
    pub has_gaps: bool,
    /// In macroblocks of 16 by 16: how many in a row, and how many rows a frame has.
    pub across: u32,
    pub down: u32,
    /// There are only frames, no fields.
    pub is_whole: bool,
    /// Pairs of macroblocks may be of lines of one field each, within a frame.
    pub is_mixed: bool,
    /// Vectors that are taken from another picture come from its corners only.
    pub is_coarse: bool,
    /// How much of the picture is not shown: left, right, top and bottom, in pixels.
    pub crop: [u32; 4],
    /// How wide a pixel is, and how high.
    pub pixel: Option<(u32, u32)>,
    pub colour: Option<Colour>,
    pub is_full_range: bool,
    /// Where samples of colour are among the others (Annex E, `chroma_sample_loc_type_top_field`): 0 is usual.
    pub chroma_place: u8,
    /// Frames a second, as a fraction, if it says so.
    pub rate: Option<(u32, u32)>,
    /// The most frames that are decoded before one, and shown after it, if it says so.
    pub late: Option<u8>,
}

/// Widths and heights of a pixel, by their numbers (Table E-1).
const PIXELS: [(u32, u32); 17] = [
    (0, 0),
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
    (4, 3),
    (3, 2),
    (2, 1),
];
/// The number that says that they follow (`Extended_SAR`).
const PIXEL_TOLD: u8 = 255;
/// Profiles whose header has a part of its own (§7.3.2.1.1).
const HIGH: [u8; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

impl Sequence {
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let bits = &mut Bits::new(data);
        let (profile, flags, level) = (bits.byte(), bits.byte(), bits.byte());
        let id = bits.small(31, "the number of a sequence")?;
        let (mut chroma, mut is_apart, mut depths, mut has_lossless) = (1, false, [8, 8], false);
        let mut weights = None;
        if HIGH.contains(&profile) {
            chroma = bits.small(3, "how colour is stored")?;
            is_apart = chroma == 3 && bits.flag();
            for to in &mut depths {
                *to = bits.small(6, "how many bits a sample has")?.saturating_add(8);
            }
            has_lossless = bits.flag();
            if bits.flag() {
                weights = Some(Weights::read(bits, if chroma == 3 { 6 } else { 2 }, &USUAL));
            }
        }
        let number_bits = bits.most(12, "how frames are numbered")?.saturating_add(4);
        let order = Order::read(bits)?;
        let frames = bits.small(16, "how many frames are held")?;
        let has_gaps = bits.flag();
        let across = bits.most(SIDE.saturating_sub(1), "a width")?.saturating_add(1);
        let units = bits.most(SIDE.saturating_sub(1), "a height")?.saturating_add(1);
        let is_whole = bits.flag();
        let is_mixed = !is_whole && bits.flag();
        let is_coarse = bits.flag();
        let mut own = Self {
            id,
            profile,
            constraints: flags.wrapping_shr(2),
            level,
            chroma,
            is_apart,
            depths,
            has_lossless,
            weights,
            number_bits,
            order,
            frames,
            has_gaps,
            across,
            down: if is_whole { units } else { units.saturating_mul(2) },
            is_whole,
            is_mixed,
            is_coarse,
            crop: [0; 4],
            pixel: None,
            colour: None,
            is_full_range: false,
            chroma_place: 0,
            rate: None,
            late: None,
        };
        if bits.flag() {
            own.crop(bits)?;
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        // (What follows is of use, but nothing is decoded by it. So it may be cut off, as some programs do.)
        if bits.flag() {
            own.show(bits);
        }
        Ok(own)
    }

    fn crop(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let is_colour = |chroma: &[u8]| chroma.contains(&self.chroma) && !self.is_apart;
        let across = if is_colour(&[1, 2]) { 2 } else { 1 };
        let lines = if self.is_whole { 1u32 } else { 2 };
        let down = if is_colour(&[1]) { lines.saturating_mul(2) } else { lines };
        for (to, by) in self.crop.iter_mut().zip([across, across, down, down]) {
            *to = bits.long().saturating_mul(by);
        }
        let [left, right, top, bottom] = self.crop;
        let is_all = left.saturating_add(right) >= self.across.saturating_mul(16)
            || top.saturating_add(bottom) >= self.down.saturating_mul(16);
        if is_all { Err(Error::Corrupt("a picture of which nothing is shown")) } else { Ok(()) }
    }

    /// Reads how pictures are to be shown (§E.1.1).
    fn show(&mut self, bits: &mut Bits<'_>) {
        if bits.flag() {
            let kind = bits.byte();
            let own = if kind == PIXEL_TOLD {
                Some((bits.number(16), bits.number(16)))
            } else {
                PIXELS.get(usize::from(kind)).copied()
            };
            self.pixel = own.filter(|own| own.0 > 0 && own.1 > 0);
        }
        // (Whether what is near the edges can be left out.)
        if bits.flag() {
            bits.skip(1);
        }
        if bits.flag() {
            bits.skip(3);
            self.is_full_range = bits.flag();
            if bits.flag() {
                let (primaries, transfer) = (bits.byte(), bits.byte());
                self.colour = Some(Colour { primaries, transfer, matrix: bits.byte() });
            }
        }
        if bits.flag() {
            self.chroma_place = u8::try_from(bits.long()).unwrap_or(0);
            bits.long();
        }
        if bits.flag() {
            // (Of fields, of which a frame has two.)
            let (over, by) = (bits.number(32), bits.number(32));
            let is_told = over > 0 && by > 0;
            self.rate = is_told.then_some((by, over.saturating_mul(2)));
            bits.skip(1);
        }
        // (How fast bytes come, twice at the most.)
        let mut is_told = false;
        for _ in 0..2 {
            if bits.flag() {
                is_told = true;
                let count = bits.long().min(31);
                bits.skip(8);
                for _ in 0..=count {
                    bits.long();
                    bits.long();
                    bits.skip(1);
                }
                bits.skip(20);
            }
        }
        bits.skip(if is_told { 2 } else { 1 });
        if bits.flag() {
            bits.skip(1);
            for _ in 0..4 {
                bits.long();
            }
            let late = u8::try_from(bits.long()).ok();
            self.late = late.filter(|own| usize::from(*own) <= FRAMES && !bits.is_over());
        }
    }

    /// The most frames that are stored before one and shown after it: as it says, or else as many as may be held (§E.2.1, `max_num_reorder_frames`).
    pub(crate) fn late(&self) -> usize {
        /// The third flag after the profile (`constraint_set3_flag`): with these profiles, that no picture is made of others, and with the first, that the
        /// level is 1b and not 1.1.
        const THIRD: u8 = 0b100;
        const ALONE: [u8; 6] = [44, 86, 100, 110, 122, 244];
        /// How many macroblocks may be held from each level on (table A-1, `MaxDpbMbs`).
        const ROOM: [(u8, u32); 14] = [
            (0, 396),
            (11, 900),
            (12, 2376),
            (21, 4752),
            (22, 8100),
            (31, 18_000),
            (32, 20_480),
            (40, 32_768),
            (42, 34_816),
            (50, 110_400),
            (51, 184_320),
            (60, 696_320),
            (63, u32::MAX),
            (u8::MAX, u32::MAX),
        ];
        if let Some(own) = self.late {
            return own.into();
        }
        let is_told = self.constraints & THIRD != 0;
        if self.order == Order::Same || is_told && ALONE.contains(&self.profile) {
            return 0;
        }
        let level = if is_told && self.level == 11 { 10 } else { self.level };
        let room = ROOM.iter().take_while(|own| own.0 <= level).last().map_or(0, |own| own.1);
        let room = room.checked_div(self.across.saturating_mul(self.down)).unwrap_or(0);
        // (Films that hold more than their level allows are made.)
        usize::try_from(room).unwrap_or(FRAMES).max(self.frames.into()).min(FRAMES)
    }

    /// Whether pictures have samples of colour that are stored as such (`ChromaArrayType`): 0 if not.
    pub(crate) fn colours(&self) -> u8 {
        if self.is_apart { 0 } else { self.chroma }
    }
}

impl Order {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        Ok(match bits.small(2, "how the order of pictures is told")? {
            0 => Self::Told { bits: bits.most(12, "how the order is told")?.saturating_add(4) },
            1 => {
                let is_silent = bits.flag();
                let (spare, lower) = (bits.signed(), bits.signed());
                let count = bits.small(255, "a round of pictures")?;
                let mut steps = [0; 255];
                for to in steps.iter_mut().take(count.into()) {
                    *to = bits.signed();
                }
                let round = steps.iter().fold(0i32, |sum, own| sum.wrapping_add(*own));
                Self::Counted { steps, count, round, spare, lower, is_silent }
            }
            _ => Self::Same,
        })
    }
}

/// Into which kinds the macroblocks of a picture are sorted, so that slices are of one kind each (§8.2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Groups {
    /// All are of one.
    One,
    /// So many of each by turns.
    Turns { runs: [u32; GROUPS], count: usize },
    /// Scattered.
    Scattered { count: u32 },
    /// In rectangles, from one macroblock to another; the last is of what is left.
    Squares { corners: [(u32, u32); GROUPS], count: usize },
    /// Two, of which one grows by so many from picture to picture: how (3 to 5), and whether the other way round.
    Growing { how: u8, is_back: bool, by: u32 },
    /// As it is told for each.
    Each(Vec<u8>),
}

/// The parameters of a picture (§7.4.2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each is a flag of the header")]
#[non_exhaustive]
pub struct Parameters {
    pub id: u8,
    /// Whose sequence's.
    pub sequence: u8,
    /// Numbers are stored by their likelihood (CABAC), and not in codes of whole bits (CAVLC).
    pub is_arithmetic: bool,
    /// Slices say more about the order of the two fields of a frame.
    pub has_order: bool,
    pub(crate) groups: Groups,
    /// How many frames slices choose from, if they do not say it.
    pub counts: [u8; 2],
    /// Slices made of one frame each have weights for them; and those made of two: 0 not, 1 told, 2 by their distance.
    pub is_weighted: bool,
    pub weighting: u8,
    /// The quantizer that slices begin with, and that for switching.
    pub quantizer: i8,
    pub switching: i8,
    /// What is added to it for each colour.
    pub offsets: [i8; 2],
    /// Slices say how edges are smoothed.
    pub has_smoothing: bool,
    /// What is made of its own picture is not made of parts that are made of others.
    pub is_strict: bool,
    pub has_spares: bool,
    /// Macroblocks may have transforms of 8 by 8.
    pub has_large: bool,
    pub weights: Weights,
}

impl Parameters {
    /// Which sequence they are for.
    pub(crate) fn whose(data: &[u8]) -> Result<(u8, u8), Error> {
        let bits = &mut Bits::new(data);
        let id = bits.small(255, "the number of a picture's parameters")?;
        Ok((id, bits.small(31, "the number of a sequence")?))
    }

    pub(crate) fn read(data: &[u8], of: &Sequence) -> Result<Self, Error> {
        let (id, sequence) = Self::whose(data)?;
        let bits = &mut Bits::new(data);
        bits.long();
        bits.long();
        let (is_arithmetic, has_order) = (bits.flag(), bits.flag());
        let groups = Groups::read(bits, of)?;
        let mut counts = [0; 2];
        for to in &mut counts {
            *to = bits.small(31, "how many frames to choose from")?.saturating_add(1);
        }
        let is_weighted = bits.flag();
        let weighting = u8::try_from(bits.number(2)).unwrap_or(0);
        if weighting > 2 {
            return Err(Error::Corrupt("how two pictures are weighed"));
        }
        // (With more bits than eight it can be lower, by six for each. The first number is 26 less.)
        let more = of.depths[0].saturating_sub(8).saturating_mul(6);
        let least = (-26i8).saturating_sub_unsigned(more);
        let quantizer = bits.within((least, 25), "a quantizer")?.saturating_add(26);
        let switching = bits.within((-26, 25), "a quantizer")?.saturating_add(26);
        let first = bits.within((-12, 12), "a quantizer of colour")?;
        let (has_smoothing, is_strict, has_spares) = (bits.flag(), bits.flag(), bits.flag());
        let mut own = Self {
            id,
            sequence,
            is_arithmetic,
            has_order,
            groups,
            counts,
            is_weighted,
            weighting,
            quantizer,
            switching,
            offsets: [first; 2],
            has_smoothing,
            is_strict,
            has_spares,
            has_large: false,
            weights: of.weights.unwrap_or(FLAT),
        };
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        if bits.has_more() {
            own.has_large = bits.flag();
            if bits.flag() {
                let most = if of.chroma == 3 { 6 } else { 2 };
                let large = if own.has_large { most } else { 0 };
                // (If the sequence has none, those that are not told are the usual ones.)
                own.weights = Weights::read(bits, large, &of.weights.unwrap_or(USUAL));
            }
            own.offsets[1] = bits.within((-12, 12), "a quantizer of colour")?;
        }
        Ok(own)
    }
}

impl Groups {
    fn read(bits: &mut Bits<'_>, of: &Sequence) -> Result<Self, Error> {
        let count = bits.most(7, "how many groups of slices there are")?;
        if count == 0 {
            return Ok(Self::One);
        }
        let units = if of.is_whole { of.down } else { of.down.wrapping_shr(1) };
        let units = units.saturating_mul(of.across);
        let all = usize::try_from(count).unwrap_or(0).saturating_add(1);
        let wrong = "a group of slices";
        Ok(match bits.small(6, wrong)? {
            0 => {
                let mut runs = [0; GROUPS];
                for to in runs.iter_mut().take(all) {
                    *to = bits.most(units, wrong)?.saturating_add(1);
                }
                Self::Turns { runs, count: all }
            }
            1 => Self::Scattered { count: count.saturating_add(1) },
            2 => {
                let mut corners = [(0, 0); GROUPS];
                for to in corners.iter_mut().take(all.saturating_sub(1)) {
                    *to = (bits.most(units, wrong)?, bits.most(units, wrong)?);
                }
                Self::Squares { corners, count: all }
            }
            how @ 3..=5 => {
                let is_back = bits.flag();
                Self::Growing { how, is_back, by: bits.most(units, wrong)?.saturating_add(1) }
            }
            _ => {
                let told = bits.long().saturating_add(1);
                if told != units {
                    return Err(Error::Corrupt(wrong));
                }
                let long = u32::BITS.saturating_sub(count.leading_zeros());
                let mut each = many(usize::try_from(units).unwrap_or(0), 0u8)?;
                for to in &mut each {
                    *to = u8::try_from(bits.number(long)).unwrap_or(0);
                }
                Self::Each(each)
            }
        })
    }
}
