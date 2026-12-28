//! WMA Voice: speech as a voice makes it. What the vocal cords do is told by a few pulses and by what was a turn of them before, and what the
//! mouth makes of it is a filter.

use crate::bits::{Bits, Kept};
use crate::smooth::{Smooth, forward};
use crate::transform::{real, single};
use crate::voice_numbers::{
    BETWEEN, GAINS, LOUD, NOISE, SIXTEEN, SIXTEEN_BETWEEN, SIXTEEN_BETWEEN_LEAST,
    SIXTEEN_FIRST_WAY, SIXTEEN_LEAST, SIXTEEN_SECOND_WAY, STILL, Stage, TEN, TEN_BETWEEN,
    TEN_BETWEEN_LEAST, TEN_FIRST_WAY, TEN_LEAST, TEN_SECOND_WAY,
};
use crate::{Error, Format, Part, grow, heard};
use std::f64::consts::PI;

/// Samples of a frame.
const FRAME: usize = 160;
/// Three frames are stored together.
const FRAMES: usize = 3;
/// Samples that are stored together.
const ALL: usize = FRAME * FRAMES;
/// Samples of the longest block that has pulses.
pub(crate) const BLOCK: usize = 80;
/// Frequencies of a filter at the most.
pub(crate) const ORDER: usize = 16;
/// Bytes that a file says of it.
const HEAD: usize = 46;
/// Where in them the flags are, and where the kinds of frames.
const FLAGS: usize = 18;
const KINDS_AT: usize = 22;
/// Kinds of frames that there are.
const KINDS: usize = 17;
/// Codes of kinds: two bits are one of three or that there are two more, and after the sixth such pair they are one of four.
const CODES: usize = 22;
/// How often such a pair can say that there are two more.
const PAIRS: usize = 6;
/// Rates that it is made for: the turns of a voice are measured in samples.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=22_050;
/// Samples to both sides of a place that what is there is made of.
const AROUND: usize = 9;
/// The same of both.
const TAPS: usize = AROUND * 2;
/// Bits of a packet that say how many begin in it: if all of them are set, more follow.
const COUNT: u8 = 6;
/// All bits of that.
const MORE: usize = 63;
/// Three frames have so many bits at least, and what is more than that is not looked for.
const LEAST_BITS: usize = 64;
/// Bits that three frames have at the most, and room for many times as much.
const MOST_KEPT: usize = 1 << 16;
/// After so many frames the noise begins again.
const ROUND: usize = 0xFFFF;
/// Blocks that how loud pulses are is foreseen from: eighths of a frame.
const FORESEEN: [f32; 6] = [0.8169, -0.065_45, 0.1726, 0.0185, -0.0359, 0.0458];
/// How loud pulses are where nothing was before them: its logarithm.
const PLAIN: f32 = -5.240_916;
/// What is remembered of how loud they were is not less than a twentieth, and not more than five times as much.
const REMEMBERED: (f32, f32) = (0.05, 5.0);
/// Frequencies are so far apart at least, as a part of half a turn; and so far from both ends.
const APART: f64 = 0.0125;
const AWAY: f64 = 0.0015;
/// Pulses of a block at the most.
const PULSES: usize = 10;

/// What a block is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Of {
    /// Noise that no bits tell of.
    Still,
    /// Noise, and bits that say which.
    Noise,
    /// What was before, and pulses that come again and again as that does.
    Turns,
    /// What was before, and pulses.
    Pulses,
}

/// A kind of frame.
#[derive(Clone, Copy, Debug)]
struct Kind {
    of: Of,
    blocks: usize,
    /// How long a turn is, is told once and not for each block.
    is_once: bool,
    /// How many of its five pulses are two.
    twice: usize,
}

impl Kind {
    fn new(own: usize) -> Self {
        let more = |own: usize| (2usize.wrapping_shl(u32::from(own >= 3)), own);
        let twice = |own: usize| [0, 2, 5].get(own.wrapping_rem(3)).copied().unwrap_or(0);
        let (of, is_once, (blocks, twice)) = match own {
            0 => (Of::Still, true, (1, 0)),
            1 => (Of::Noise, true, (2, 0)),
            2 => (Of::Turns, true, (2, 0)),
            3..8 => {
                let (blocks, own) = more(own.saturating_sub(2));
                (Of::Pulses, true, (blocks, twice(own)))
            }
            8..14 => {
                let (blocks, own) = more(own.saturating_sub(8));
                (Of::Pulses, false, (blocks, twice(own)))
            }
            _ => (Of::Pulses, false, (8, twice(own.saturating_sub(14)))),
        };
        Self { of, blocks, is_once, twice }
    }
}

/// How long a turn can be, and how that is told.
#[derive(Clone, Copy, Debug)]
struct Turns {
    least: usize,
    most: usize,
    /// Bits of one that is told for a frame.
    bits: u8,
    /// Where the steps change of those that are told for blocks: fourths of samples, then halves, then whole ones.
    steps: [usize; 4],
    /// How many of those there are, and bits of the first.
    range: usize,
    first: u8,
    /// How far the next can be from the last, and its bits.
    near: usize,
    next: u8,
}

/// Bits that tell as many as there are.
fn bits_of(count: usize) -> u8 {
    count
        .saturating_sub(1)
        .checked_ilog2()
        .and_then(|own| u8::try_from(own.saturating_add(1)).ok())
        .unwrap_or(0)
}

impl Turns {
    fn new(rate: u32) -> Option<Self> {
        // (400 a second and 54 a second: rounded so.)
        let rate = usize::try_from(rate).ok()?.wrapping_shl(8);
        let rounded = |own: usize| own.saturating_add(50).wrapping_shr(8);
        let (least, most) =
            (rounded(rate.wrapping_div(400)), rounded(rate.saturating_mul(37).wrapping_div(2000)));
        let wide = most.checked_sub(least)?;
        let part = |own: usize| wide.saturating_mul(own).wrapping_shr(6);
        let steps = [least, part(25), part(44), most.checked_sub(1)?];
        let near = wide.wrapping_shr(3) & !15;
        let range = steps[2]
            .saturating_add(steps[3])
            .saturating_add(1)
            .saturating_add(steps[1].saturating_mul(2))
            .checked_sub(least.saturating_mul(4))?;
        Some(Self {
            least,
            most,
            bits: bits_of(wide),
            steps,
            range,
            first: bits_of(range),
            near,
            next: bits_of(near).saturating_add(1),
        })
    }

    /// How long a turn is, in fourths of a sample.
    fn of(&self, own: usize) -> usize {
        let [one, two, three, four] = self.steps;
        let fine = two.saturating_sub(one).saturating_mul(4);
        let middle = three.saturating_sub(two).saturating_mul(2);
        let Some(own) = own.checked_sub(fine) else {
            return one.saturating_mul(4).saturating_add(own);
        };
        let Some(own) = own.checked_sub(middle) else {
            return two.saturating_mul(4).saturating_add(own.saturating_mul(2));
        };
        three.saturating_add(own).min(four).saturating_mul(4)
    }
}

/// How the frequencies are told.
#[derive(Clone, Copy, Debug)]
struct Voicing {
    order: usize,
    alone: &'static [Stage],
    least: &'static [f64],
    between: &'static [Stage],
    between_least: &'static [f64],
    is_second: bool,
}

/// The filters of three frames.
type Filters = [[f64; ORDER]; FRAMES];

impl Voicing {
    fn new(flags: u32) -> Self {
        let has = |own: u32| flags & own != 0;
        let is_second = has(0x2000);
        let least = usize::from(has(0x4000));
        if has(0x1000) {
            Self {
                order: 16,
                alone: &SIXTEEN,
                least: SIXTEEN_LEAST.get(least).map_or(&[], |own| own),
                between: &SIXTEEN_BETWEEN,
                between_least: &SIXTEEN_BETWEEN_LEAST,
                is_second,
            }
        } else {
            Self {
                order: 10,
                alone: &TEN,
                least: TEN_LEAST.get(least).map_or(&[], |own| own),
                between: &TEN_BETWEEN,
                between_least: &TEN_BETWEEN_LEAST,
                is_second,
            }
        }
    }

    /// How much of what was before is in the first and in the second frame.
    fn way(&self, own: usize) -> &'static [f32] {
        let ten = |own: &'static [f32; 20]| -> &'static [f32] { own };
        let sixteen = |own: &'static [f32; 32]| -> &'static [f32] { own };
        match (self.order, self.is_second) {
            (10, false) => TEN_FIRST_WAY.get(own).map(ten),
            (10, true) => TEN_SECOND_WAY.get(own).map(ten),
            (_, false) => SIXTEEN_FIRST_WAY.get(own).map(sixteen),
            (_, true) => SIXTEEN_SECOND_WAY.get(own).map(sixteen),
        }
        .unwrap_or_default()
    }

    /// Reads what tells one filter.
    fn alone(&self, bits: &mut Bits<'_>) -> [f64; ORDER] {
        let mut own = [0.0; ORDER];
        for (to, least) in own.iter_mut().zip(self.least) {
            *to = *least;
        }
        add(self.alone, bits, &mut own, 1.0);
        own
    }

    /// Reads what tells the filters of three frames: the last, and by how much the others are not between it and the one before them.
    fn three(&self, bits: &mut Bits<'_>, before: &[f64; ORDER]) -> Filters {
        let last = self.alone(bits);
        let way = self.way(bits.place(5));
        let mut more = [0.0; ORDER * 2];
        for (to, least) in more.iter_mut().zip(self.between_least) {
            *to = *least;
        }
        add(self.between, bits, &mut more, -1.0);
        let mut own = [[0.0; ORDER], [0.0; ORDER], last];
        let [first, second, _] = &mut own;
        let places = first.iter_mut().zip(second).zip(last.iter().zip(before));
        for (((first, second), (last, before)), (way, more)) in
            places.zip(way.as_chunks::<2>().0.iter().zip(more.as_chunks::<2>().0))
        {
            let far = before - last;
            *first = f64::from(way[0]) * far + last + more[0];
            *second = f64::from(way[1]) * far + last + more[1];
        }
        own
    }

    /// Those of a filter, in their order and apart from each other.
    fn spread(&self, own: &mut [f64; ORDER]) {
        let own = own.get_mut(..self.order).unwrap_or_default();
        let mut least = AWAY * PI;
        for own in own.iter_mut() {
            *own = own.max(least);
            least = *own + APART * PI;
        }
        if let Some(last) = own.last_mut() {
            *last = last.min((1.0 - AWAY) * PI);
        }
        // (All but the last are in order: it goes to its place.)
        for at in (1..own.len()).rev() {
            if let Some([one, two]) = own.get_mut(at.saturating_sub(1)..=at)
                && *one > *two
            {
                std::mem::swap(one, two);
            }
        }
    }
}

/// Reads a number for each of these, and adds what it stands for.
fn add(stages: &[Stage], bits: &mut Bits<'_>, to: &mut [f64], sign: f64) {
    for stage in stages {
        let from = bits.place(stage.bits).saturating_mul(stage.wide);
        let row = stage.rows.get(from..).unwrap_or_default();
        let to = to.get_mut(stage.from..).unwrap_or_default();
        for (to, own) in to.iter_mut().zip(row).take(stage.wide) {
            *to += sign * stage.step * f64::from(*own);
        }
    }
}

/// The filter that has these frequencies: what of the samples before is to be taken off.
pub(crate) fn filter(order: usize, own: &[f64; ORDER]) -> [f32; ORDER] {
    /// Half of the frequencies, and one more.
    const HALF: usize = ORDER / 2 + 1;
    // Two polynomials: of each second frequency, from the first or from the second. Both are the same read backwards, so half is enough.
    let mut both = [[0.0f64; HALF]; 2];
    for (to, from) in both.iter_mut().zip([0usize, 1]) {
        to[0] = 1.0;
        for own in own.iter().take(order).skip(from).step_by(2) {
            let turn = -2.0 * own.cos();
            // times 1 + turn * z + z^2, from the last on; what is past the middle is what is before it
            let was = *to;
            let (mut one, mut two) = (0.0, 0.0);
            for (to, was) in to.iter_mut().zip(was) {
                *to = turn * one + was + two;
                (one, two) = (was, one);
            }
        }
    }
    let half = order.wrapping_shr(1);
    let [first, second] = both;
    let mut all = [0.0; ORDER];
    let (mut one, mut two) = (1.0, 1.0);
    for ((at, first), second) in (0..half).zip(first.iter().skip(1)).zip(second.iter().skip(1)) {
        let (plus, less) = (first + one, second - two);
        (one, two) = (*first, *second);
        if let Some(to) = all.get_mut(at) {
            *to = single(f64::midpoint(plus, less));
        }
        if let Some(to) = order.checked_sub(at.saturating_add(1)).and_then(|own| all.get_mut(own)) {
            *to = single(0.5 * (plus - less));
        }
    }
    all
}

/// Pulses that come again: where they are, and which.
#[derive(Clone, Copy, Debug, Default)]
struct Again {
    /// How long a turn is in each of the two blocks.
    turns: [i32; 2],
    /// Samples that the pulses of a turn are spread over.
    wide: i32,
    /// How many turns begin in each, and where the first does.
    counts: [i32; 2],
    firsts: [i32; 2],
    is_far: bool,
    /// Where the pulse of the second block is next.
    next: i32,
}

/// The length of a block, to reckon with.
const LONG: i32 = 80;

impl Again {
    /// Reads where the first turn begins: before the frame, or in it.
    fn new(bits: &mut Bits<'_>, turns: [i32; 2], next: i32) -> Self {
        let mut own = bits.get(6).cast_signed();
        let is_far = own >= 54;
        if is_far {
            let more = bits.get(2).cast_signed();
            own = own.saturating_mul(4).saturating_sub(162).saturating_add(more);
        }
        // In steps of two, but for the middle, where they are of one. (Two of them are the other way round.)
        let begin = match own {
            ..14 => own.saturating_mul(2).saturating_sub(11),
            14 => 18,
            15 => 17,
            16..31 => own.saturating_add(3),
            31.. => own.saturating_mul(2).saturating_sub(27),
        };
        let [one, two] = turns.map(|own| own.max(1));
        let wide: i32 = if one.min(two) > 32 { 24 } else { 16 };
        let mut at = begin;
        while at < 0 {
            at = at.saturating_add(one);
        }
        // How many there are from a place to an end.
        let count = |at: i32, end: i32, turn: i32| {
            turn.saturating_sub(1).saturating_add(end).saturating_sub(at).checked_div(turn)
        };
        let first = count(at, LONG, one).unwrap_or(0);
        let mut firsts = [at.saturating_sub(wide.wrapping_shr(1)), 0];
        at = at.saturating_add(first.saturating_mul(one));
        let second = count(at, LONG.saturating_mul(2), two).unwrap_or(0);
        firsts[1] = at.saturating_sub(LONG.saturating_add(wide.wrapping_shr(1)));
        // What begins before a block goes on in it.
        let back = |own: &mut i32, turn: i32| {
            while own.saturating_sub(turn).saturating_add(wide) > 0 {
                *own = own.saturating_sub(turn);
            }
        };
        if begin < LONG {
            back(&mut firsts[1], two);
            if begin < 0 {
                back(&mut firsts[0], one);
            }
        }
        Self { turns: [one, two], wide, counts: [first, second], firsts, is_far, next }
    }

    /// Of a block: how long a turn is, whether one begins in it, and where.
    fn of(&self, block: usize) -> (i32, bool, i32) {
        let ([one, two], [three, four], [five, six]) = (self.turns, self.counts, self.firsts);
        if block == 0 { (one, three > 0, five) } else { (two, four > 0, six) }
    }

    /// Reads the pulses that are around where each turn begins, or if none does, two next to each other.
    fn around(&self, bits: &mut Bits<'_>, block: usize, to: &mut Pulses) {
        let own = bits.get(if self.is_far && block == 0 { 10 } else { 12 }).cast_signed();
        let (turn, has_any, first) = self.of(block);
        if has_any {
            // Three pulses with four bits each, or four with three.
            let (count, bits) = if self.wide == 24 { (3i32, 4u32) } else { (4, 3) };
            for number in 0..count {
                let less = count.saturating_sub(1).saturating_sub(number).cast_unsigned();
                let own = own.wrapping_shr(less.saturating_mul(bits));
                let is_less = own.wrapping_shr(bits.saturating_sub(1)) & 1 == 1;
                let place = own & 1i32.wrapping_shl(bits.saturating_sub(1)).saturating_sub(1);
                let mut at = place.saturating_mul(count).saturating_add(number);
                at = at.saturating_add(first);
                while at < 0 {
                    at = at.saturating_add(turn);
                }
                to.put(at, is_less, Some(turn));
            }
        } else {
            let place = own.wrapping_shr(1) & 0xFF;
            // How far they are from each other: there are fewer places the farther that is.
            let (far, less) = match place {
                ..79 => (1, 0),
                79..156 => (3, 77),
                156..231 => (5, 152),
                231.. => (7, 225),
            };
            let at = place.saturating_add(1).saturating_sub(less);
            let is_less = own & 0x200 != 0;
            to.put(at.saturating_sub(far), is_less, None);
            to.put(at, is_less != (own & 1 == 1), None);
        }
    }

    /// Reads one more pulse, which is where none of those can be. None if there is no such place.
    fn other(&mut self, bits: &mut Bits<'_>, block: usize, to: &mut Pulses) -> Option<()> {
        let (turn, has_any, mut first) = self.of(block);
        let is_any = self.counts[0] > 0;
        if has_any {
            while first.saturating_add(self.wide) < 1 {
                first = first.saturating_add(turn);
            }
        }
        let (half, width) = match (is_any, block) {
            (true, 0) => (16, 5),
            (true, _) => (4, 3),
            (false, _) => (8, 4),
        };
        if is_any && block == 1 && has_any {
            first = self.next;
        }
        let mut is_free = [true; BLOCK];
        if has_any {
            let mut at = first;
            while at < LONG {
                let places = at.max(0)..at.saturating_add(self.wide).clamp(0, LONG);
                let from = usize::try_from(places.start).ok()?;
                let end = usize::try_from(places.end).ok()?;
                is_free.get_mut(from..end).unwrap_or_default().fill(false);
                at = at.saturating_add(turn);
            }
        }
        let mut left = bits.get(width);
        let mut at = if has_any { first.saturating_sub(half) } else { 0 };
        let own = loop {
            let mut own = at;
            while own < 0 {
                own = own.saturating_add(turn);
            }
            let mut place = usize::try_from(own).ok()?;
            if place >= BLOCK {
                place = is_free.iter().position(|own| *own)?;
            }
            let is_it = is_free.get_mut(place)?;
            if std::mem::take(is_it) {
                if left == 0 {
                    break i32::try_from(place).ok()?;
                }
                left = left.saturating_sub(1);
            }
            at = at.saturating_add(1);
        };
        to.put(own, bits.flag(), Some(turn));
        self.next = own.saturating_sub(LONG).checked_rem_euclid(turn).unwrap_or(0);
        Some(())
    }
}

/// The pulses of a block.
#[derive(Clone, Copy, Debug)]
struct Pulses {
    /// Where one is, whether it is less than nothing, and how long after it it comes again.
    own: [Option<(i32, bool, Option<i32>)>; PULSES],
}

impl Pulses {
    fn put(&mut self, at: i32, is_less: bool, turn: Option<i32>) {
        if at < LONG
            && let Some(to) = self.own.iter_mut().find(|own| own.is_none())
        {
            *to = Some((at, is_less, turn));
        }
    }

    /// Reads five, or as many as ten: each of the five has every fifth place.
    fn five(bits: &mut Bits<'_>, kind: Kind) -> Self {
        let mut all = Self { own: [None; PULSES] };
        let width = match kind.blocks {
            2 => 4,
            4 => 3,
            _ => 2,
        };
        for (number, order) in (0i32..5).zip(0..usize::MAX) {
            let is_less = !bits.flag();
            let mut place = || bits.get(width).cast_signed();
            let at = |own: i32| own.saturating_mul(5).saturating_add(number);
            let one = place();
            all.put(at(one), is_less, None);
            if order < kind.twice {
                let two = place();
                all.put(at(two), is_less != (one < two), None);
            }
        }
        all
    }

    fn sound(&self) -> [f32; BLOCK] {
        let mut all = [0.0; BLOCK];
        for (at, is_less, turn) in self.own.iter().flatten().copied() {
            let mut at = at;
            while let Some(to) = usize::try_from(at).ok().and_then(|own| all.get_mut(own)) {
                *to += if is_less { -1.0 } else { 1.0 };
                let Some(turn) = turn.filter(|own| *own > 0) else { break };
                at = at.saturating_add(turn);
            }
        }
        all
    }
}

/// A turn of a block, and how it was told.
#[derive(Clone, Copy, Debug, Default)]
struct Turn {
    /// Fourths of a sample.
    own: usize,
    told: usize,
}

/// What came of three frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Good,
    /// It is not known how they are stored, and so not where the next begin.
    Music,
    /// They are not what they were.
    Bad,
}

/// How long a turn is from one end of a frame to the other: at its beginning, and by how much it grows with each sample, in parts of 1 / 65,536.
#[derive(Clone, Copy, Debug, Default)]
struct Slope {
    from: i32,
    to: i32,
    more: i32,
}

#[derive(Clone, Debug)]
pub(crate) struct Voice {
    align: usize,
    kinds: [Option<Kind>; CODES],
    turns: Turns,
    voicing: Voicing,
    /// Samples between fourths of a sample: how much each has of those around it.
    fourths: [[f32; TAPS]; 3],
    smooth: Option<Smooth>,

    /// What is between packets.
    kept: Option<Kept>,
    number: Option<u32>,
    /// The filters of three frames are told together in the last packet.
    is_joint: bool,
    is_partial: bool,

    /// The frequencies of the last filter.
    before: [f64; ORDER],
    /// What the filters were fed with: as much as the longest turn has, and then that of three frames.
    fed: Vec<f32>,
    behind: usize,
    /// The sound of three frames, after the last of before.
    sound: Vec<f32>,
    /// The same, made smooth.
    smoothed: Vec<f32>,
    /// How loud the last pulses were against what was foreseen: the logarithm, by eighths of a frame.
    louder: [f32; 6],
    /// How loud the last still noise was.
    still: f32,
    frames: usize,
    /// How long the last turn was, if there was one.
    turn: Option<usize>,
    /// Where the pulse of a second block is next.
    next: i32,
}

impl Voice {
    pub(crate) fn new(format: &Format<'_>) -> Result<Self, Error> {
        if format.channels != 1
            || format.align == 0
            || format.extra.len() != HEAD
            || !RATES.contains(&format.rate)
        {
            return Err(Error::Unknown);
        }
        let flags = format.extra.get(FLAGS..).and_then(|own| own.first_chunk());
        let flags = flags.map(|own| u32::from_le_bytes(*own)).ok_or(Error::Unknown)?;
        // Which code a kind has: they are given out in groups of three, and the last has four.
        let mut kinds = [None; CODES];
        let mut bits = Bits::new(format.extra, KINDS_AT.saturating_mul(8), usize::MAX);
        let mut counts = [0usize; 8];
        for kind in 0..KINDS {
            let group = bits.place(3);
            let count = counts.get_mut(group).ok_or(Error::Unknown)?;
            let at = group.saturating_mul(3).saturating_add(*count);
            if *count >= if group == PAIRS { 4 } else { 3 } {
                return Err(Error::Unknown);
            }
            *count = count.saturating_add(1);
            *kinds.get_mut(at).ok_or(Error::Unknown)? = Some(Kind::new(kind));
        }
        let turns = Turns::new(format.rate).ok_or(Error::Unknown)?;
        let voicing = Voicing::new(flags);
        let behind = turns.most.saturating_add(AROUND);
        let mut fourths = [[0.0; TAPS]; 3];
        for (row, part) in fourths.iter_mut().zip([0.25, 0.5, 0.75]) {
            // (The first and the last are not used.)
            for (to, at) in row.iter_mut().zip(0..u8::MAX).skip(1).take(TAPS.saturating_sub(2)) {
                *to = wave(f64::from(at) - real(AROUND) + part);
            }
        }
        let smooth = if flags & 1 == 1 {
            Some(Smooth::new(flags, voicing.order, (turns.least, turns.most))?)
        } else {
            None
        };
        let mut own = Self {
            align: format.align,
            kinds,
            turns,
            voicing,
            fourths,
            smooth,
            kept: None,
            number: None,
            is_joint: false,
            is_partial: false,
            before: [0.0; ORDER],
            fed: Vec::new(),
            behind,
            sound: Vec::new(),
            smoothed: Vec::new(),
            louder: [0.0; 6],
            still: 0.0,
            frames: 0,
            turn: None,
            next: 0,
        };
        grow(&mut own.fed, behind.saturating_add(ALL), 0.0)?;
        grow(&mut own.sound, ORDER.saturating_add(ALL), 0.0)?;
        grow(&mut own.smoothed, ALL, 0.0)?;
        own.forget();
        Ok(own)
    }

    pub(crate) fn align(&self) -> usize {
        self.align
    }

    pub(crate) fn is_partial(&mut self) -> bool {
        std::mem::take(&mut self.is_partial)
    }

    /// Forgets all sound, but not how many frames there were.
    fn forget(&mut self) {
        let order = self.voicing.order;
        for (to, at) in self.before.iter_mut().zip(1..=order) {
            *to = PI * real(at) / real(order.saturating_add(1));
        }
        self.fed.fill(0.0);
        self.sound.fill(0.0);
        self.louder = [0.0; 6];
        self.turn = None;
        self.next = 0;
        if let Some(own) = &mut self.smooth {
            own.forget();
        }
    }

    pub(crate) fn reset(&mut self) {
        self.forget();
        self.kept = None;
        self.number = None;
        self.is_joint = false;
        self.is_partial = false;
        self.still = 0.0;
        self.frames = 0;
    }

    /// Three frames that are not there.
    fn silent(&mut self, to: &mut Vec<f32>) -> Result<(), Error> {
        self.forget();
        self.frames = self.frames.saturating_add(FRAMES).wrapping_rem(ROUND);
        let count = to.len().saturating_add(ALL);
        grow(to, count, 0.0)
    }

    pub(crate) fn packet(&mut self, own: &[u8], to: &mut Vec<f32>) -> Result<Part, Error> {
        let mut bits = Bits::new(own, 0, usize::MAX);
        let number = bits.get(4);
        let is_joint = bits.flag();
        let mut count = 0usize;
        loop {
            let more = bits.place(COUNT);
            count = count.saturating_add(more);
            if more != MORE {
                break;
            }
        }
        let before = bits.place(bits_of(self.align).saturating_add(3));
        let room = bits.left().wrapping_div(LEAST_BITS).saturating_add(2);
        if bits.is_over() || count > room {
            self.kept = None;
            self.number = None;
            self.forget();
            return Ok(Part { is_good: false, early: 0 });
        }
        let mut is_good = true;
        if self.number.is_some_and(|own| own != number) {
            // Packets are missing, and what is kept does not go on here.
            self.kept = None;
            self.forget();
            is_good = false;
        }
        self.number = Some(number.wrapping_add(1) & 15);
        let begin = to.len();
        let end = bits.at().saturating_add(before);
        let mut rest = Bits::new(own, bits.at(), end);
        match self.kept.take() {
            Some(mut kept) => {
                is_good &= before <= bits.left() && kept.add(&mut rest, MOST_KEPT)?;
                is_good &= self.three(&mut kept.bits(), is_joint, to)? != End::Bad;
            }
            None if before > 0 => self.silent(to)?,
            None => {}
        }
        let early = to.len().saturating_sub(begin);
        let mut bits = Bits::new(own, end, usize::MAX);
        // The last that begins here can go on in the next.
        let mut is_known = true;
        for _ in 1..count {
            // (Where one is not what it was, it is not known where the next begins.)
            if is_known {
                let end = self.three(&mut bits, is_joint, to)?;
                is_known = end == End::Good;
                is_good &= end != End::Bad;
            } else {
                self.silent(to)?;
            }
        }
        self.is_joint = is_joint;
        if count > 0 && is_known {
            let mut kept = Kept::new(&bits);
            if kept.add(&mut bits, MOST_KEPT)? {
                self.kept = Some(kept);
            } else {
                is_good = false;
            }
        }
        Ok(Part { is_good, early })
    }

    /// What is left when there is no further packet. False if it is not all there.
    pub(crate) fn finish(&mut self, to: &mut Vec<f32>) -> Result<bool, Error> {
        match self.kept.take() {
            Some(kept) => Ok(self.three(&mut kept.bits(), self.is_joint, to)? != End::Bad),
            None => Ok(true),
        }
    }

    /// Makes the sound of three frames.
    fn three(
        &mut self,
        bits: &mut Bits<'_>,
        is_joint: bool,
        to: &mut Vec<f32>,
    ) -> Result<End, Error> {
        if !bits.flag() {
            // Music, in some way of WMA Pro: how, nobody has published. It is silent, and so is what comes after it in the packet.
            self.is_partial = true;
            self.silent(to)?;
            return Ok(End::Music);
        }
        let Some(count) = self.read(bits, is_joint).filter(|_| !bits.is_over()) else {
            self.silent(to)?;
            return Ok(End::Bad);
        };
        let own = if self.smooth.is_some() {
            self.smoothed.get(..count)
        } else {
            self.sound.get(ORDER..).and_then(|own| own.get(..count))
        };
        let own = own.unwrap_or_default();
        to.try_reserve(own.len()).ok().ok_or(Error::OutOfMemory)?;
        to.extend(own.iter().copied().map(heard));
        // What is before the next. (No voice is so loud, but numbers can say so, and what is no number would stay so.)
        for (own, count) in [(&mut self.fed, self.behind), (&mut self.sound, ORDER)] {
            forward(own, ALL);
            for own in own.iter_mut().take(count) {
                *own = heard(*own);
            }
        }
        Ok(End::Good)
    }

    /// Reads three frames, and how many samples of them are to be heard.
    fn read(&mut self, bits: &mut Bits<'_>, is_joint: bool) -> Option<usize> {
        let count = if bits.flag() { bits.place(12) } else { ALL };
        if count > ALL {
            return None;
        }
        let mut filters = [[0.0; ORDER]; FRAMES];
        if is_joint {
            filters = self.voicing.three(bits, &self.before);
            for own in &mut filters {
                self.voicing.spread(own);
            }
        }
        for (number, own) in (0..FRAMES).zip(&mut filters) {
            if !is_joint {
                *own = self.voicing.alone(bits);
                self.voicing.spread(own);
            }
            self.frame(bits, number.saturating_mul(FRAME), own)?;
            self.before = *own;
        }
        if bits.flag() {
            // Something that is not known, and of no matter.
            let count = bits.place(4).saturating_add(1);
            bits.skip(count.saturating_mul(10));
        }
        Some(count)
    }

    /// Reads the kind of a frame.
    fn kind(&self, bits: &mut Bits<'_>) -> Option<Kind> {
        let mut from = 0usize;
        for _ in 0..PAIRS {
            match bits.place(2) {
                3 => from = from.saturating_add(3),
                own => return *self.kinds.get(from.saturating_add(own))?,
            }
        }
        *self.kinds.get(from.saturating_add(bits.place(2)))?
    }

    /// Makes the sound of a frame, which begins at this sample of the three.
    fn frame(&mut self, bits: &mut Bits<'_>, at: usize, filter_of: &[f64; ORDER]) -> Option<()> {
        let kind = self.kind(bits)?;
        let mut slope = Slope::default();
        let mut turn = Turn::default();
        let mut again = Again { next: self.next, ..Again::default() };
        let mut last = None;
        match kind.of {
            Of::Still => self.still = *STILL.get(bits.place(8))?,
            Of::Noise => {}
            Of::Turns | Of::Pulses => {
                if kind.is_once {
                    let own = self.turns.least.saturating_add(bits.place(self.turns.bits));
                    let own = own.min(self.turns.most.saturating_sub(1));
                    // (If it is far from the last, it is the same all along.)
                    let far = own.abs_diff(self.turn.unwrap_or(0)).saturating_mul(20);
                    let was =
                        self.turn.filter(|was| far <= own.saturating_add(*was)).unwrap_or(own);
                    last = Some(own);
                    let [from, own] = [was, own].map(|own| i32::try_from(own).unwrap_or(0));
                    let more = own.saturating_sub(from).wrapping_shl(16).wrapping_div(160);
                    slope = Slope { from, to: own, more };
                    if kind.of == Of::Turns {
                        let turn = |block| slope.of_block(block, 2);
                        again = Again::new(bits, [turn(0), turn(1)], self.next);
                    }
                }
            }
        }
        let size = FRAME.checked_div(kind.blocks)?;
        let mut first = None;
        for block in 0..kind.blocks {
            let at = at.saturating_add(block.saturating_mul(size));
            if matches!(kind.of, Of::Still | Of::Noise) {
                self.noise(bits, kind.of, block, (at, size))?;
            } else {
                let louder = if kind.is_once {
                    turn.own =
                        usize::try_from(slope.of_block(block, kind.blocks)).ok()?.saturating_mul(4);
                    slope
                } else {
                    turn = self.next_turn(bits, (block > 0).then_some(turn));
                    last = Some(turn.own.wrapping_shr(2));
                    Slope::default()
                };
                self.pulses(bits, kind, block, (at, size), (turn, louder), &mut again)?;
            }
            self.next = again.next;
            first = first.or(Some(turn.own.wrapping_shr(2)));
            // Between the last filter and this one, by the middle of the block.
            let part = (real(block) + 0.5) / real(kind.blocks);
            let own = self.filter(filter_of, part);
            self.synth(&own, at, size);
        }
        self.after(filter_of, kind.of, at, first.unwrap_or(0));
        self.frames = self.frames.saturating_add(1).wrapping_rem(ROUND);
        self.turn = last;
        Some(())
    }

    /// The filter so far on the way from the last to this one.
    fn filter(&self, own: &[f64; ORDER], part: f64) -> [f32; ORDER] {
        let mut between = *own;
        for (to, before) in between.iter_mut().zip(self.before) {
            *to = before + part * (*to - before);
        }
        filter(self.voicing.order, &between)
    }

    /// The sound of what this filter is fed with.
    fn synth(&mut self, filter: &[f32; ORDER], at: usize, size: usize) {
        let fed = self.fed.get(self.behind.saturating_add(at)..).unwrap_or_default();
        for (at, fed) in (at..at.saturating_add(size)).zip(fed) {
            let Some(own) = self.sound.get_mut(at..=at.saturating_add(ORDER)) else { return };
            let Some((to, before)) = own.split_last_mut() else { return };
            *to = before.iter().rev().zip(filter).fold(*fed, |all, (own, by)| all - own * by);
        }
    }

    /// Makes the frame smooth, if the file says so: half of it at a time.
    fn after(&mut self, own: &[f64; ORDER], of: Of, at: usize, turn: usize) {
        for (half, part) in [(0, 0.5), (BLOCK, 1.0)] {
            let filter = self.filter(own, part);
            let Some(smooth) = &mut self.smooth else { return };
            let at = at.saturating_add(half);
            let end = at.saturating_add(BLOCK);
            if let (Some(from), Some(to)) =
                (self.sound.get(at..end.saturating_add(ORDER)), self.smoothed.get_mut(at..end))
            {
                smooth.block(from, to, &filter, of, turn);
            }
        }
    }

    /// Where the noise begins of a block that has no bits for it.
    fn chance(&self, block: usize, size: usize) -> usize {
        let own = block.saturating_mul(1877).saturating_add(self.frames);
        let own = own.checked_sub(ROUND).unwrap_or(own);
        let by = own.wrapping_rem(9).saturating_mul(5).saturating_add(6);
        let own = own.saturating_mul(49_995).checked_div(by).unwrap_or(0) & 0xFFFF;
        own.checked_rem(1000usize.saturating_sub(size)).unwrap_or(0)
    }

    fn noise(
        &mut self,
        bits: &mut Bits<'_>,
        of: Of,
        block: usize,
        (at, size): (usize, usize),
    ) -> Option<()> {
        let (from, loud) = if of == Of::Noise {
            (bits.place(8), *LOUD.get(bits.place(6))?)
        } else {
            (self.chance(block, size), self.still)
        };
        self.louder = [0.0; 6];
        let to = self.fed.get_mut(self.behind.saturating_add(at)..)?;
        for (to, own) in to.iter_mut().zip(NOISE.get(from..)?).take(size) {
            *to = own * loud;
        }
        Some(())
    }

    /// Reads how long the turns of a block are.
    fn next_turn(&self, bits: &mut Bits<'_>, last: Option<Turn>) -> Turn {
        let near = self.turns.near;
        let told = match last {
            Some(last) => {
                last.told.saturating_sub(near).saturating_add(bits.place(self.turns.next))
            }
            None => bits.place(self.turns.first),
        };
        let most = self.turns.range.saturating_sub(near);
        Turn { own: self.turns.of(told), told: told.min(most).max(near) }
    }

    /// What a block with pulses is made of.
    fn pulses(
        &mut self,
        bits: &mut Bits<'_>,
        kind: Kind,
        block: usize,
        (at, size): (usize, usize),
        (turn, slope): (Turn, Slope),
        again: &mut Again,
    ) -> Option<()> {
        let pulses = if kind.of == Of::Turns {
            let mut pulses = Pulses { own: [None; PULSES] };
            again.around(bits, block, &mut pulses);
            if again.other(bits, block, &mut pulses).is_none() {
                // There is no place for that pulse: noise instead.
                let louder = self.louder;
                self.noise(bits, Of::Still, block, (at, size))?;
                self.louder = louder;
                bits.skip(8);
                return Some(());
            }
            pulses
        } else {
            Pulses::five(bits, kind)
        };
        let (before, own) = *GAINS.get(bits.place(7))?;
        let own = f32::from(own) / 1000.0;
        let foreseen =
            self.louder.iter().zip(FORESEEN).fold(PLAIN, |all, (own, by)| all + own * by);
        let loud = foreseen.exp() * own;
        // (A frame is eight parts, and a block some of them.)
        let parts = 8usize.checked_div(kind.blocks)?;
        let kept = own.max(REMEMBERED.0).min(REMEMBERED.1).ln();
        for _ in 0..parts {
            self.louder.rotate_right(1);
            self.louder[0] = kept;
        }
        let at = at.saturating_add(self.behind);
        if kind.is_once {
            self.bend(slope, block.saturating_mul(size), (at, size))?;
        } else {
            let whole = turn.own.wrapping_shr(2);
            let taps = (turn.own & 3).checked_sub(1).and_then(|own| self.fourths.get(own)).copied();
            self.copy(whole, taps.as_ref(), (at, size))?;
        }
        let before = f32::from(before) / 100.0;
        let to = self.fed.get_mut(at..)?;
        for (to, pulse) in to.iter_mut().zip(pulses.sound()).take(size) {
            *to = *to * before + pulse * loud;
        }
        Some(())
    }

    /// What was a turn before, again.
    fn copy(
        &mut self,
        turn: usize,
        taps: Option<&[f32; TAPS]>,
        (at, size): (usize, usize),
    ) -> Option<()> {
        for at in at..at.saturating_add(size) {
            let from = at.checked_sub(turn)?;
            let own = match taps {
                Some(taps) => {
                    let own = self.fed.get(from.checked_sub(AROUND)?..)?.first_chunk::<TAPS>()?;
                    own.iter().zip(taps).fold(0.0, |all, (own, by)| all + own * by)
                }
                None => *self.fed.get(from)?,
            };
            *self.fed.get_mut(at)? = own;
        }
        Some(())
    }

    /// The same where a turn gets longer or shorter all along.
    fn bend(&mut self, slope: Slope, from: usize, (at, size): (usize, usize)) -> Option<()> {
        let mut done = 0usize;
        while done < size {
            let own = slope.at(i32::try_from(from.saturating_add(done)).ok()?);
            let turn = own.saturating_add(0x6FFF).wrapping_shr(16);
            // Eighths of a sample: how far it is, and 5 is none.
            let part = turn.wrapping_shl(16).saturating_sub(own).saturating_mul(8);
            let part = part.saturating_add(0x5_8000);
            // So long that is the same.
            let left = size.saturating_sub(done);
            let next = if slope.more > 0 { part } else { part.saturating_add(0x1_0000) } & !0xFFFF;
            let same =
                part.saturating_sub(next).checked_div(slope.more).map(|own| own.wrapping_div(8));
            let count = same.map_or(left, |own| usize::try_from(own).unwrap_or(0).max(1).min(left));
            let taps = usize::try_from(part.wrapping_shr(16)).ok()?.checked_sub(1)?;
            let taps = BETWEEN.get(taps)?;
            self.copy(usize::try_from(turn).ok()?, Some(taps), (at.saturating_add(done), count))?;
            done = done.saturating_add(count);
        }
        Some(())
    }
}

impl Slope {
    /// How long a turn is at this sample of the frame, in parts of 1 / 65,536.
    fn at(self, sample: i32) -> i32 {
        self.from.wrapping_shl(16).saturating_add(self.more.saturating_mul(sample))
    }

    /// How long it is in the middle of a block of so many.
    fn of_block(self, block: usize, blocks: usize) -> i32 {
        let part = |own: usize| i32::try_from(own).unwrap_or(0);
        let (own, all) = (part(block.saturating_mul(2).saturating_add(1)), part(blocks));
        let twice = all.saturating_mul(2);
        own.saturating_mul(self.to)
            .saturating_add(twice.saturating_sub(own).saturating_mul(self.from))
            .saturating_add(all)
            .checked_div(twice)
            .unwrap_or(0)
    }
}

/// A sample between two: a wave that has no more than there was, and that ends after some samples.
fn wave(at: f64) -> f32 {
    let own = PI * at;
    single(own.sin() / own * (0.5 + 0.46 * (own / 4.0).cos()))
}
