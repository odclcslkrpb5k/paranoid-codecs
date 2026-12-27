//! The lines of the bands of music: pulses, or what is made of other bands where there are none (RFC 6716, 4.3.4).

use crate::numbers::{COSTS, COSTS_AT, WIDTHS};
use crate::pulses::{LINES, Ways};
use crate::range::Range;
use crate::shares::{BANDS, BIT, Each, Form, Shares, edge, whole};
use crate::waves::single;

/// Lines of a frame at the most, of one channel.
pub(crate) const FULL: usize = 960;
/// An angle that is a quarter of a turn: all is in the second half.
const QUARTER: i32 = 16_384;
/// 32,768, to which angles' cosines are reckoned.
const ONE: f32 = 32_768.0;

/// The next of numbers by lot.
pub(crate) fn lot(seed: u32) -> u32 {
    seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
}

/// How far the pulses of a band are spread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spread {
    Not,
    Little,
    Some,
    Much,
}

/// What a frame says of its bands before their pulses.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan<'a> {
    pub(crate) ways: &'a Ways,
    pub(crate) form: Form,
    pub(crate) shares: &'a Shares,
    pub(crate) spread: Spread,
    /// How much shorter each band's blocks are, or longer.
    pub(crate) turns: &'a Each,
    pub(crate) is_short: bool,
    /// The side is never upside down: as it is where there is one channel to be heard.
    pub(crate) is_upright: bool,
}

/// The lines of a frame, and which short blocks of each band have any that were told.
#[derive(Clone, Debug)]
pub(crate) struct Lines {
    pub(crate) own: [[f32; FULL]; 2],
    pub(crate) blocks: [[u32; BANDS]; 2],
}

/// What goes with the bits through all bands.
struct Reader<'a, 'b> {
    plan: &'a Plan<'a>,
    range: &'a mut Range<'b>,
    band: usize,
    turn: i32,
    /// Bits that all bands have left, in 1/8.
    left: i32,
    seed: u32,
}

/// Lines of two channels, or of two halves: how they are told apart.
#[derive(Clone, Copy, Debug)]
struct Angle {
    is_turned: bool,
    first: f32,
    second: f32,
    /// By how much more bits the first has.
    more: i32,
    /// Of which a quarter of a turn is 16,384.
    turn: i32,
}

/// The product of two numbers of 16 bits, of which 15 are kept.
fn part(one: i32, other: i32) -> i32 {
    one.wrapping_mul(other).wrapping_add(16_384) >> 15
}

/// The cosine of a quarter turn's part, as whole numbers have it.
fn cosine(own: i32) -> i32 {
    let square = own.wrapping_mul(own).wrapping_add(4096) >> 13;
    let sum = 8277i32.wrapping_add(part(-626, square));
    let sum = part(square, (-7651i32).wrapping_add(part(square, sum)));
    32_768i32.wrapping_sub(square).wrapping_add(sum)
}

/// The logarithm of the ratio of a sine to its cosine, in 1/2048.
fn tangent(sine: i32, cosine: i32) -> i32 {
    let split = |own: i32| {
        let empty = own.cast_unsigned().leading_zeros();
        let own = own.wrapping_shl(empty.wrapping_sub(17));
        (empty.cast_signed(), part(own, part(own, -2597).wrapping_add(7932)))
    };
    let ((above, sine), (below, cosine)) = (split(sine), split(cosine));
    below.wrapping_sub(above).wrapping_mul(2048).wrapping_add(sine).wrapping_sub(cosine)
}

/// So many ones.
fn ones(count: usize) -> u32 {
    1u32.wrapping_shl(u32::try_from(count).unwrap_or(0)).wrapping_sub(1)
}

fn shift(own: usize) -> u32 {
    u32::try_from(own).unwrap_or(0)
}

/// Reads all bands' lines. `total` is all bits of the frame, in 1/8. Returns the lot's next number.
pub(crate) fn read(
    range: &mut Range<'_>,
    plan: &Plan<'_>,
    total: i32,
    seed: u32,
    to: &mut Lines,
) -> u32 {
    let form = &plan.form;
    let times = |band: usize| edge(band).wrapping_shl(form.length);
    let blocks = if plan.is_short { 1usize.wrapping_shl(form.length) } else { 1 };
    let mut own = Reader { plan, range, band: 0, turn: 0, left: 0, seed };
    // (What bands without pulses are made of: the lines of those before, each band as loud as its width.)
    let mut before = [[0.0f32; FULL]; 2];
    let start = times(form.from);
    let mut balance = plan.shares.left;
    let mut is_apart = plan.shares.is_apart;
    let mut source = 0usize;
    let mut is_next = true;
    let turns = plan.turns.iter().zip(&plan.shares.pulses);
    for (band, (turn, pulses)) in (0..form.to).zip(turns).skip(form.from) {
        (own.band, own.turn) = (band, *turn);
        let lines = form.lines(band);
        let from = times(band);
        let told = own.range.told_finely();
        if band != form.from {
            balance = balance.wrapping_sub(told);
        }
        own.left = total.wrapping_sub(told).wrapping_sub(1);
        let mut bits = 0;
        if band < plan.shares.coded {
            let share = whole(plan.shares.coded.saturating_sub(band)).min(3);
            let more = balance.checked_div(share).unwrap_or(0);
            bits = pulses.wrapping_add(more).min(own.left.wrapping_add(1)).clamp(0, 16_383);
        }
        let is_second = band == form.from.saturating_add(1);
        if (from.saturating_sub(lines) >= start || is_second) && (is_next || source == 0) {
            source = band;
        }
        if is_second {
            let more = lines.saturating_sub(form.lines(form.from));
            widen(&mut before, form.lines(form.from), more, is_apart);
        }
        if is_apart && band == plan.shares.joined {
            // (Before anything is made of them; and not of what `widen` put behind them.)
            is_apart = false;
            let [one, two] = &mut before;
            for (one, two) in one.iter_mut().zip(two).take(from.saturating_sub(start)) {
                *one = f32::midpoint(*one, *two);
            }
        }
        let is_folded = source != 0 && (plan.spread != Spread::Much || blocks > 1 || *turn < 0);
        let mut low = [[0.0f32; LINES]; 2];
        let mut has = [ones(blocks); 2];
        if is_folded {
            let place = times(source).saturating_sub(start).saturating_sub(lines);
            for (to, own) in low.iter_mut().zip(&before) {
                let own = own.get(place..).unwrap_or_default();
                for (to, own) in to.iter_mut().zip(own).take(lines) {
                    *to = *own;
                }
            }
            let place = place.saturating_add(start);
            has = to.blocks.map(|own| marks(form, &own, band, source, place));
        }
        let keep = from.saturating_sub(start);
        let [keep_one, keep_two] =
            before.each_mut().map(|own| own.get_mut(keep..).unwrap_or_default());
        let [first, second] = &mut to.own;
        let first = first.get_mut(from..from.saturating_add(lines)).unwrap_or_default();
        let second = second.get_mut(from..from.saturating_add(lines)).unwrap_or_default();
        let [low_one, low_two] = &mut low;
        let [low_one, low_two] =
            [low_one, low_two].map(|own| if is_folded { own.get_mut(..lines) } else { None });
        let made = if is_apart {
            let one = own.band(first, bits >> 1, blocks, low_one, 1.0, has[0]);
            let two = own.band(second, bits >> 1, blocks, low_two, 1.0, has[1]);
            put(keep_two, second);
            put(keep_one, first);
            [one, two]
        } else if form.is_pair {
            [own.pair([first, second], bits, blocks, low_one, has[0] | has[1], keep_one); 2]
        } else {
            // (Of one channel both are the same.)
            let made = own.band(first, bits, blocks, low_one, 1.0, has[0]);
            put(keep_one, first);
            [made; 2]
        };
        for (to, own) in to.blocks.iter_mut().zip(made) {
            if let Some(to) = to.get_mut(band) {
                *to = own;
            }
        }
        balance = balance.wrapping_add(*pulses).wrapping_add(told);
        is_next = bits > whole(lines).wrapping_mul(BIT);
    }
    own.seed
}

/// Makes the first band above speech longer, as the second one is wider and can be made of it.
fn widen(own: &mut [[f32; FULL]; 2], lines: usize, more: usize, is_apart: bool) {
    let from = lines.saturating_sub(more);
    for own in own.iter_mut().take(if is_apart { 2 } else { 1 }) {
        for at in 0..more {
            let line = own.get(from.wrapping_add(at)).copied().unwrap_or(0.0);
            if let Some(to) = own.get_mut(lines.wrapping_add(at)) {
                *to = line;
            }
        }
    }
}

/// Which blocks of what a band is made of have something: of all bands that it is made of, from `place` on.
fn marks(form: &Form, own: &[u32; BANDS], band: usize, source: usize, place: usize) -> u32 {
    let times = |band: usize| edge(band).wrapping_shl(form.length);
    let end = place.saturating_add(form.lines(band));
    let is_in = |other: usize| {
        times(other.saturating_add(1)) > place && (times(other) < end || other < source)
    };
    (0..band).zip(own).filter(|own| is_in(own.0)).fold(0, |all, own| all | own.1)
}

/// Keeps a band's lines for others.
fn put(to: &mut [f32], own: &[f32]) {
    let loud = if own.len() == 1 { 1.0 } else { size(own.len()).sqrt() };
    for (to, own) in to.iter_mut().zip(own) {
        *to = *own * loud;
    }
}

fn size(own: usize) -> f32 {
    f32::from(u16::try_from(own).unwrap_or(0))
}

impl Reader<'_, '_> {
    /// Reads whether a line is below 0, if there is a bit for it.
    fn sign(&mut self) -> f32 {
        if self.left < BIT {
            return 1.0;
        }
        self.left = self.left.wrapping_sub(BIT);
        if self.range.bits(1) == 1 { -1.0 } else { 1.0 }
    }

    /// Reads a band of one channel, and returns which of its blocks have something.
    fn band(
        &mut self,
        to: &mut [f32],
        bits: i32,
        blocks: usize,
        low: Option<&mut [f32]>,
        loud: f32,
        has: u32,
    ) -> u32 {
        /// Which of half as many blocks have something, if of each pair one has.
        const JOINED: [u32; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];
        if let [only] = to {
            *only = self.sign();
            return 1;
        }
        let lines = to.len();
        let is_long = blocks == 1;
        let (mut blocks, mut has, mut low) = (blocks, has, low);
        let mut each = lines.checked_div(blocks).unwrap_or(0);
        let mut turn = self.turn;
        let joined = usize::try_from(turn).unwrap_or(0);
        for time in 0..joined {
            if let Some(low) = &mut low {
                halve(low, 1usize.wrapping_shl(shift(time)));
            }
            let get = |own: u32| {
                usize::try_from(own).ok().and_then(|own| JOINED.get(own)).copied().unwrap_or(3)
            };
            has = get(has & 15) | get(has >> 4).wrapping_shl(2);
        }
        blocks = blocks.wrapping_shr(shift(joined));
        each = each.wrapping_shl(shift(joined));
        let mut split = 0usize;
        while each & 1 == 0 && turn < 0 {
            if let Some(low) = &mut low {
                halve(low, blocks);
            }
            has |= has.wrapping_shl(shift(blocks));
            blocks = blocks.wrapping_mul(2);
            each >>= 1;
            split = split.wrapping_add(1);
            turn = turn.wrapping_add(1);
        }
        // (The lines of a block are put next to each other.)
        let stride = blocks.wrapping_shl(shift(joined));
        if blocks > 1
            && let Some(low) = &mut low
        {
            gather(low, stride, is_long, true);
        }
        let low = low.map(|own| &*own);
        let mut own =
            self.lines(to, bits, blocks, low, self.plan.form.length.cast_signed(), loud, has);
        if blocks > 1 {
            gather(to, stride, is_long, false);
        }
        for _ in 0..split {
            blocks >>= 1;
            own |= own.wrapping_shr(shift(blocks));
            halve(to, blocks);
        }
        for time in 0..joined {
            // (Each block's bit is that of two.)
            own = (0..8u32).fold(0, |all, at| {
                all | (own.wrapping_shr(at) & 1).wrapping_mul(3).wrapping_shl(at.wrapping_mul(2))
            });
            halve(to, 1usize.wrapping_shl(shift(time)));
        }
        own & ones(blocks.wrapping_shl(shift(joined)))
    }

    /// Reads a band of two channels that are told together.
    fn pair(
        &mut self,
        [one, two]: [&mut [f32]; 2],
        bits: i32,
        blocks: usize,
        low: Option<&mut [f32]>,
        has: u32,
        keep: &mut [f32],
    ) -> u32 {
        if let ([one], [two]) = (&mut *one, &mut *two) {
            *one = self.sign();
            *two = self.sign();
            put(keep, &[*one]);
            return 1;
        }
        let lines = one.len();
        let (mut bits, mut some) = (bits, has);
        let before = bits;
        let length = self.plan.form.length.cast_signed();
        let own = self.angle(lines, &mut bits, blocks, blocks, length, true, &mut some);
        let used = before.wrapping_sub(bits);
        let made;
        if let ([one_0, one_1], [two_0, two_1]) = (&mut *one, &mut *two) {
            let is_both = own.turn != 0 && own.turn != QUARTER;
            let for_sign = if is_both { BIT } else { 0 };
            self.left = self.left.wrapping_sub(used.wrapping_add(for_sign));
            let mut sign = 1.0;
            if is_both && self.range.bits(1) == 1 {
                sign = -1.0;
            }
            let mut told = [0.0f32; 2];
            made = self.band(&mut told, bits.wrapping_sub(for_sign), blocks, low, 1.0, has);
            put(keep, &told);
            let other = [-sign * told[1], sign * told[0]];
            let (middle, side) = if own.turn > QUARTER / 2 { (other, told) } else { (told, other) };
            let middle = middle.map(|line| own.first * line);
            let side = side.map(|line| own.second * line);
            (*one_0, *one_1) = (middle[0] - side[0], middle[1] - side[1]);
            (*two_0, *two_1) = (middle[0] + side[0], middle[1] + side[1]);
        } else {
            self.left = self.left.wrapping_sub(used);
            let (first, second) = parts(bits, own.more);
            let before = self.left;
            let above = some.wrapping_shr(shift(blocks));
            if first >= second {
                let made_one = self.band(one, first, blocks, low, 1.0, some);
                put(keep, one);
                let rest = first.wrapping_sub(before.wrapping_sub(self.left));
                let second = second.wrapping_add(extra(rest, own.turn != 0));
                made = made_one | self.band(two, second, blocks, None, own.second, above);
            } else {
                let made_two = self.band(two, second, blocks, None, own.second, above);
                let rest = second.wrapping_sub(before.wrapping_sub(self.left));
                let first = first.wrapping_add(extra(rest, own.turn != QUARTER));
                made = made_two | self.band(one, first, blocks, low, 1.0, some);
                put(keep, one);
            }
            merge(one, two, own.first);
        }
        if own.is_turned {
            for own in two {
                *own = -*own;
            }
        }
        made
    }

    /// Reads how two halves of lines, or two channels, share what they have.
    #[expect(clippy::too_many_arguments, reason = "what the format has it depend on")]
    fn angle(
        &mut self,
        lines: usize,
        bits: &mut i32,
        blocks: usize,
        blocks_before: usize,
        length: i32,
        is_pair: bool,
        has: &mut u32,
    ) -> Angle {
        let width = WIDTHS.get(self.band).copied().unwrap_or(0);
        let width = width.wrapping_add(length.wrapping_mul(BIT));
        let offset = (width >> 1).wrapping_sub(if is_pair && lines == 2 { 16 } else { 4 });
        let mut steps = steps(whole(lines), *bits, offset, width, is_pair);
        if is_pair && self.band >= self.plan.shares.joined {
            steps = 1;
        }
        let before = self.range.told_finely();
        let mut angle = 0u32;
        let mut is_turned = false;
        if steps > 1 {
            let half = steps >> 1;
            let own = if is_pair && lines > 2 {
                // (The first half is three times as likely.)
                let edge = half.wrapping_add(1).wrapping_mul(3);
                let all = edge.wrapping_add(half);
                let at = self.range.place(all);
                let own = if at < edge {
                    at.wrapping_div(3)
                } else {
                    at.wrapping_sub(edge).wrapping_add(half).wrapping_add(1)
                };
                let (from, to) = if own <= half {
                    (own.wrapping_mul(3), own.wrapping_mul(3).wrapping_add(3))
                } else {
                    let from = own.wrapping_sub(half).wrapping_sub(1).wrapping_add(edge);
                    (from, from.wrapping_add(1))
                };
                self.range.take(from, to, all);
                own
            } else if blocks_before > 1 || is_pair {
                self.range.even(steps.wrapping_add(1))
            } else {
                self.sloped(steps)
            };
            angle = own.wrapping_mul(16_384).checked_div(steps).unwrap_or(0);
        } else if is_pair {
            if *bits > 2 * BIT && self.left > 2 * BIT {
                is_turned = self.range.chance(2);
            }
            is_turned &= !self.plan.is_upright;
        }
        *bits = bits.wrapping_sub(self.range.told_finely().wrapping_sub(before));
        let angle = angle.cast_signed();
        let (first, second, more) = match angle {
            0 => {
                *has &= ones(blocks);
                (32_767, 0, -QUARTER)
            }
            QUARTER => {
                *has &= ones(blocks).wrapping_shl(shift(blocks));
                (0, 32_767, QUARTER)
            }
            _ => {
                let (first, second) = (cosine(angle), cosine(QUARTER.wrapping_sub(angle)));
                let lines = whole(lines).wrapping_sub(1).wrapping_mul(128);
                (first, second, part(lines, tangent(second, first)))
            }
        };
        let real = |own: i32| f32::from(i16::try_from(own).unwrap_or(0)) / ONE;
        Angle { is_turned, first: real(first), second: real(second), more, turn: angle }
    }

    /// Reads an angle that is the likelier, the nearer it is to the middle.
    fn sloped(&mut self, steps: u32) -> u32 {
        let half = steps >> 1;
        let next = half.wrapping_add(1);
        let all = next.wrapping_mul(next);
        let at = self.range.place(all);
        let below = |own: u32| own.wrapping_mul(own.wrapping_add(1)) >> 1;
        let (own, from, count);
        if at < below(half) {
            own = at.wrapping_mul(8).wrapping_add(1).isqrt().wrapping_sub(1) >> 1;
            (from, count) = (below(own), own.wrapping_add(1));
        } else {
            let rest = all.wrapping_sub(at).wrapping_sub(1);
            let root = rest.wrapping_mul(8).wrapping_add(1).isqrt();
            own = steps.wrapping_add(1).wrapping_mul(2).wrapping_sub(root) >> 1;
            count = steps.wrapping_add(1).wrapping_sub(own);
            from = all.wrapping_sub(below(count));
        }
        self.range.take(from, from.wrapping_add(count), all);
        own
    }

    /// Reads lines, in halves as long as there are more bits than one number of pulses needs.
    #[expect(clippy::too_many_arguments, reason = "what the format has it depend on")]
    fn lines(
        &mut self,
        to: &mut [f32],
        bits: i32,
        blocks: usize,
        low: Option<&[f32]>,
        length: i32,
        loud: f32,
        has: u32,
    ) -> u32 {
        let costs = costs(self.band, length);
        let most = costs.last().copied().map_or(0, i32::from);
        if length < 0 || bits <= most.saturating_add(12) || to.len() <= 2 {
            return self.told(to, bits, blocks, low, loud, has, costs);
        }
        let half = to.len() >> 1;
        let length = length.wrapping_sub(1);
        let (mut bits, mut some) = (bits, has);
        if blocks == 1 {
            some = (some & 1) | some.wrapping_shl(1);
        }
        let before = blocks;
        let blocks = blocks.div_ceil(2);
        let had = bits;
        let own = self.angle(half, &mut bits, blocks, before, length, false, &mut some);
        let mut more = own.more;
        if before > 1 && own.turn & 0x3fff != 0 {
            // (Short blocks are heard after a loud one, and less before it.)
            if own.turn > QUARTER / 2 {
                more =
                    more.wrapping_sub(more.wrapping_shr(4i32.wrapping_sub(length).cast_unsigned()));
            } else {
                let by = 5i32.wrapping_sub(length).cast_unsigned();
                let lines = whole(half).wrapping_mul(BIT).wrapping_shr(by);
                more = more.wrapping_add(lines).min(0);
            }
        }
        self.left = self.left.wrapping_sub(had.wrapping_sub(bits));
        let (first, second) = parts(bits, more);
        let (low_one, low_two) = low
            .and_then(|own| own.split_at_checked(half))
            .map_or((None, None), |own| (Some(own.0), Some(own.1)));
        let (one, two) = to.split_at_mut_checked(half).unwrap_or_default();
        let had = self.left;
        let above = some.wrapping_shr(shift(blocks));
        let up = shift(before >> 1);
        let (loud_one, loud_two) = (loud * own.first, loud * own.second);
        if first >= second {
            let made = self.lines(one, first, blocks, low_one, length, loud_one, some);
            let rest = first.wrapping_sub(had.wrapping_sub(self.left));
            let second = second.wrapping_add(extra(rest, own.turn != 0));
            made | self
                .lines(two, second, blocks, low_two, length, loud_two, above)
                .wrapping_shl(up)
        } else {
            let made =
                self.lines(two, second, blocks, low_two, length, loud_two, above).wrapping_shl(up);
            let rest = second.wrapping_sub(had.wrapping_sub(self.left));
            let first = first.wrapping_add(extra(rest, own.turn != QUARTER));
            made | self.lines(one, first, blocks, low_one, length, loud_one, some)
        }
    }

    /// Reads the pulses of lines, or makes these of others if there are none.
    #[expect(clippy::too_many_arguments, reason = "what the format has it depend on")]
    fn told(
        &mut self,
        to: &mut [f32],
        bits: i32,
        blocks: usize,
        low: Option<&[f32]>,
        loud: f32,
        has: u32,
        costs: &[u8],
    ) -> u32 {
        let cost = |own: usize| {
            let own = own.checked_sub(1).and_then(|at| costs.get(at));
            own.map_or(0, |own| i32::from(*own).wrapping_add(1))
        };
        let mut own = nearest(costs, bits);
        self.left = self.left.wrapping_sub(cost(own));
        while self.left < 0 && own > 0 {
            self.left = self.left.wrapping_add(cost(own));
            own = own.wrapping_sub(1);
            self.left = self.left.wrapping_sub(cost(own));
        }
        if own > 0 {
            let count = if own < 8 {
                own
            } else {
                (8 | (own & 7)).wrapping_shl(shift(own >> 3).wrapping_sub(1))
            };
            let mut pulses = [0i32; LINES];
            let pulses = pulses.get_mut(..to.len()).unwrap_or_default();
            let squares = self.plan.ways.read(self.range, count, pulses);
            let by = loud / single(f64::from(squares)).sqrt();
            for (to, own) in to.iter_mut().zip(&*pulses) {
                *to = by * single(f64::from(*own));
            }
            spread(to, blocks, count, self.plan.spread);
            let each = to.len().checked_div(blocks).unwrap_or(0).max(1);
            if blocks <= 1 {
                return 1;
            }
            return pulses.chunks(each).zip(0..32u32).fold(0, |all, (own, at)| {
                all | u32::from(own.iter().any(|own| *own != 0)).wrapping_shl(at)
            });
        }
        let has = has & ones(blocks);
        if has == 0 {
            to.fill(0.0);
            return 0;
        }
        let made = if let Some(low) = low {
            for (to, own) in to.iter_mut().zip(low) {
                self.seed = lot(self.seed);
                // (A little noise, so that no line is nothing.)
                let noise = if self.seed & 0x8000 != 0 { 1.0 / 256.0 } else { -1.0 / 256.0 };
                *to = own + noise;
            }
            has
        } else {
            for to in &mut *to {
                self.seed = lot(self.seed);
                let own = self.seed.cast_signed() >> 20;
                *to = f32::from(i16::try_from(own).unwrap_or(0));
            }
            ones(blocks)
        };
        even_out(to, loud);
        made
    }
}

/// What so many bits are for each of two, of which the first has more.
fn parts(bits: i32, more: i32) -> (i32, i32) {
    let first = bits.wrapping_sub(more).wrapping_div(2).min(bits).max(0);
    (first, bits.wrapping_sub(first))
}

/// What one half has not used and the other gets.
fn extra(rest: i32, has_other: bool) -> i32 {
    if rest > 3 * BIT && has_other { rest.wrapping_sub(3 * BIT) } else { 0 }
}

/// Of how many steps an angle is.
fn steps(lines: i32, bits: i32, offset: i32, width: i32, is_pair: bool) -> u32 {
    /// 2 to the power of each eighth, of 16,384.
    const EIGHTHS: [u32; 8] = [16384, 17866, 19483, 21247, 23170, 25267, 27554, 30048];
    let free = lines.wrapping_mul(2).wrapping_sub(1).wrapping_sub(i32::from(is_pair && lines == 2));
    let own = bits.wrapping_add(free.wrapping_mul(offset)).checked_div(free).unwrap_or(0);
    let own = own.min(bits.wrapping_sub(width).wrapping_sub(4 * BIT)).min(8 * BIT);
    if own < BIT / 2 {
        return 1;
    }
    let part = usize::try_from(own & 7).ok().and_then(|at| EIGHTHS.get(at)).copied().unwrap_or(0);
    let own = part.wrapping_shr(14u32.wrapping_sub((own >> 3).cast_unsigned()));
    (own.wrapping_add(1) >> 1).wrapping_mul(2)
}

/// What each number of pulses costs in a band of blocks of this length, less 1/8 of a bit.
fn costs(band: usize, length: i32) -> &'static [u8] {
    let row = usize::try_from(length.wrapping_add(1)).ok().and_then(|at| COSTS_AT.get(at));
    let at = row.and_then(|own| own.get(band)).and_then(|own| usize::try_from(*own).ok());
    let own = at.and_then(|at| COSTS.get(at..)).and_then(|own| own.split_first());
    own.and_then(|(count, own)| own.get(..usize::from(*count))).unwrap_or_default()
}

/// The number of pulses that costs as near to this as can be.
fn nearest(costs: &[u8], bits: i32) -> usize {
    let bits = bits.wrapping_sub(1);
    let get = |own: usize| {
        let own = own.checked_sub(1).and_then(|at| costs.get(at));
        own.map_or(-1, |own| i32::from(*own))
    };
    // (Six steps are enough for all lists; and which of the same cost it is, depends on them.)
    let (mut low, mut high) = (0usize, costs.len());
    for _ in 0..6 {
        let middle = low.saturating_add(high).saturating_add(1) >> 1;
        // (The list's first place is how long it is.)
        let own = if middle == 0 { whole(costs.len()) } else { get(middle) };
        if own >= bits { high = middle } else { low = middle }
    }
    if bits.wrapping_sub(get(low)) <= get(high).wrapping_sub(bits) { low } else { high }
}

/// Makes lines as loud together as they are to be.
pub(crate) fn even_out(own: &mut [f32], loud: f32) {
    let all = own.iter().fold(1e-15f32, |all, own| all + own * own);
    let by = loud / all.sqrt();
    for own in own {
        *own *= by;
    }
}

/// One step of the Haar transform, of lines so far apart.
fn halve(own: &mut [f32], stride: usize) {
    /// The root of a half.
    const ROOT: f32 = std::f32::consts::FRAC_1_SQRT_2;
    for own in own.chunks_exact_mut(stride.wrapping_mul(2).max(1)) {
        let (one, two) = own.split_at_mut_checked(stride).unwrap_or_default();
        for (one, two) in one.iter_mut().zip(two) {
            (*one, *two) = (ROOT * *one + ROOT * *two, ROOT * *one - ROOT * *two);
        }
    }
}

/// Puts the lines of each block next to each other, or back among those of the others.
fn gather(own: &mut [f32], blocks: usize, is_ordered: bool, is_there: bool) {
    /// In which order blocks that were made of a long one come: by how often they change their sign.
    const ORDERS: [usize; 30] = [
        1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2,
        10, 5,
    ];
    let mut copy = [0.0f32; LINES];
    for (to, own) in copy.iter_mut().zip(&*own) {
        *to = *own;
    }
    let each = own.len().checked_div(blocks).unwrap_or(0);
    let orders = ORDERS.get(blocks.saturating_sub(2)..).unwrap_or_default();
    for block in 0..blocks {
        let place = if is_ordered { orders.get(block).copied().unwrap_or(0) } else { block };
        let place = place.wrapping_mul(each);
        for at in 0..each {
            let apart = at.wrapping_mul(blocks).wrapping_add(block);
            let near = place.wrapping_add(at);
            let (from, to) = if is_there { (apart, near) } else { (near, apart) };
            if let (Some(to), Some(own)) = (own.get_mut(to), copy.get(from)) {
                *to = *own;
            }
        }
    }
}

/// Spreads pulses over their block's lines, so that few of them do not sound like tones.
fn spread(own: &mut [f32], blocks: usize, pulses: usize, how: Spread) {
    let lines = own.len();
    let by = match how {
        Spread::Not => return,
        Spread::Little => 15,
        Spread::Some => 10,
        Spread::Much => 5usize,
    };
    if pulses.saturating_mul(2) >= lines {
        return;
    }
    let part = size(lines) / size(lines.saturating_add(by.saturating_mul(pulses)));
    let (sine, cosine) = (std::f32::consts::FRAC_PI_2 * 0.5 * part * part).sin_cos();
    let mut stride = 0usize;
    if lines >= blocks.saturating_mul(8) {
        // (About the root of a block's lines.)
        stride = 1;
        while stride
            .saturating_mul(stride.saturating_add(1))
            .saturating_mul(blocks)
            .saturating_add(blocks >> 2)
            < lines
        {
            stride = stride.saturating_add(1);
        }
    }
    let each = lines.checked_div(blocks).unwrap_or(0).max(1);
    for own in own.chunks_exact_mut(each) {
        if stride > 0 {
            turn(own, stride, sine, cosine);
        }
        turn(own, 1, cosine, sine);
    }
}

/// Turns each line with the one so far from it, first upwards and then back.
fn turn(own: &mut [f32], stride: usize, cosine: f32, sine: f32) {
    let count = own.len().saturating_sub(stride);
    let mut one = |at: usize| {
        let Some((low, high)) = own.split_at_mut_checked(at.saturating_add(stride)) else { return };
        if let (Some(low), Some(high)) = (low.get_mut(at), high.first_mut()) {
            (*low, *high) = (cosine * *low - sine * *high, cosine * *high + sine * *low);
        }
    };
    for at in 0..count {
        one(at);
    }
    for at in (0..count.saturating_sub(stride)).rev() {
        one(at);
    }
}

/// Makes of the middle and the side two channels, each as loud as the band.
fn merge(one: &mut [f32], two: &mut [f32], middle: f32) {
    /// Below this a channel is nothing.
    const LEAST: f32 = 6e-4;
    let (mut both, mut side) = (0.0f32, 0.0f32);
    for (one, two) in one.iter().zip(&*two) {
        both += two * one;
        side += two * two;
    }
    both *= middle;
    let all = middle * middle + side;
    let (left, right) = (all - 2.0 * both, all + 2.0 * both);
    if right < LEAST || left < LEAST {
        for (one, two) in one.iter().zip(two) {
            *two = *one;
        }
        return;
    }
    let (left, right) = (1.0 / left.sqrt(), 1.0 / right.sqrt());
    for (one, two) in one.iter_mut().zip(two) {
        let own = middle * *one;
        (*one, *two) = (left * (own - *two), right * (own + *two));
    }
}
