//! Cook, "`RealAudio` G2": lines of the spectrum in bands of 20, as in ITU-T G.722.1, and beyond that two channels told as one, and loudness that
//! changes within a frame.

use crate::book::Book;
use crate::cook_numbers::{EXPECTED, LINES, SIZES, STEPS};
use crate::cook_pairs::{GROUPS, PAIRS_2, PAIRS_3, PAIRS_4, PAIRS_5, PAIRS_6};
use crate::{Error, Format, grow, heard};
use paranoid_mpa::parts::Bits;
use paranoid_vorbis::parts::{Cosines, real, single};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Lines of a band.
const BAND: usize = 20;
/// Bands that are told at the most, those of two channels together.
const BANDS: usize = 53;
/// Bands of a channel at the most.
const OWN: usize = 50;
/// Parts of a frame at the most, each of one or two channels.
const PARTS: usize = 5;
/// Channels at the most.
const CHANNELS: usize = 8;
/// In so many steps does the loudness change within a frame.
const TIMES: usize = 8;
/// Ways to share out the bits at the most.
const WAYS: usize = 128;
/// Every byte of a frame is changed by these, in turn.
const VEIL: [u8; 4] = [0x37, 0xC5, 0x11, 0xF2];
/// What sound is counted in: files have 16 bits a sample.
const UNIT: f64 = 1.0 / 32768.0;
/// The loudest and the faintest that a band can be, in steps of half a bit.
const LOUDEST: i32 = 63;
/// What the loudness of a frame's first band is counted from.
const FAINT: i32 = 6;
/// And the step from one to the next.
const DOWN: i32 = 12;
/// What the change of loudness is counted from.
const FALL: i32 = 7;
/// The kind of a band that is noise alone: those before it have lines.
const EMPTY: usize = 7;
/// Where the noise begins: any number but 0.
const SEED: u32 = 0x2545_F491;

/// For a frame of one channel.
const ONE: u32 = 0x0100_0001;
/// For one of two channels, each on its own.
const TWO: u32 = 0x0100_0002;
/// For one of two channels that are told together.
const JOINT: u32 = 0x0100_0003;
/// For one of several, some of them in pairs.
const MANY: u32 = 0x0200_0000;

/// How many lines a code stands for, how many codes a band has, and the largest number that a line can have: for each kind of band.
const KINDS: [(usize, usize, u16); EMPTY] =
    [(2, 10, 13), (2, 10, 9), (2, 10, 6), (4, 5, 4), (4, 5, 3), (5, 4, 2), (5, 4, 1)];

/// Codes of a step in loudness, by the band.
static UPS: [Book<24>; 13] = {
    let mut own = [const { Book::new(STEPS[0]) }; 13];
    let mut at = 0;
    #[expect(clippy::indexing_slicing, reason = "when compiled")]
    while at < 13 {
        own[at] = Book::new(STEPS[at]);
        at += 1;
    }
    own
};

/// Lengths of the codes of a kind, from where they begin among all.
const fn lengths<const N: usize>(from: usize) -> [u8; N] {
    let mut own = [0; N];
    let mut at = 0;
    #[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "when compiled")]
    while at < N {
        own[at] = LINES[from + at];
        at += 1;
    }
    own
}

/// Codes of lines, for each kind of band: as many as its lines can be together.
static KIND_0: Book<196> = Book::new(lengths(0));
/// Of the second kind.
static KIND_1: Book<100> = Book::new(lengths(196));
/// Of the third kind.
static KIND_2: Book<49> = Book::new(lengths(296));
/// Of the fourth kind.
static KIND_3: Book<625> = Book::new(lengths(345));
/// Of the fifth kind.
static KIND_4: Book<256> = Book::new(lengths(970));
/// Of the sixth kind.
static KIND_5: Book<243> = Book::new(lengths(1226));
/// Of the seventh kind.
static KIND_6: Book<32> = Book::new(lengths(1469));

/// Codes of how two channels share a band, where that takes two bits otherwise.
static SHARES_2: Book<3> = Book::new(PAIRS_2);
/// Where it takes three.
static SHARES_3: Book<7> = Book::new(PAIRS_3);
/// Where it takes four.
static SHARES_4: Book<15> = Book::new(PAIRS_4);
/// Where it takes five.
static SHARES_5: Book<31> = Book::new(PAIRS_5);
/// Where it takes six.
static SHARES_6: Book<63> = Book::new(PAIRS_6);

/// The lines that are told in a frame's part.
type Lines = [f32; BANDS * BAND];
/// How loud it is at each of its times, and at the end.
type Gains = [i32; TIMES + 1];
/// What a part of a frame tells of its channels.
type Told = ([Lines; 2], [Gains; 2]);

/// No lines.
const SILENT: Lines = [0.0; BANDS * BAND];
/// What is made of a part that is not what it was.
const NOTHING: Told = ([SILENT; 2], [[0; TIMES + 1]; 2]);

/// One or two channels of a frame.
#[derive(Clone, Debug)]
struct Part {
    /// How many channels it has, and where their speakers are.
    channels: usize,
    mask: u32,
    /// Its channels are told together: a band of each in turn, and those from `from` on as one, with how they share it.
    is_joint: bool,
    from: usize,
    /// Bands of each channel.
    bands: usize,
    /// Bits of a share.
    share: u8,
    /// Bits of the number that says how the bits are shared out.
    ways: u8,
}

/// What a channel has left from the frame before.
#[derive(Clone, Debug)]
struct Channel {
    /// Which one it is of those that are handed on.
    place: usize,
    gains: Gains,
    /// Its transform, of which the second half of the last frame's sound is made.
    kept: Vec<f32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Cook {
    /// Bytes of a frame, and samples of each channel in it.
    size: usize,
    long: usize,
    parts: Vec<Part>,
    speakers: u32,
    /// How many channels are handed on.
    places: usize,
    turn: Cosines,
    /// How a frame begins.
    rise: Vec<f32>,
    channels: Vec<Channel>,
    /// The bytes of a part as they were.
    bytes: Vec<u8>,
    /// The sound of a frame, of all channels.
    sound: Vec<f32>,
    noise: u32,
}

/// So many times as loud: a step is a factor of two.
fn power(own: f64) -> f32 {
    single(own.exp2())
}

fn count(own: u16) -> usize {
    own.into()
}

/// The next number that nothing tells: only its sign is used.
#[inline]
fn is_below(last: &mut u32) -> bool {
    let mut own = *last;
    own ^= own.wrapping_shl(13);
    own ^= own.wrapping_shr(17);
    own ^= own.wrapping_shl(5);
    *last = own;
    own.wrapping_shr(31) == 1
}

/// How loud the times of a frame are: some are told, and count for all since the one before.
fn gains(bits: &mut Bits<'_>) -> Gains {
    let mut own = Gains::default();
    let mut told = 0usize;
    // (Each takes four bits or more, so the end is reached soon.)
    while bits.flag() {
        told = told.wrapping_add(1);
    }
    let mut from = 0usize;
    for _ in 0..told {
        if bits.is_over() {
            break;
        }
        let to = bits.count(3);
        let by = if bits.flag() { i32::from(bits.read(4)).wrapping_sub(FALL) } else { -1 };
        for own in own.iter_mut().take(to.wrapping_add(1)).skip(from) {
            *own = by;
        }
        from = from.max(to.wrapping_add(1));
    }
    own
}

/// How loud the bands are. `None` if one is louder or fainter than any can be.
fn loudness(bits: &mut Bits<'_>, joint: usize, to: &mut [i32]) -> Option<()> {
    let mut last = i32::from(bits.read(6)).wrapping_sub(FAINT);
    for (band, to) in (0usize..BANDS).zip(to) {
        if band > 0 {
            // (Of two channels that are told in turn, two bands are at one height.)
            let book = if band >= joint.wrapping_mul(2) {
                band.wrapping_sub(joint)
            } else {
                band.wrapping_shr(1).max(1)
            };
            let book = UPS.get(book.min(UPS.len()).wrapping_sub(1))?;
            last = last.wrapping_add(book.read(bits).into()).wrapping_sub(DOWN);
        }
        (-LOUDEST..=LOUDEST).contains(&last).then_some(())?;
        *to = last;
    }
    Some(())
}

/// What kind a band of a loudness is, if as much as `by` is spent.
#[inline]
fn kind(by: i32, loud: i32) -> usize {
    let own = by.wrapping_sub(loud).wrapping_shr(1).clamp(0, 7);
    usize::try_from(own).unwrap_or(0)
}

#[inline]
fn cost(kind: usize) -> i32 {
    EXPECTED.get(kind).copied().unwrap_or(0)
}

/// Shares out the bits that are left: what kind each band is. An encoder does the same, and tells which one of several ways it took.
fn kinds(loud: &[i32], left: i32, lines: i32, ways: usize, way: usize) -> [usize; BANDS] {
    let left = if left > lines {
        lines.wrapping_add(left.wrapping_sub(lines).wrapping_mul(5).wrapping_shr(3))
    } else {
        left
    };
    let mut by = -32;
    for step in [32i32, 16, 8, 4, 2, 1] {
        let next = step.wrapping_add(by);
        let all = loud.iter().fold(0i32, |all, own| all.wrapping_add(cost(kind(next, *own))));
        if all >= left.wrapping_sub(32) {
            by = next;
        }
    }
    // (From there on, some with more bits and some with fewer: by the band for which it matters least or most.)
    let mut more = [0usize; BANDS];
    for (to, loud) in more.iter_mut().zip(loud) {
        *to = kind(by, *loud);
    }
    let mut fewer = more;
    let all = more.iter().zip(loud).fold(0i32, |all, (own, _)| all.wrapping_add(cost(*own)));
    let (mut rich, mut poor) = (all, all);
    // The bands that change, in the order of the ways: it grows to both sides from the middle.
    let mut order = [0usize; 2 * WAYS];
    let (mut low, mut high) = (WAYS, WAYS);
    for _ in 1..ways {
        let is_much = rich.wrapping_add(poor) > left.wrapping_mul(2);
        let own = if is_much { &mut fewer } else { &mut more };
        let mut best: Option<(i32, usize, &mut usize)> = None;
        for ((band, loud), own) in (0..BANDS).zip(loud).zip(own) {
            let twice = i32::try_from(*own).unwrap_or(0).wrapping_mul(2);
            let worth = by.wrapping_sub(twice).wrapping_sub(*loud);
            let is_next = if is_much {
                *own < EMPTY && best.as_ref().is_none_or(|(best, ..)| worth >= *best)
            } else {
                *own > 0 && best.as_ref().is_none_or(|(best, ..)| worth < *best)
            };
            if is_next {
                best = Some((worth, band, own));
            }
        }
        let Some((_, band, own)) = best else { break };
        let before = cost(*own);
        let at = if is_much {
            *own = own.wrapping_add(1);
            poor = poor.wrapping_add(cost(*own)).wrapping_sub(before);
            high = high.wrapping_add(1);
            high.wrapping_sub(1)
        } else {
            *own = own.wrapping_sub(1);
            rich = rich.wrapping_add(cost(*own)).wrapping_sub(before);
            low = low.wrapping_sub(1);
            low
        };
        if let Some(to) = order.get_mut(at) {
            *to = band;
        }
    }
    for band in order.iter().skip(low).take(way) {
        if let Some(own) = more.get_mut(*band) {
            *own = own.wrapping_add(1);
        }
    }
    more
}

/// Reads the lines of a band: numbers, with their signs. False if the bits end before.
fn band(bits: &mut Bits<'_>, end: usize, kind: usize, to: &mut [i32; BAND]) -> bool {
    let Some(&(each, codes, most)) = KINDS.get(kind) else { return true };
    let base = most.wrapping_add(1).max(1);
    for lines in to.chunks_exact_mut(each.max(1)).take(codes) {
        let mut own = match kind {
            0 => KIND_0.read(bits),
            1 => KIND_1.read(bits),
            2 => KIND_2.read(bits),
            3 => KIND_3.read(bits),
            4 => KIND_4.read(bits),
            5 => KIND_5.read(bits),
            _ => KIND_6.read(bits),
        };
        if bits.at > end {
            return false;
        }
        for to in lines.iter_mut().rev() {
            *to = own.checked_rem(base).unwrap_or(0).into();
            own = own.checked_div(base).unwrap_or(0);
        }
        for to in lines.iter_mut().filter(|own| **own != 0) {
            if bits.at >= end {
                return false;
            }
            if bits.flag() {
                *to = to.wrapping_neg();
            }
        }
    }
    true
}

/// Reads all bands of a part: `end` bits it has. `None` if they are not what they were.
fn lines(
    bits: &mut Bits<'_>,
    (end, long): (usize, usize),
    part: &Part,
    noise: &mut u32,
    to: &mut Lines,
) -> Option<()> {
    let mut all = [0i32; BANDS];
    let loud = all.get_mut(..part.told())?;
    loudness(bits, part.from, loud)?;
    let way = bits.count(part.ways);
    let left = i32::try_from(end.checked_sub(bits.at)?).ok()?;
    let ways = 1usize.wrapping_shl(part.ways.into());
    let kinds = kinds(loud, left, i32::try_from(long).ok()?, ways, way);
    kinds.iter().all(|own| *own <= EMPTY).then_some(())?;
    let mut is_there = true;
    for ((loud, kind), to) in loud.iter().zip(kinds).zip(to.as_chunks_mut::<BAND>().0) {
        let mut own = [0i32; BAND];
        let mut kind = kind;
        if !is_there || !band(bits, end, kind, &mut own) {
            // (An encoder leaves away what has no room: from there on there is noise.)
            (is_there, kind, own) = (false, EMPTY, [0; BAND]);
        }
        let by = power(f64::from(*loud) / 2.0);
        let hiss = by
            * match kind {
                5 => single(FRAC_1_SQRT_2 / 4.0),
                6 => 0.25,
                7 => single(FRAC_1_SQRT_2),
                _ => 0.0,
            };
        let sizes = SIZES.get(kind).copied().unwrap_or_default();
        for (to, own) in to.iter_mut().zip(own) {
            let size = usize::try_from(own.unsigned_abs()).unwrap_or(0);
            *to = if size == 0 {
                if is_below(noise) { -hiss } else { hiss }
            } else {
                let size = sizes.get(size).copied().unwrap_or(0.0) * by;
                if own < 0 { -size } else { size }
            };
        }
    }
    Some(())
}

/// How loud a channel is of a band that two share, by what is told of it: from all to nothing.
fn share(told: usize, bits: u8) -> f32 {
    let most = real(1usize.wrapping_shl(bits.into()).wrapping_sub(1).max(1));
    let own = (most + 1.0 - 2.0 * real(told)) / most;
    single((0.5 + 0.5 * own.abs().sqrt().copysign(own)).max(0.0).sqrt())
}

/// Reads how two channels share each group of bands from one on. `None` if it is told as nothing that can be.
fn shares(bits: &mut Bits<'_>, part: &Part) -> Option<[usize; GROUPS.len()]> {
    let mut own = [0; GROUPS.len()];
    let is_coded = bits.flag();
    if part.from >= part.bands {
        return Some(own);
    }
    let first = count((*GROUPS.get(part.from)?).into());
    let last = count((*GROUPS.get(part.bands.checked_sub(1)?)?).into());
    for to in own.iter_mut().take(last.wrapping_add(1)).skip(first) {
        *to = count(match (is_coded, part.share) {
            (false, bits_of) => {
                let own = bits.read(bits_of);
                let none = 1u16.wrapping_shl(bits_of.into()).wrapping_sub(1);
                (own != none).then_some(own)?
            }
            (true, 2) => SHARES_2.read(bits),
            (true, 3) => SHARES_3.read(bits),
            (true, 4) => SHARES_4.read(bits),
            (true, 5) => SHARES_5.read(bits),
            (true, _) => SHARES_6.read(bits),
        });
    }
    Some(own)
}

/// Makes the lines of two channels of those that are told of both.
fn apart(both: &Lines, part: &Part, shares: &[usize; GROUPS.len()]) -> [Lines; 2] {
    let mut own = [SILENT; 2];
    let [left, right] = &mut own;
    let to = left.as_chunks_mut::<BAND>().0.iter_mut().zip(right.as_chunks_mut::<BAND>().0);
    let both = both.as_chunks::<BAND>().0;
    let (pairs, rest) = both.split_at_checked(part.from.wrapping_mul(2)).unwrap_or_default();
    let mut to = to.take(part.bands);
    for ([one, two], (left, right)) in
        pairs.as_chunks::<2>().0.iter().zip(to.by_ref().take(part.from))
    {
        (*left, *right) = (*one, *two);
    }
    let most = 1usize.wrapping_shl(part.share.into()).wrapping_sub(1);
    let groups = GROUPS.iter().skip(part.from);
    for ((own, group), (left, right)) in rest.iter().zip(groups).zip(to) {
        let told = shares.get(usize::from(*group)).copied().unwrap_or(0);
        let one = share(told.wrapping_add(1), part.share);
        let two = share(most.wrapping_sub(told), part.share);
        for ((own, left), right) in own.iter().zip(left).zip(right) {
            (*left, *right) = (own * one, own * two);
        }
    }
    own
}

impl Part {
    /// Reads one. Also how many samples of each channel a frame has, and how many bytes were read.
    fn new(own: &[u8], format: &Format<'_>) -> Option<(Self, usize, usize)> {
        // (What is missing at the end is 0: a file of one channel has eight bytes.)
        let mut all = [0u8; 20];
        for (to, own) in all.iter_mut().zip(own) {
            *to = *own;
        }
        let [a, b, c, d, long, low, high, bands, _, _, _, _, from, after, _, share, rest @ ..] =
            all;
        let version = u32::from_be_bytes([a, b, c, d]);
        let long = count(u16::from_be_bytes([long, low]));
        let bands = count(u16::from_be_bytes([high, bands]));
        let from = count(u16::from_be_bytes([from, after]));
        let mask = if version == MANY { u32::from_be_bytes(rest) } else { 0 };
        let is_pair = mask.count_ones() > 1;
        let of_each = long.checked_div(format.channels)?;
        let (channels, is_joint, long, read) = match version {
            ONE if format.channels == 1 => (1, false, of_each, 16),
            TWO => (format.channels.min(2), false, of_each, 16),
            JOINT if format.channels == 2 => (2, true, of_each, 16),
            MANY if is_pair => (2, true, long.wrapping_shr(1), 20),
            MANY => (1, false, long, 20),
            _ => return None,
        };
        let ways = match long {
            257..=512 if is_joint => 6,
            513.. if is_joint => 7,
            _ => 5,
        };
        let own = Self { channels, mask, is_joint, from, bands, share, ways };
        let is_known = (1..=OWN).contains(&bands) && from <= OWN && own.told() <= BANDS;
        (is_known && (!is_joint || (2..=6).contains(&share))).then_some((own, long, read))
    }

    /// How many bands are told.
    fn told(&self) -> usize {
        self.bands.saturating_add(if self.is_joint { self.from } else { 0 })
    }
}

/// Gives each channel the place that its speaker has among all of them, and returns those: if they are told, and each one once.
fn order(parts: &[Part], channels: &mut [Channel]) -> u32 {
    let mut all = 0u32;
    for part in parts {
        if u32::try_from(part.channels).ok() != Some(part.mask.count_ones()) || all & part.mask != 0
        {
            return 0;
        }
        all |= part.mask;
    }
    let mut own = channels.iter_mut();
    for part in parts {
        let mut left = part.mask;
        for own in own.by_ref().take(part.channels) {
            let speaker = left.isolate_lowest_one();
            left ^= speaker;
            let before = all & speaker.wrapping_sub(1);
            own.place = usize::try_from(before.count_ones()).unwrap_or(0);
        }
    }
    all
}

impl Cook {
    pub(crate) fn new(format: &Format<'_>) -> Result<Self, Error> {
        let (mut parts, mut channels) = (Vec::new(), Vec::new());
        let (mut long, mut rest) = (0, format.setup);
        while !rest.is_empty() {
            let (own, each, read) = Part::new(rest, format).ok_or(Error::Unknown)?;
            let is_first = parts.is_empty();
            (parts.len() < PARTS && (is_first || each == long))
                .then_some(())
                .ok_or(Error::Unknown)?;
            long = each;
            rest = rest.get(read..).unwrap_or_default();
            for _ in 0..own.channels {
                let mut kept = Vec::new();
                grow(&mut kept, long, 0.0)?;
                channels.try_reserve(1).ok().ok_or(Error::OutOfMemory)?;
                let place = channels.len();
                channels.push(Channel { place, gains: Gains::default(), kept });
            }
            parts.try_reserve(1).ok().ok_or(Error::OutOfMemory)?;
            parts.push(own);
        }
        let is_known = matches!(long, 256 | 512 | 1024)
            && channels.len() == format.channels
            && channels.len() <= CHANNELS;
        is_known.then_some(()).ok_or(Error::Unknown)?;
        let speakers = order(&parts, &mut channels);
        let turn = Cosines::new(long).ok().ok_or(Error::OutOfMemory)?;
        let mut rise = Vec::new();
        grow(&mut rise, long, 0.0)?;
        let size = real(long);
        for (to, at) in rise.iter_mut().zip(0..long) {
            let by = (PI / 2.0 * (real(at) + 0.5) / size).sin();
            *to = single(by * (2.0 / size).sqrt() * UNIT);
        }
        let (mut bytes, mut sound) = (Vec::new(), Vec::new());
        grow(&mut bytes, format.size, 0)?;
        grow(&mut sound, long.saturating_mul(channels.len()), 0.0)?;
        Ok(Self {
            size: format.size,
            long,
            parts,
            speakers,
            places: channels.len(),
            turn,
            rise,
            channels,
            bytes,
            sound,
            noise: SEED,
        })
    }

    /// A bit for each speaker, as `WAVEFORMATEXTENSIBLE` has them; the channels are in that order. 0 if the file does not tell them.
    pub(crate) fn speakers(&self) -> u32 {
        self.speakers
    }

    pub(crate) fn reset(&mut self) {
        self.noise = SEED;
        for own in &mut self.channels {
            own.gains = Gains::default();
            own.kept.fill(0.0);
        }
    }

    /// The sound of a frame: of all channels in turn. False if some of it is not what it was.
    pub(crate) fn frame(&mut self, frame: &[u8]) -> (&[f32], bool) {
        let mut is_good = frame.len() == self.size;
        // (At its end it tells how long the parts are, but for the first, which has what is left.)
        let more = self.parts.len().saturating_sub(1);
        let at = frame.len().saturating_sub(more);
        let (all, sizes) = frame.split_at_checked(at).unwrap_or_default();
        let twice = |own: &u8| usize::from(*own).wrapping_mul(2);
        let others = sizes.iter().fold(0usize, |all, own| all.wrapping_add(twice(own)));
        let first = all.len().checked_sub(others);
        is_good &= first.is_some();
        let sizes = std::iter::once(first.unwrap_or(0)).chain(sizes.iter().map(twice));
        let mut sizes = sizes.chain(std::iter::repeat(0));
        let (mut rest, mut channels) = (all, self.channels.iter_mut());
        let count = self.places.max(1);
        for part in &self.parts {
            let size = sizes.next().unwrap_or(0);
            let (own, after) = rest.split_at_checked(size).unwrap_or_default();
            rest = after;
            let told = part.read(own, self.long, &mut self.bytes, &mut self.noise);
            is_good &= told.is_some();
            let (mut both, gains) = told.unwrap_or(NOTHING);
            for ((own, lines), gains) in
                channels.by_ref().take(part.channels).zip(&mut both).zip(gains)
            {
                let Some(lines) = lines.get_mut(..self.long) else { continue };
                self.turn.turn(lines);
                own.sound(lines, gains, &self.rise, self.sound.chunks_exact_mut(count));
            }
        }
        (&self.sound, is_good)
    }
}

impl Channel {
    /// Makes sound of a frame's transform and of what there is from the one before.
    fn sound<'a>(
        &mut self,
        lines: &[f32],
        gains: Gains,
        rise: &[f32],
        mut to: impl Iterator<Item = &'a mut [f32]>,
    ) {
        let half = lines.len().wrapping_shr(1);
        let (early, late) = lines.split_at_checked(half).unwrap_or_default();
        // (The transform is even around its beginning and odd around its end: this is the half in the middle of it.)
        let now = early.iter().rev().chain(early);
        let slopes = rise.iter().zip(rise.iter().rev());
        let mut own = now.zip(&self.kept).zip(slopes);
        let start = gains.first().copied().unwrap_or(0);
        let start = power(start.into());
        // What this frame says of loudness is so that it begins as the one before ends, whose changes are over its second half: that is here.
        let eighth = lines.len().wrapping_shr(3);
        let size = real(eighth.max(1));
        for (one, two) in self.gains.iter().zip(self.gains.iter().skip(1)) {
            let mut by = power((*one).into());
            let step = power(f64::from(two.wrapping_sub(*one)) / size);
            for (((now, last), (up, down)), to) in own.by_ref().take(eighth).zip(to.by_ref()) {
                if let Some(to) = to.get_mut(self.place) {
                    *to = heard((now * start * up + last * down) * by);
                }
                by *= step;
            }
        }
        self.gains = gains;
        let next = late.iter().copied().chain(late.iter().rev().map(|own| -own));
        for (to, own) in self.kept.iter_mut().zip(next) {
            *to = own;
        }
    }
}

impl Part {
    /// Reads the lines of its channels, and how loud they are. `None` if they are not what they were.
    fn read(&self, own: &[u8], long: usize, bytes: &mut [u8], noise: &mut u32) -> Option<Told> {
        if self.channels == 2 && !self.is_joint {
            // (Half of the bits each, be it at half of a byte.)
            let end = own.len().wrapping_mul(4);
            let second = own.get(own.len().wrapping_shr(1)..)?;
            let (one, its) = self.told_in(own, (end, long), bytes, noise)?;
            let (two, others) = self.told_in(second, (end, long), bytes, noise)?;
            let ([one, _], [two, _]) = (one, two);
            return Some(([one, two], [its, others]));
        }
        let (own, gains) = self.told_in(own, (own.len().wrapping_mul(8), long), bytes, noise)?;
        Some((own, [gains; 2]))
    }

    /// Reads what is told at once: one channel, or two together. (What is beyond the `end` of its bits is not looked at.)
    fn told_in(
        &self,
        own: &[u8],
        size: (usize, usize),
        bytes: &mut [u8],
        noise: &mut u32,
    ) -> Option<([Lines; 2], Gains)> {
        let bytes = bytes.get_mut(..own.len())?;
        for ((to, own), veil) in bytes.iter_mut().zip(own).zip(VEIL.iter().cycle()) {
            *to = own ^ veil;
        }
        let mut bits = Bits::new(bytes);
        let gains = gains(&mut bits);
        let shares = if self.is_joint { Some(shares(&mut bits, self)?) } else { None };
        let mut own = SILENT;
        lines(&mut bits, size, self, noise, &mut own)?;
        let both = match shares {
            Some(shares) => apart(&own, self, &shares),
            None => [own, SILENT],
        };
        Some((both, gains))
    }
}
