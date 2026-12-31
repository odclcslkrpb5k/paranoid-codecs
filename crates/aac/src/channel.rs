//! The waves of one channel, as a frame stores them (ISO/IEC 14496-3, 4.4.2.7 and 4.6.1 to 4.6.4).

use crate::bits::Bits;
use crate::books::Books;
use crate::config::Kind;
use crate::numbers::{Bands, SHORT_BANDS, SHORTS};
use crate::shape::{self, Filter};
use crate::transform::LONG;

/// Bands of a frame at the most, of all groups of its blocks.
pub(crate) const ALL_BANDS: usize = SHORTS * SHORT_BANDS;
/// Filters of a block at the most.
pub(crate) const FILTERS: usize = 3;
/// The kinds of bands that have no waves: made of noise, and of the other channel's, upside down or not.
pub(crate) const NOISE: u8 = 13;
pub(crate) const UPSIDE: u8 = 14;
pub(crate) const SAME: u8 = 15;
/// A factor of so much makes waves as large as they are stored: each one more by the fourth root of 2 (4.6.2.3.3).
pub(crate) const FACTOR: i32 = 100;
/// How much less than the first factor the first noise's is (4.6.13.3), with what makes its 9 bits be of both signs.
const FIRST_NOISE: i32 = 90 + 256;
/// The largest number of a wave (4.6.1.3).
const LARGEST: u32 = 8191;
/// Bands that can be foretold from what was some time before, at the most (`MAX_LTP_LONG_SFB`).
const LATER_BANDS: usize = 40;

/// How a frame is cut into blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sequence {
    #[default]
    Long,
    /// Long, but the next is short.
    Start,
    /// Eight short ones.
    Short,
    /// Long, but the last was short.
    Stop,
    /// Long, but both the last and the next are short.
    Both,
}

impl Sequence {
    fn read(bits: &mut Bits<'_>) -> Self {
        match bits.read(2) {
            0 => Self::Long,
            1 => Self::Start,
            2 => Self::Short,
            _ => Self::Stop,
        }
    }

    /// What it is after a frame that ended with a short window, or not: only USAC has [`Self::Both`], and stores it like [`Self::Start`].
    pub(crate) fn after(self, was_short: bool) -> Self {
        if was_short && self == Self::Start { Self::Both } else { self }
    }
}

/// Which bands are foretold from the frames before.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Foretold {
    /// The group of waves for which all begins anew, from 1.
    pub(crate) group: usize,
    pub(crate) bands: u64,
}

/// Which bands are foretold from the sound some time before.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Later {
    pub(crate) lag: usize,
    /// How loud that is: a number of a table.
    pub(crate) gain: usize,
    pub(crate) bands: u64,
}

/// How a frame's blocks are.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Info {
    pub(crate) sequence: Sequence,
    /// The second half of its blocks' window is the steeper one (Kaiser-Bessel).
    pub(crate) is_steep: bool,
    /// How many bands have waves.
    pub(crate) bands: usize,
    /// How many blocks each group has.
    pub(crate) groups: [u8; SHORTS],
    pub(crate) foretold: Foretold,
    pub(crate) later: [Option<Later>; 2],
}

/// A number whose lowest bits say whether bands have something, the first band's being the lowest.
pub(crate) fn flags(bits: &mut Bits<'_>, count: usize) -> u64 {
    (0..count).fold(0, |all, at| {
        let one = u64::from(bits.flag());
        all | one.wrapping_shl(u32::try_from(at).unwrap_or(0))
    })
}

pub(crate) fn has(flags: u64, band: usize) -> bool {
    flags.checked_shr(u32::try_from(band).unwrap_or(u32::MAX)).unwrap_or(0) & 1 == 1
}

impl Info {
    pub(crate) fn is_short(&self) -> bool {
        self.sequence == Sequence::Short
    }

    /// Reads that of USAC, where nothing is foretold so.
    pub(crate) fn plain(bits: &mut Bits<'_>, bands: &[Bands; 2]) -> Option<Self> {
        let mut own = Self::default();
        own.read_blocks(bits, bands)?;
        Some(own)
    }

    /// Reads which blocks there are, and how many bands of them have waves.
    fn read_blocks(&mut self, bits: &mut Bits<'_>, [long, short]: &[Bands; 2]) -> Option<()> {
        self.sequence = Sequence::read(bits);
        self.is_steep = bits.flag();
        if !self.is_short() {
            self.bands = bits.count(6);
            if let Some(first) = self.groups.first_mut() {
                *first = 1;
            }
            return (self.bands <= long.count).then_some(());
        }
        self.bands = bits.count(4);
        let mut group = 0usize;
        for at in 0..SHORTS {
            if at > 0 && !bits.flag() {
                group = group.saturating_add(1);
            }
            if let Some(own) = self.groups.get_mut(group) {
                *own = own.saturating_add(1);
            }
        }
        (self.bands <= short.count).then_some(())
    }

    /// Reads it; for both channels of a pair if `is_common`.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        kind: Kind,
        bands: &[Bands; 2],
        is_common: bool,
    ) -> Option<Self> {
        let [long, _] = bands;
        let mut own = Self::default();
        bits.skip(1);
        own.read_blocks(bits, bands)?;
        if !own.is_short() && bits.flag() {
            match kind {
                Kind::Plain => return None,
                Kind::Main => {
                    if bits.flag() {
                        own.foretold.group = bits.count(5);
                        if !(1..=30).contains(&own.foretold.group) {
                            return None;
                        }
                    }
                    own.foretold.bands = flags(bits, own.bands.min(long.foretold));
                }
                Kind::Later => {
                    let count = if is_common { 2 } else { 1 };
                    for to in own.later.iter_mut().take(count) {
                        *to = bits.flag().then(|| Later {
                            lag: bits.count(11),
                            gain: bits.count(3),
                            bands: flags(bits, own.bands.min(LATER_BANDS)),
                        });
                    }
                }
            }
        }
        Some(own)
    }

    /// The groups of blocks: the number of each, its first block and how many it has.
    pub(crate) fn groups(&self) -> impl Iterator<Item = (usize, usize, usize)> + use<> {
        let mut first = 0usize;
        self.groups.into_iter().take_while(|own| *own > 0).enumerate().map(move |(at, count)| {
            let count = usize::from(count);
            let own = (at, first, count);
            first = first.saturating_add(count);
            own
        })
    }
}

/// Two to the power of so many quarters.
pub(crate) fn quarters(own: i32) -> f32 {
    /// Those of the first four.
    const ROOTS: [f32; 4] = [1.0, 1.189_207_1, std::f32::consts::SQRT_2, 1.681_792_8];
    let own = own.clamp(-480, 480);
    let whole = own.wrapping_shr(2).wrapping_add(127);
    let whole = f32::from_bits(u32::try_from(whole).unwrap_or(0).wrapping_shl(23));
    let rest = usize::try_from(own & 3).unwrap_or(0);
    ROOTS.get(rest).copied().unwrap_or(1.0) * whole
}

/// A frame's waves of one channel.
#[derive(Clone, Debug)]
pub(crate) struct Channel {
    pub(crate) info: Info,
    /// The kind of each band, those of the second group being [`SHORT_BANDS`] after those of the first.
    pub(crate) kinds: [u8; ALL_BANDS],
    /// How large its waves are, or its noise, or what it has of the other channel: in fourth roots of 2.
    pub(crate) factors: [i16; ALL_BANDS],
    /// The filters of each block.
    pub(crate) filters: [[Filter; FILTERS]; SHORTS],
    /// Its waves: those of short blocks one block after the other.
    pub(crate) waves: [f32; LONG],
}

impl Channel {
    pub(crate) fn new() -> Self {
        Self {
            info: Info::default(),
            kinds: [0; ALL_BANDS],
            factors: [0; ALL_BANDS],
            filters: [[Filter::default(); FILTERS]; SHORTS],
            waves: [0.0; LONG],
        }
    }

    /// Nothing is to be heard of it, and it goes on as it was.
    pub(crate) fn silence(&mut self) {
        let is_steep = self.info.is_steep;
        self.info = Info { is_steep, ..Info::default() };
        self.kinds.fill(0);
        self.filters = [[Filter::default(); FILTERS]; SHORTS];
        self.waves.fill(0.0);
    }

    /// The bands of its blocks.
    pub(crate) fn bands<'a>(&self, bands: &'a [Bands; 2]) -> &'a Bands {
        let [long, short] = bands;
        if self.info.is_short() { short } else { long }
    }

    /// Reads all of it. `common` is what it has in common with another.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        books: &Books,
        kind: Kind,
        bands: &[Bands; 2],
        common: Option<Info>,
    ) -> Option<()> {
        let first = bits.number(8);
        self.info = match common {
            Some(own) => own,
            None => Info::read(bits, kind, bands, false)?,
        };
        let own = *self.bands(bands);
        self.read_kinds(bits)?;
        self.read_factors(bits, books, first)?;
        let mut pulses = Pulses::default();
        if bits.flag() {
            if self.info.is_short() {
                return None;
            }
            pulses = Pulses::read(bits, &own)?;
        }
        self.filters = [[Filter::default(); FILTERS]; SHORTS];
        if bits.flag() {
            let is_short = self.info.is_short();
            let blocks = if is_short { SHORTS } else { 1 };
            let sizes = shape::sizes(is_short, kind == Kind::Main);
            for filters in self.filters.iter_mut().take(blocks) {
                Filter::read(filters, bits, sizes, own.count)?;
            }
        }
        // (Only streams of a kind that nobody has are cut into four bands of sound.)
        if bits.flag() {
            return None;
        }
        self.read_waves(bits, books, &own, &pulses)?;
        (!bits.is_over()).then_some(())
    }

    /// The kinds of all bands, stored as runs of the same (4.4.2.7, `section_data`).
    fn read_kinds(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        self.kinds.fill(0);
        let (size, most) = if self.info.is_short() { (3, 7) } else { (5, 31) };
        for (group, _, _) in self.info.groups() {
            let from = group.saturating_mul(SHORT_BANDS);
            let to = self.kinds.get_mut(from..from.saturating_add(self.info.bands))?;
            let mut left = to;
            while !left.is_empty() {
                let kind = bits.small(4);
                let mut count = 0usize;
                loop {
                    let more = bits.count(size);
                    count = count.saturating_add(more);
                    if more != most {
                        break;
                    }
                }
                if kind == 12 || bits.is_over() {
                    return None;
                }
                let (own, rest) = left.split_at_mut_checked(count)?;
                own.fill(kind);
                left = rest;
            }
        }
        Some(())
    }

    /// The factors of all bands, each stored as how much more it is than the last of its kind.
    fn read_factors(&mut self, bits: &mut Bits<'_>, books: &Books, first: i32) -> Option<()> {
        let mut factor = first;
        let mut noise = None;
        let mut side = 0i32;
        for (group, _, _) in self.info.groups() {
            let from = group.saturating_mul(SHORT_BANDS);
            let all = from..from.saturating_add(self.info.bands);
            let to = self.factors.get_mut(all.clone())?;
            for (kind, to) in self.kinds.get(all)?.iter().zip(to) {
                let own = match *kind {
                    0 => 0,
                    NOISE => {
                        let own = match noise {
                            Some(last) => books.steps.step(bits, 60).saturating_add(last),
                            None => {
                                first.saturating_add(bits.number(9)).saturating_sub(FIRST_NOISE)
                            }
                        };
                        noise = Some(own);
                        own
                    }
                    UPSIDE | SAME => {
                        side = side.saturating_add(books.steps.step(bits, 60));
                        side
                    }
                    _ => {
                        factor = factor.saturating_add(books.steps.step(bits, 60));
                        if !(0..=255).contains(&factor) {
                            return None;
                        }
                        factor
                    }
                };
                *to = i16::try_from(own).ok()?;
            }
        }
        Some(())
    }

    /// The waves themselves: whole numbers, whose powers of 4/3 times a factor they are.
    fn read_waves(
        &mut self,
        bits: &mut Bits<'_>,
        books: &Books,
        bands: &Bands,
        pulses: &Pulses,
    ) -> Option<()> {
        self.waves.fill(0.0);
        for (group, block, count) in self.info.groups() {
            for band in 0..self.info.bands {
                let at = group.saturating_mul(SHORT_BANDS).saturating_add(band);
                let kind = self.kinds.get(at).copied()?;
                let Some(book) =
                    usize::from(kind).checked_sub(1).and_then(|at| books.waves.get(at))
                else {
                    continue;
                };
                let by = quarters(i32::from(self.factors.get(at).copied()?).wrapping_sub(FACTOR));
                for block in block..block.saturating_add(count) {
                    let from = block.saturating_mul(bands.waves);
                    let own = bands.of(band);
                    let own = from.saturating_add(own.start)..from.saturating_add(own.end);
                    let to = self.waves.get_mut(own)?;
                    match kind {
                        1 | 2 => {
                            for to in to.as_chunks_mut::<4>().0 {
                                let four = book.read(bits);
                                *to = [0u32, 2, 4, 6]
                                    .map(|at| f32::from(four.wrapping_shr(at) & 3) - 1.0);
                            }
                        }
                        3 | 4 => {
                            for to in to.as_chunks_mut::<4>().0 {
                                let four = book.read(bits);
                                *to = [0u32, 2, 4, 6]
                                    .map(|at| signed(books.power(four.wrapping_shr(at) & 3), bits));
                            }
                        }
                        5 | 6 => {
                            for to in to.as_chunks_mut::<2>().0 {
                                let two = book.read(bits);
                                *to = [0u32, 4].map(|at| {
                                    let own = two.wrapping_shr(at) & 15;
                                    let size = books.power(own.abs_diff(4));
                                    if own < 4 { -size } else { size }
                                });
                            }
                        }
                        7..=10 => {
                            for to in to.as_chunks_mut::<2>().0 {
                                let two = book.read(bits);
                                *to = [0u32, 4]
                                    .map(|at| signed(books.power(two.wrapping_shr(at) & 15), bits));
                            }
                        }
                        _ => {
                            for to in to.as_chunks_mut::<2>().0 {
                                let two = book.read(bits);
                                let two = [two & 31, two.wrapping_shr(5) & 31];
                                let signs = two.map(|own| own != 0 && bits.flag());
                                let mut all = [0.0; 2];
                                for ((to, own), is_less) in all.iter_mut().zip(two).zip(signs) {
                                    let own = if own == 16 { escape(bits)? } else { own };
                                    let size = books.power(own);
                                    *to = if is_less { -size } else { size };
                                }
                                *to = all;
                            }
                        }
                    }
                    for to in to {
                        *to *= by;
                    }
                }
                if bits.is_over() {
                    return None;
                }
            }
        }
        if pulses.count > 0 {
            self.add(books, bands, pulses);
        }
        Some(())
    }

    /// Makes some waves larger that were stored smaller than they are (4.6.5).
    fn add(&mut self, books: &Books, bands: &Bands, pulses: &Pulses) {
        for (at, more) in pulses.all.iter().take(pulses.count) {
            let band = (0..self.info.bands).find(|own| bands.of(*own).contains(at));
            let Some(band) = band else { continue };
            // (Bands of another kind have no numbers.)
            if !self.kinds.get(band).is_some_and(|own| (1..NOISE).contains(own)) {
                continue;
            }
            let factor = self.factors.get(band).copied().unwrap_or(0);
            let by = quarters(i32::from(factor).wrapping_sub(FACTOR));
            let Some(wave) = self.waves.get_mut(*at) else { continue };
            let size = books.root(wave.abs() / by);
            let new = books.power(size.saturating_add(*more)) * by;
            *wave = if *wave > 0.0 { new } else { -new };
        }
    }
}

#[inline]
fn signed(own: f32, bits: &mut Bits<'_>) -> f32 {
    if own == 0.0 || !bits.flag() { own } else { -own }
}

/// A number from 16 on: as many ones as it has bits more than 4, a zero, and those bits.
fn escape(bits: &mut Bits<'_>) -> Option<u16> {
    let ones = bits.next().leading_ones();
    let size = u8::try_from(ones.saturating_add(4)).ok()?;
    bits.skip(usize::try_from(ones).unwrap_or(0).saturating_add(1));
    let own = 1u32.checked_shl(size.into())?.saturating_add(bits.read(size));
    (own <= LARGEST).then(|| u16::try_from(own).ok()).flatten()
}

/// Waves that are larger than they are stored.
#[derive(Clone, Copy, Debug, Default)]
struct Pulses {
    count: usize,
    /// Which, and by how much.
    all: [(usize, u16); 4],
}

impl Pulses {
    fn read(bits: &mut Bits<'_>, bands: &Bands) -> Option<Self> {
        let count = bits.count(2).saturating_add(1);
        let mut own = Self { count, ..Self::default() };
        let band = bits.count(6);
        let mut at = (band < bands.count).then(|| bands.start(band))?;
        for to in own.all.iter_mut().take(count) {
            at = at.saturating_add(bits.count(5));
            *to = (at, u16::from(bits.small(4)));
        }
        (at < bands.waves).then_some(own)
    }
}
