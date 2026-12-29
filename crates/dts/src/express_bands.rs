//! What a frame of DTS Express says of the bands of its channels (9.6.3): how loud each is when, and what is in it.
//!
//! The steps that the text gives do not read real streams everywhere (README.md); where they do not, this does what `FFmpeg`'s decoder does.

use crate::express_bits::{Books, Low};
use crate::express_numbers::SHARES;

/// Bands at the most.
pub(crate) const BANDS: usize = 32;
/// Samples of a band in a frame.
pub(crate) const TIMES: usize = 128;
/// Samples that are kept of the frame before: a prediction needs eight, and a short transform four.
pub(crate) const PAST: usize = 8;
/// Of each band what is kept, and those of a frame.
pub(crate) const ALL: usize = PAST + TIMES;
/// Bits that no code with what may follow it has more than; where fewer are left, nothing more is read.
const ENOUGH: usize = 20;
/// The first band that the third list of loudnesses is for.
const THIRD: usize = 4;
/// Bands that it is for.
const THIRDS: usize = BANDS - THIRD;
/// What stands for "as it was" in differences that may be less than 0.
const EVEN: i32 = 16;
/// The bands up to here are always told in their order.
const ORDERED: usize = 6;
/// How loud both sides are if nothing is said: as the band is.
pub(crate) const SAME: u8 = 16;
/// Numbers of loudnesses of a side of a band.
pub(crate) const SIDES: usize = 34;
/// Coefficients of a prediction.
pub(crate) const ORDER: usize = 8;

/// Which of the first lists a band has its first share of (9.9.4).
pub(crate) const FIRST_OF: [usize; BANDS] = [
    0, 1, 2, 3, 4, 4, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 10,
];
/// The band that each of the first lists is told with.
const FIRST_FROM: [usize; SHARES.len()] = [0, 1, 2, 3, 4, 6, 7, 10, 14, 19, 26];
/// The band that each of the second lists begins at (table 9-27, `ScalefactorToGrid2`).
const SECOND_FROM: [usize; 3] = [4, 10, 18];
/// In which order the first eight bands get their levels, by which of them is the loudest. (Table 9-24 only has the first put in its place.)
const LOUDEST: [[usize; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [1, 0, 2, 3, 4, 5, 6, 7],
    [3, 1, 0, 2, 4, 5, 6, 7],
    [1, 2, 3, 0, 4, 5, 6, 7],
    [1, 2, 5, 3, 0, 4, 6, 7],
    [1, 2, 2, 5, 3, 0, 4, 6],
    [1, 2, 2, 6, 5, 3, 0, 4],
    [1, 2, 2, 6, 5, 4, 0, 3],
];
/// The two levels of one bit (table 9-48).
const TWO: [f32; 2] = [-0.47, 0.47];
/// Three levels, the middle one of which is nothing (table 9-47).
const THREE: [f32; 3] = [-0.645, 0.0, 0.645];
/// Five levels (table 9-49).
const FIVE: [f32; 5] = [-0.875, -0.375, 0.0, 0.375, 0.875];
/// Eight levels (table 9-46).
const EIGHT: [f32; 8] = [-1.0, -0.625, -0.291_666_67, 0.0, 0.25, 0.5, 0.75, 1.0];
/// How far apart the sixteen levels are, and the lowest of them (table 9-45).
const SIXTEEN: (f32, f32) = (0.175, -1.3125);

/// Which second list a band has.
pub(crate) fn second_of(band: usize) -> usize {
    SECOND_FROM.iter().skip(1).map(|from| usize::from(band >= *from)).fold(0, usize::wrapping_add)
}

/// What the head of a stream says that bands are to be read with (table 9-20).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Ways {
    /// How many bands there are: 8, 16 or 32.
    pub(crate) bands: usize,
    /// Bits of the number of a band.
    pub(crate) long: u32,
    /// The highest frequency of all bands together, twice.
    pub(crate) rate: usize,
    /// The band that the third list ends at.
    pub(crate) third: usize,
    /// From which band to which two channels may share one.
    pub(crate) one: (usize, usize),
    /// How loud noise is that stands for what was left out, by bands.
    pub(crate) noise: [f32; BANDS],
}

/// A channel: what was read of it for this frame, and what is kept of the one before.
#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// The three lists of loudnesses, and what the third is less in all.
    pub(crate) first: [[u8; 8]; 12],
    pub(crate) second: [[u8; 64]; 3],
    pub(crate) means: [i32; THIRDS],
    pub(crate) third: [[i32; 8]; THIRDS],
    /// Which bands have the third list, and which have samples: a bit for each.
    has_third: u32,
    pub(crate) has: u32,
    /// How loud it is in a band that both channels share, for four at once: at the end of the frame before, and at four times.
    pub(crate) sides: [[u8; 5]; BANDS / 4],
    /// The prediction of the first three bands: that of the frame before, and those of the two halves of this one.
    pub(crate) foretold: [[[f32; ORDER]; 3]; 3],
    /// [`ALL`] samples of each band.
    pub(crate) samples: Vec<f32>,
}

impl Channel {
    pub(crate) fn new() -> Self {
        Self {
            first: [[0; 8]; 12],
            second: [[0; 64]; 3],
            means: [0; THIRDS],
            third: [[0; 8]; THIRDS],
            has_third: 0,
            has: 0,
            sides: [[SAME; 5]; BANDS / 4],
            foretold: [[[0.0; ORDER]; 3]; 3],
            samples: Vec::new(),
        }
    }

    /// Forgets what it was, but its samples.
    pub(crate) fn begin(&mut self) {
        (self.first, self.second) = ([[0; 8]; 12], [[0; 64]; 3]);
        (self.means, self.third) = ([0; THIRDS], [[0; 8]; THIRDS]);
        (self.has_third, self.has) = (0, 0);
        for own in &mut self.sides {
            *own = [own[4], SAME, SAME, SAME, SAME];
        }
        for own in &mut self.foretold {
            *own = [own[2], [0.0; ORDER], [0.0; ORDER]];
        }
    }

    /// Those of a band in this frame.
    fn band(&mut self, band: usize) -> &mut [f32] {
        let from = band.wrapping_mul(ALL).wrapping_add(PAST);
        self.samples.get_mut(from..from.wrapping_add(TIMES)).unwrap_or_default()
    }

    pub(crate) fn has(&self, band: usize) -> bool {
        self.has & bit(band) != 0
    }
}

/// A band among 32.
fn bit(band: usize) -> u32 {
    u32::try_from(band).ok().and_then(|own| 1u32.checked_shl(own)).unwrap_or(0)
}

/// What is said of two channels together.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pair {
    /// Of each band how many levels its samples have: from 1 to 5, or 0 if that was not told.
    levels: [u8; BANDS],
    /// Which band came at which place, or one that is none.
    order: [usize; BANDS],
    /// Of each eighth of a frame a bit: both are told as sum and difference, or the second is less than nothing; and they are the other way
    /// round.
    pub(crate) sums: [u8; BANDS],
    pub(crate) turns: [u8; BANDS],
    /// How loud each side is was told.
    pub(crate) has_sides: bool,
}

/// Numbers by chance, always the same.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chance(pub(crate) u32);

impl Chance {
    /// The next one, between -1 and 1 times 2^31.
    #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "it is noise")]
    pub(crate) fn next(&mut self) -> f32 {
        /// What the last number is multiplied by, and what is added: those of the C standard's example of `rand`.
        const NEXT: (u32, u32) = (1_103_515_245, 12_345);
        self.0 = self.0.wrapping_mul(NEXT.0).wrapping_add(NEXT.1);
        self.0.cast_signed() as f32
    }
}

/// The parts of a frame that are about two channels, or about the last one alone.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Parts<'a> {
    pub(crate) first: &'a [u8],
    pub(crate) finer: &'a [u8],
    pub(crate) low: &'a [u8],
    pub(crate) high: &'a [u8],
}

/// Reads what is said of one or two channels. `None` if it cannot be that.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    pub(crate) ways: &'a Ways,
    pub(crate) books: &'a Books,
    pub(crate) pair: &'a mut Pair,
    pub(crate) channels: &'a mut [Channel],
    pub(crate) chance: &'a mut Chance,
}

impl Reader<'_> {
    pub(crate) fn read(&mut self, parts: &Parts<'_>) -> Option<()> {
        *self.pair = Pair { order: [BANDS; BANDS], ..Pair::default() };
        if !parts.first.is_empty() {
            self.loudness(&mut Low::new(parts.first))?;
        }
        if !parts.finer.is_empty() {
            self.lowest(&mut Low::new(parts.finer))?;
        }
        if parts.first.is_empty() || parts.finer.is_empty() || parts.low.is_empty() {
            return Some(());
        }
        let (bands, one) = (self.ways.bands, self.ways.one);
        let mut bits = Low::new(parts.low);
        self.foretold(&mut bits, 2..3);
        self.bands(&mut bits, 2..4, false)?;
        self.second(&mut bits, 0..1, false);
        self.bands(&mut bits, 4..ORDERED, false)?;
        if parts.high.is_empty() {
            return Some(());
        }
        let mut bits = Low::new(parts.high);
        self.second(&mut bits, 1..3, false);
        self.bands(&mut bits, ORDERED..one.1, false)?;
        if self.channels.len() > 1 {
            self.first_of_other(&mut bits)?;
            self.second(&mut bits, 0..3, true);
        }
        self.bands(&mut bits, one.0..bands, true)
    }

    /// The channel itself, or the other one of the two.
    fn channel(&mut self, which: usize) -> Option<&mut Channel> {
        self.channels.get_mut(which)
    }

    /// How many of the first lists there are.
    fn lists(&self) -> usize {
        let last = FIRST_OF.get(self.ways.bands.wrapping_sub(1)).copied().unwrap_or(0);
        last.wrapping_add(1)
    }

    /// Whether from this band on two channels may share one.
    fn is_one(&self, band: usize) -> bool {
        band >= self.ways.one.0
    }

    /// The first lists but for the first two bands, what the third is less in all, and how loud both sides are (table 9-23).
    fn loudness(&mut self, bits: &mut Low<'_>) -> Option<()> {
        let books = self.books;
        let count = self.channels.len();
        for (list, from) in (0..self.lists()).zip(FIRST_FROM).skip(2) {
            for which in 0..if self.is_one(from) { 1 } else { count } {
                eight(bits, books, self.channel(which)?.first.get_mut(list)?)?;
            }
        }
        // (There is a stream that ends here.)
        if bits.left() == 0 {
            return Some(());
        }
        for at in 0..self.ways.bands.wrapping_sub(THIRD) {
            let mut own = i32::from(books.mean.read(bits)).wrapping_sub(EVEN);
            for which in 0..count {
                if which > 0 && !self.is_one(at.wrapping_add(THIRD)) {
                    own = i32::from(books.mean.read(bits)).wrapping_sub(EVEN);
                }
                *self.channel(which)?.means.get_mut(at)? = own;
            }
        }
        if bits.is_over() {
            return None;
        }
        if count < 2 || !bits.has(8) {
            return Some(());
        }
        let least = [bits.read(4), bits.read(4)];
        let bands = self.ways.bands.wrapping_sub(self.ways.one.0).div_ceil(4);
        for band in 0..bands {
            for (which, least) in least.into_iter().enumerate() {
                let to = self.channel(which)?.sides.get_mut(band)?;
                for to in to.iter_mut().skip(1) {
                    *to = side(u32::from(books.sides.read(bits)).wrapping_add(least));
                }
            }
        }
        self.pair.has_sides = !bits.is_over();
        Some(())
    }

    /// How many levels the samples of each band have, and all of the first two bands (table 9-24).
    fn lowest(&mut self, bits: &mut Low<'_>) -> Option<()> {
        let [loudest, all, steep] = [bits.read(3), bits.read(3), bits.read(2)];
        let (ways, count) = (self.ways, self.channels.len());
        let mut levels = [0; BANDS];
        for (band, to) in (0..ways.bands).zip(&mut levels) {
            let high =
                band.wrapping_mul(ways.rate).checked_div(ways.bands)?.wrapping_mul(12) / 1000;
            let less =
                u32::try_from(high).ok()?.wrapping_add(100).wrapping_add(steep.wrapping_mul(40));
            let own = 18_000u32.checked_div(less)?.wrapping_add(all.wrapping_mul(20));
            *to = match own {
                0..=95 => 1,
                96..=140 => 2,
                141..=180 => 3,
                181..=230 => 4,
                _ => 5,
            };
        }
        self.pair.levels = levels;
        let order = LOUDEST.get(usize::try_from(loudest).ok()?)?;
        for (to, from) in self.pair.levels.iter_mut().zip(order) {
            *to = *levels.get(*from)?;
        }
        self.foretold(bits, 0..2);
        self.bands(bits, 0..2, false)?;
        for list in 0..2 {
            for which in 0..count {
                let books = self.books;
                eight(bits, books, self.channel(which)?.first.get_mut(list)?)?;
            }
        }
        Some(())
    }

    /// The first lists of the other channel, where it does not share the band after all (table 9-26).
    fn first_of_other(&mut self, bits: &mut Low<'_>) -> Option<()> {
        let books = self.books;
        for (list, from) in (0..self.lists()).zip(FIRST_FROM).skip(2) {
            if self.is_one(from) {
                eight(bits, books, self.channel(1)?.first.get_mut(list)?)?;
            }
        }
        for at in 0..self.ways.bands.wrapping_sub(THIRD) {
            if self.is_one(at.wrapping_add(THIRD)) {
                if !bits.has(ENOUGH) {
                    break;
                }
                let own = i32::from(books.mean.read(bits)).wrapping_sub(EVEN);
                *self.channel(1)?.means.get_mut(at)? = own;
            }
        }
        Some(())
    }

    /// Some of the second lists (table 9-27), of both channels or of the other one where it does not share the band after all.
    fn second(&mut self, bits: &mut Low<'_>, lists: std::ops::Range<usize>, is_other: bool) {
        let books = self.books;
        let there = second_of(self.ways.bands.wrapping_sub(1)).wrapping_add(1);
        for (list, from) in (0..there).zip(SECOND_FROM).take(lists.end).skip(lists.start) {
            for which in 0..self.channels.len() {
                let is_one = which > 0 && self.is_one(from);
                if is_one && !is_other {
                    // (Until it is told, it is as the first.)
                    let own = self.channels.first().and_then(|own| own.second.get(list)).copied();
                    if let Some((to, own)) = self.of_second(which, list).zip(own) {
                        *to = own;
                    }
                }
                if is_one != is_other {
                    continue;
                }
                let Some(to) = self.of_second(which, list) else { continue };
                // (What a chunk ends before stays as it was; but not eight of which nothing is told.)
                for to in to.as_chunks_mut::<8>().0 {
                    if bits.left() == 0 || !bits.flag() {
                        *to = [0; 8];
                    } else {
                        for to in to {
                            if !bits.has(ENOUGH) {
                                break;
                            }
                            *to = books.quickly.read(bits);
                        }
                    }
                }
            }
        }
    }

    fn of_second(&mut self, which: usize, list: usize) -> Option<&mut [u8; 64]> {
        self.channels.get_mut(which)?.second.get_mut(list)
    }

    /// The predictions of some bands (table 9-31): the first two have one for each half of the frame.
    fn foretold(&mut self, bits: &mut Low<'_>, bands: std::ops::Range<usize>) {
        for band in bands {
            let halves: usize = if band < 2 { 2 } else { 1 };
            for channel in self.channels.iter_mut() {
                if !bits.has(halves.wrapping_mul(4 * ORDER)) {
                    return;
                }
                let Some(to) = channel.foretold.get_mut(band) else { return };
                for to in to.iter_mut().skip(1).take(halves) {
                    *to = direct(&std::array::from_fn(|_| bits.read(4)));
                }
                if halves == 1 {
                    to[2] = to[1];
                }
            }
        }
    }

    /// The third list of a band, where it was not told yet (table 9-30).
    fn third(&mut self, bits: &mut Low<'_>, at: usize, is_other: bool) {
        let books = self.books;
        let is_one = self.is_one(at.wrapping_add(THIRD));
        for (which, channel) in self.channels.iter_mut().enumerate() {
            if (which > 0 && is_one) != is_other || channel.has_third & bit(at) != 0 {
                continue;
            }
            let Some(to) = channel.third.get_mut(at) else { continue };
            for to in to {
                if !bits.has(ENOUGH) {
                    return;
                }
                *to = i32::from(books.slowly.read(bits)).wrapping_sub(EVEN);
            }
            channel.has_third |= bit(at);
        }
    }

    /// The samples of some bands (table 9-28): of both channels; or, for the bands that they may share, of the first, and later of the other.
    fn bands(
        &mut self,
        bits: &mut Low<'_>,
        places: std::ops::Range<usize>,
        is_other: bool,
    ) -> Option<()> {
        let (ways, count) = (self.ways, self.channels.len());
        for place in places {
            let band = if place < ORDERED {
                place
            } else if is_other && place < ways.one.1 {
                *self.pair.order.get(place)?
            } else {
                if !bits.has(28) {
                    break;
                }
                let own = usize::try_from(bits.read(ways.long)).ok()?.max(ORDERED);
                *self.pair.order.get_mut(place)? = own;
                own
            };
            if band >= ways.bands {
                return None;
            }
            if place == 12 {
                for at in 0..ways.third.saturating_sub(THIRD) {
                    self.third(bits, at, is_other);
                }
            } else if place < 12 && band >= THIRD {
                self.third(bits, band.wrapping_sub(THIRD), is_other);
            }
            if count > 1 {
                if !bits.has(ENOUGH) {
                    break;
                }
                if !is_other || band >= ways.one.1 {
                    *self.pair.sums.get_mut(band)? = bits.byte(8);
                }
                if is_other && self.is_one(band) {
                    *self.pair.turns.get_mut(band)? = bits.byte(8);
                }
            }
            let level = *self.pair.levels.get(place)?;
            if place < ways.one.1 && self.is_one(band) {
                let which = usize::from(is_other);
                if which < count {
                    self.samples(bits, (which, band), level, is_other)?;
                }
            } else {
                for which in 0..count {
                    self.samples(bits, (which, band), level, false)?;
                }
            }
        }
        Some(())
    }

    /// The samples of a band of a channel. Where the chunk ends before them the rest is noise; but what the other channel has for itself is
    /// left out then.
    fn samples(
        &mut self,
        bits: &mut Low<'_>,
        (which, band): (usize, usize),
        level: u8,
        is_other: bool,
    ) -> Option<()> {
        if !bits.has(ENOUGH) {
            return Some(());
        }
        let is_coded = bits.flag();
        let book = &self.books.eight;
        let noise = *self.ways.noise.get(band)?;
        let channel = self.channels.get_mut(which)?;
        let to = channel.band(band);
        let done = match level {
            1 => packed::<8>(bits, to, 8, |own| {
                let is_more = |at: usize| own.wrapping_shr(u32::try_from(at).unwrap_or(0)) & 1 == 1;
                std::array::from_fn(|at| if is_more(at) { TWO[1] } else { TWO[0] })
            }),
            2 if is_coded => {
                let mut to = to.iter_mut();
                while bits.left() >= 2
                    && let Some(to) = to.next()
                {
                    let is_none = !bits.flag();
                    *to = match is_none || bits.flag() {
                        true if is_none => THREE[1],
                        true => THREE[2],
                        false => THREE[0],
                    };
                }
                TIMES.saturating_sub(to.len())
            }
            // (Five of three levels in a byte, the last the least; and three of five.)
            2 => packed::<5>(bits, to, 8, |own| powers(own, &THREE)),
            3 => packed::<3>(bits, to, 7, |own| powers(own, &FIVE)),
            4 => {
                let mut to = to.iter_mut();
                while bits.left() >= 6
                    && let Some(to) = to.next()
                {
                    *to = EIGHT.get(usize::from(book.plain(bits))).copied().unwrap_or(0.0);
                }
                TIMES.saturating_sub(to.len())
            }
            5 => packed::<1>(bits, to, 4, |own| [f32::from(own).mul_add(SIXTEEN.0, SIXTEEN.1)]),
            _ => return None,
        };
        if is_other && bits.left() < ENOUGH {
            return Some(());
        }
        for to in channel.band(band).iter_mut().skip(done) {
            *to = self.chance.next() * noise;
        }
        channel.has |= bit(band);
        Some(())
    }
}

/// Samples of which some are one number, as far as the chunk goes; and how many there were.
#[inline]
fn packed<const N: usize>(
    bits: &mut Low<'_>,
    to: &mut [f32],
    long: u32,
    of: impl Fn(u8) -> [f32; N],
) -> usize {
    let mut done = 0usize;
    let each = usize::try_from(long).unwrap_or(usize::MAX);
    for to in to.chunks_mut(N.max(1)) {
        if bits.left() < each {
            break;
        }
        let own = of(bits.byte(long));
        to.iter_mut().zip(own).for_each(|(to, own)| *to = own);
        done = done.saturating_add(N);
    }
    done
}

/// A number is the sum of the powers of how many levels there are, each as often as its level says, the first the highest. One that is too
/// large for that stands for as many that are nothing: there are streams with some.
#[inline]
fn powers<const L: usize, const N: usize>(own: u8, levels: &[f32; L]) -> [f32; N] {
    let all = u8::try_from(L).unwrap_or(1).max(1);
    let mut rest = own;
    let mut to = [0.0; N];
    if (0..N).fold(1u32, |most, _| most.wrapping_mul(all.into())) <= own.into() {
        return to;
    }
    for to in to.iter_mut().rev() {
        *to = levels.get(usize::from(rest.checked_rem(all).unwrap_or(0))).copied().unwrap_or(0.0);
        rest = rest.checked_div(all).unwrap_or(0);
    }
    to
}

/// How loud a side is: the numbers go to both sides of the usual one in turn.
fn side(own: u32) -> u8 {
    let half = own.wrapping_shr(1);
    let usual = u32::from(SAME);
    let own = if own & 1 == 1 { usual.wrapping_add(half) } else { usual.wrapping_sub(half) };
    u8::try_from(own).ok().filter(|own| usize::from(*own) < SIDES).unwrap_or(SAME)
}

/// Eight loudnesses, of which those that are not told lie on a line between those that are (table 9-29). Where the chunk ends, the rest is what it was.
fn eight(bits: &mut Low<'_>, books: &Books, to: &mut [u8; 8]) -> Option<()> {
    if !bits.has(ENOUGH) {
        return Some(());
    }
    let mut last = i32::from(books.first.read(bits));
    let mut at = 0usize;
    while at < 7 {
        *to.get_mut(at)? = low(last);
        if !bits.has(ENOUGH) {
            return Some(());
        }
        let far = usize::from(books.apart.read(bits)).wrapping_add(1);
        if far > 7usize.wrapping_sub(at) {
            return None;
        }
        if !bits.has(ENOUGH) {
            return Some(());
        }
        let own = i32::from(books.next.read(bits));
        let half = own.wrapping_add(1).wrapping_shr(1);
        let next = if own & 1 == 1 { last.wrapping_add(half) } else { last.wrapping_sub(half) };
        let steps = i32::try_from(far).ok()?;
        for (step, to) in (1..steps).zip(to.iter_mut().skip(at.wrapping_add(1))) {
            let part = next.wrapping_sub(last).wrapping_mul(step).checked_div(steps)?;
            *to = low(last.wrapping_add(part));
        }
        (last, at) = (next, at.wrapping_add(far));
    }
    to[7] = low(last);
    Some(())
}

/// The lowest byte of a number.
fn low(own: i32) -> u8 {
    own.to_le_bytes()[0]
}

/// A prediction out of what a wave of each length sends back (9.6.3.5).
fn direct(codes: &[u32; ORDER]) -> [f32; ORDER] {
    let mut to = [0.0; ORDER];
    for (count, code) in codes.iter().enumerate() {
        let own = back(*code);
        let was = to;
        let before = was.get(..count).unwrap_or_default();
        for ((to, one), other) in to.iter_mut().zip(before).zip(before.iter().rev()) {
            *to = one + own * other;
        }
        if let Some(to) = to.get_mut(count) {
            *to = own;
        }
    }
    to
}

/// How much is sent back: sines of 8 steps to one side of nothing and 7 to the other.
fn back(code: u32) -> f32 {
    let own = f64::from(code) - 8.0;
    let steps = if code < 8 { 17.0 } else { 15.0 };
    crate::express_sound::single((own * std::f64::consts::PI / steps).sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the text has as lists of 256 and 128 numbers (9.6.3.3.1).
    #[test]
    fn samples_that_are_one_number() {
        assert_eq!(powers::<3, 5>(3, &THREE), [-0.645, -0.645, -0.645, 0.0, -0.645]);
        assert_eq!(powers::<3, 5>(242, &THREE), [0.645; 5]);
        assert_eq!(powers::<5, 3>(27, &FIVE), [-0.375, -0.875, 0.0]);
        assert_eq!(powers::<3, 5>(243, &THREE), [0.0; 5]);
        assert_eq!(powers::<5, 3>(125, &FIVE), [0.0; 3]);
    }

    #[test]
    fn sides_go_out_from_the_middle() {
        assert_eq!([0, 1, 2, 3, 32, 34, 35, 36].map(side), [16, 16, 15, 17, 0, SAME, 33, SAME]);
    }
}
