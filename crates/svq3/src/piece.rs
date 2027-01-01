//! The macroblocks of a picture, piece by piece.
#![expect(
    clippy::many_single_char_names,
    reason = "places across and down, and samples side by side"
)]

use crate::bits::Bits;
use crate::blocks::{HALF, Numbers, add, read, values};
use crate::frame::{Frame, across, down};
use crate::head::{Head, Kind, Setup};
use crate::moved::{Parts, View, block, put};
use crate::tables::{
    BLOCKS, COLOURS, FINE, FINE_BELOW, HALVES, OF_COLOUR, ORDER, PAIRS, PATTERNS, PLAIN, SCALES,
    WAYS,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// The way that counts for blocks made of something else, and one more, as `ways` has them.
const MEAN: u8 = 3;
/// How much is taken off the first numbers of blocks before they are numbers like others, in 2^20ths for each step of a sample.
const FIRSTS: i32 = 1538;

/// The order of the first numbers of a colour: of the first row alone, as [`Numbers`] are.
const ORDER_OF_FIRSTS: &[(u8, u8)] = &[(0, 0), (1, 0), (2, 0), (3, 0)];

/// What a picture is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Task<'a> {
    pub(crate) setup: &'a Setup,
    pub(crate) kind: Kind,
    pub(crate) past: Option<&'a Frame>,
    pub(crate) next: Option<&'a Frame>,
    /// How many pictures it is after the one before, and how many lie between both.
    pub(crate) apart: [i32; 2],
}

/// Macroblocks of a picture, and what those after them need to know of them.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    pub(crate) task: &'a Task<'a>,
    pub(crate) frame: &'a mut Frame,
    /// Which macroblocks are there.
    pub(crate) done: &'a mut [bool],
    /// Which blocks of 4 by 4 samples have a motion already, or are known to have none.
    pub(crate) known: &'a mut [bool],
    /// The motions in the picture after, as those of the frame.
    pub(crate) after: &'a mut [[i16; 2]],
    /// The ways of the lowest blocks of the row above, and of the last ones on the left, and one more each: 0 is none.
    pub(crate) above: &'a mut [u8],
    pub(crate) left: [u8; 4],
    pub(crate) scale: u8,
    pub(crate) has_scales: bool,
    /// Something was needed of a picture that is not there.
    pub(crate) lacks: bool,
    pub(crate) stop: &'a AtomicBool,
}

/// Which macroblocks beside one are there: of the same piece.
#[derive(Clone, Copy, Debug)]
struct Around {
    left: bool,
    above: bool,
}

/// The three median.
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

fn short(own: i32) -> Option<i16> {
    i16::try_from(own).ok()
}

fn signed(own: usize) -> i32 {
    i32::try_from(own).unwrap_or(i32::MAX)
}

impl Reader<'_> {
    /// Reads a piece from a macroblock on, and gives the one after its last; `None` if it did not end as it should.
    pub(crate) fn piece(
        &mut self,
        head: &Head,
        bits: &mut Bits<'_>,
        first: usize,
    ) -> Option<usize> {
        self.scale = head.scale;
        self.has_scales = head.has_scales;
        for at in first..self.done.len() {
            if bits.is_end() {
                return Some(at);
            }
            if *self.done.get(at)? {
                return None;
            }
            let across = self.frame.across;
            let (x, y) = (at.checked_rem(across)?, at.checked_div(across)?);
            if x == 0 && self.stop.load(Ordering::Relaxed) {
                return None;
            }
            let since = at.wrapping_sub(first);
            let around = Around { left: x > 0 && since > 0, above: since >= across };
            self.macroblock(bits, (x, y), around)?;
            if bits.is_over() {
                return None;
            }
            *self.done.get_mut(at)? = true;
        }
        Some(self.done.len())
    }

    /// Reads one macroblock and makes it. `None` if it cannot be.
    fn macroblock(
        &mut self,
        bits: &mut Bits<'_>,
        place: (usize, usize),
        around: Around,
    ) -> Option<()> {
        let own = bits.woven()?;
        let others = match self.task.kind {
            Kind::Alone => 0,
            Kind::Forward => 8,
            Kind::Between => 4,
        };
        if let Some(own) = own.checked_sub(others) {
            self.know(place);
            return match own {
                0 => self.small(bits, place, around),
                1..=24 => self.whole(bits, place, around, own.wrapping_sub(1)),
                _ => None,
            };
        }
        self.ways(place.0, [[MEAN; 4]; 4]);
        let corner = (place.0.wrapping_mul(4), place.1.wrapping_mul(4));
        if own == 0 && self.task.kind == Kind::Forward {
            self.know(place);
            self.of_other(false, corner, (4, 4), (Parts::Whole, [0; 2]), false);
            return Some(());
        }
        if own == 0 {
            self.between(corner)?;
        } else if self.task.kind == Kind::Between {
            self.one(bits, corner, [own & 1 > 0, own & 2 > 0])?;
        } else {
            self.parts(bits, corner, own)?;
        }
        self.know(place);
        let pattern = self.pattern(bits, true)?;
        let scale = *SCALES.get(usize::from(self.scale))?;
        for (number, (x, y)) in (0u32..).zip(BLOCKS) {
            if pattern.wrapping_shr(number.wrapping_shr(2)) & 1 > 0 {
                let mut own = [0; 16];
                read(bits, &PLAIN, (&ORDER, 0), scale, &mut own)?;
                let at = |corner: usize, own: u8| corner.wrapping_add(own.into()).wrapping_mul(4);
                let (to, step) = self.frame.at(0, at(corner.0, x), at(corner.1, y));
                add(&own, to, step);
            }
        }
        self.colours(bits, place, pattern.wrapping_shr(4))
    }

    /// Which blocks have numbers, and the scale of them, if it changes.
    fn pattern(&mut self, bits: &mut Bits<'_>, is_moved: bool) -> Option<u8> {
        let [alone, moved] = &PATTERNS;
        let own = usize::try_from(bits.woven()?).ok()?;
        let own = *if is_moved { moved } else { alone }.get(own)?;
        if own > 0 && self.has_scales && self.task.kind != Kind::Alone {
            self.other_scale(bits)?;
        }
        Some(own)
    }

    fn other_scale(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        let own = i32::from(self.scale).checked_add(bits.signed()?)?;
        self.scale = u8::try_from(own).ok().filter(|own| *own < 32)?;
        Some(())
    }

    /// Writes down the ways of a macroblock for those after it.
    fn ways(&mut self, x: usize, own: [[u8; 4]; 4]) {
        let [.., last] = own;
        for (to, own) in self.above.iter_mut().skip(x.wrapping_mul(4)).zip(last) {
            *to = own;
        }
        self.left = own.map(|[.., last]| last);
    }

    /// One whose blocks are each made of those beside it.
    fn small(&mut self, bits: &mut Bits<'_>, (x, y): (usize, usize), around: Around) -> Option<()> {
        let mut ways = [[0u8; 4]; 4];
        let mut above = [0u8; 4];
        if around.above {
            above = *self.above.get(x.wrapping_mul(4)..)?.first_chunk()?;
        }
        let left = if around.left { self.left } else { [0; 4] };
        for pair in BLOCKS.as_chunks::<2>().0 {
            let own = usize::try_from(bits.woven()?).ok()?;
            let (first, second) = *PAIRS.get(own)?;
            for ((x, y), own) in pair.iter().zip([first, second]) {
                let (x, y) = (usize::from(*x), usize::from(*y));
                let up = match y.checked_sub(1) {
                    Some(y) => *ways.get(y)?.get(x)?,
                    None => *above.get(x)?,
                };
                let beside = match x.checked_sub(1) {
                    Some(x) => *ways.get(y)?.get(x)?,
                    None => *left.get(y)?,
                };
                let all = WAYS.get(usize::from(up))?.get(usize::from(beside))?;
                let way = all.get(usize::from(own)).filter(|own| **own < 5)?;
                *ways.get_mut(y)?.get_mut(x)? = way.wrapping_add(1);
            }
        }
        self.ways(x, ways);
        let pattern = self.pattern(bits, false)?;
        let scale = *SCALES.get(usize::from(self.scale))?;
        for (number, (across, down)) in (0u32..).zip(BLOCKS) {
            let (across, down) = (usize::from(across), usize::from(down));
            let way = *ways.get(down)?.get(across)?;
            let at = (
                x.wrapping_mul(16).wrapping_add(across.wrapping_mul(4)),
                y.wrapping_mul(16).wrapping_add(down.wrapping_mul(4)),
            );
            let has = (across > 0 || around.left, down > 0 || around.above);
            self.guess(at, way, has)?;
            if pattern.wrapping_shr(number.wrapping_shr(2)) & 1 > 0 {
                let mut own = [0; 16];
                if self.scale < FINE_BELOW {
                    read(bits, &FINE, (HALVES.get(..8)?, 0), scale, &mut own)?;
                    read(bits, &FINE, (HALVES.get(8..)?, 0), scale, &mut own)?;
                } else {
                    read(bits, &PLAIN, (&ORDER, 0), scale, &mut own)?;
                }
                let (to, step) = self.frame.at(0, at.0, at.1);
                add(&own, to, step);
            }
        }
        self.guess_colours((x, y), around)?;
        self.colours(bits, (x, y), pattern.wrapping_shr(4))
    }

    /// Makes a block of brightness out of those beside it.
    fn guess(&mut self, (x, y): (usize, usize), way: u8, has: (bool, bool)) -> Option<()> {
        let view = self.frame.view(0)?;
        let left = if has.0 { Some(down::<4>(view, x.checked_sub(1)?, y)?) } else { None };
        let above = if has.1 { Some(*across::<4>(view, x, y.checked_sub(1)?)?) } else { None };
        let mean = |a: u8, b: u8| u8::midpoint(a, b);
        let own: [[u8; 4]; 4] = match (way, above, left) {
            (1, Some(above), _) => [above; 4],
            (2, _, Some(left)) => left.map(|own| [own; 4]),
            (4, Some([_, a, b, c]), Some([_, d, e, f])) => {
                let (a, b, c) = (mean(a, d), mean(b, e), mean(c, f));
                [[a, b, c, c], [b, c, c, c], [c; 4], [c; 4]]
            }
            (5, Some([e, f, g, h]), Some([c, b, a, z])) => {
                let corner = *view.data.get(
                    y.checked_sub(1)?.wrapping_mul(view.width).wrapping_add(x.checked_sub(1)?),
                )?;
                let three = |a: u8, b: u8, c: u8| {
                    let sum = u16::from(a).wrapping_add(u16::from(b).wrapping_mul(2));
                    let sum = sum.wrapping_add(c.into()).wrapping_add(2);
                    u8::try_from(sum.wrapping_shr(2)).unwrap_or(0)
                };
                let (p, q, r) = (three(z, a, b), three(a, b, c), three(b, c, corner));
                let (s, t) = (three(c, corner, e), three(corner, e, f));
                let (u, v) = (three(e, f, g), three(f, g, h));
                [[s, t, u, v], [r, s, t, u], [q, r, s, t], [p, q, r, s]]
            }
            (3, _, _) => [[mean_of(above.as_ref(), left.as_ref()); 4]; 4],
            _ => return None,
        };
        self.fill((0, x, y), &own);
        Some(())
    }

    fn fill<const N: usize>(&mut self, (plane, x, y): (usize, usize, usize), own: &[[u8; N]]) {
        let (to, step) = self.frame.at(plane, x, y);
        let rows = to.chunks_mut(step.max(1)).filter_map(|row| row.first_chunk_mut::<N>());
        for (to, own) in rows.zip(own) {
            *to = *own;
        }
    }

    /// One that is made as a whole of what is beside it.
    fn whole(
        &mut self,
        bits: &mut Bits<'_>,
        (x, y): (usize, usize),
        around: Around,
        own: u32,
    ) -> Option<()> {
        self.ways(x, [[MEAN; 4]; 4]);
        let corner = (x.wrapping_mul(16), y.wrapping_mul(16));
        let view = self.frame.view(0)?;
        let left = if around.left {
            Some(down::<16>(view, corner.0.checked_sub(1)?, corner.1)?)
        } else {
            None
        };
        let above = if around.above {
            Some(*across::<16>(view, corner.0, corner.1.checked_sub(1)?)?)
        } else {
            None
        };
        let guess = match (own & 3, above, left) {
            (0, _, _) => [[mean_of(above.as_ref(), left.as_ref()); 16]; 16],
            (1, Some(above), _) => [above; 16],
            (2, _, Some(left)) => left.map(|own| [own; 16]),
            (3, Some(above), Some(left)) => {
                let (x, y) = (corner.0.checked_sub(1)?, corner.1.checked_sub(1)?);
                let first = *view.data.get(y.wrapping_mul(view.width).wrapping_add(x))?;
                slope(first, &above, &left)
            }
            _ => return None,
        };
        self.fill((0, corner.0, corner.1), &guess);
        self.other_scale(bits)?;
        let scale = *SCALES.get(usize::from(self.scale))?;
        let mut firsts = [0; 16];
        read(bits, &PLAIN, (&ORDER, 0), 1, &mut firsts)?;
        let has_more = own >= 12;
        for (firsts, down) in values(&firsts).into_iter().zip(0usize..) {
            for (first, across) in firsts.into_iter().zip(0usize..) {
                let mut numbers: Numbers = [0; 16];
                if has_more {
                    read(bits, &PLAIN, (&ORDER, 1), scale, &mut numbers)?;
                }
                let first = first.wrapping_mul(scale).wrapping_add(HALF).wrapping_shr(20);
                let [to, ..] = &mut numbers;
                *to = first.wrapping_mul(FIRSTS);
                let at = |corner: usize, own: usize| corner.wrapping_add(own.wrapping_mul(4));
                let (to, step) = self.frame.at(0, at(corner.0, across), at(corner.1, down));
                add(&numbers, to, step);
            }
        }
        self.guess_colours((x, y), around)?;
        let colours = u8::try_from(own.wrapping_shr(2).wrapping_rem(3)).ok()?;
        self.colours(bits, (x, y), colours)
    }

    /// Makes both colours out of what is beside them, each quarter for itself.
    fn guess_colours(&mut self, (x, y): (usize, usize), around: Around) -> Option<()> {
        let (x, y) = (x.wrapping_mul(8), y.wrapping_mul(8));
        for plane in [1, 2] {
            let view = self.frame.view(plane)?;
            let halves = |own: [u8; 8]| -> [Option<[u8; 4]>; 2] {
                let [a, b, c, d, e, f, g, h] = own;
                [Some([a, b, c, d]), Some([e, f, g, h])]
            };
            let left = if around.left {
                halves(down::<8>(view, x.checked_sub(1)?, y)?)
            } else {
                [None; 2]
            };
            let above = if around.above {
                halves(*across::<8>(view, x, y.checked_sub(1)?)?)
            } else {
                [None; 2]
            };
            let ([a, b], [c, d]) = (above, left);
            // (Those beside only one of both are made of that alone.)
            let (second, third) = match (b, c, d) {
                (Some(_), Some(_), _) => ([b, None], [None, d]),
                _ => ([b, c], [a, d]),
            };
            let mean = |[a, b]: [Option<[u8; 4]>; 2]| mean_of(a.as_ref(), b.as_ref());
            let (p, q) = (mean([a, c]), mean(second));
            let (r, s) = (mean(third), mean([b, d]));
            let row = |a: u8, b: u8| [a, a, a, a, b, b, b, b];
            let (upper, lower) = (row(p, q), row(r, s));
            let own = [upper, upper, upper, upper, lower, lower, lower, lower];
            self.fill((plane, x, y), &own);
        }
        Some(())
    }

    /// Reads the numbers of both colours: none, the first of each block, or all.
    fn colours(&mut self, bits: &mut Bits<'_>, (x, y): (usize, usize), has: u8) -> Option<()> {
        if has == 0 {
            return Some(());
        }
        let scale = *OF_COLOUR.get(usize::from(self.scale))?;
        let scale = *SCALES.get(usize::from(scale))?;
        let mut firsts = [[0; 4]; 2];
        for to in &mut firsts {
            let mut own: Numbers = [0; 16];
            read(bits, &COLOURS, (ORDER_OF_FIRSTS, 0), 1, &mut own)?;
            let [a, b, c, d, ..] = own;
            let (sum, less) = (a.wrapping_add(b), a.wrapping_sub(b));
            let (other, lesser) = (c.wrapping_add(d), c.wrapping_sub(d));
            *to = [
                sum.wrapping_add(other),
                less.wrapping_add(lesser),
                sum.wrapping_sub(other),
                less.wrapping_sub(lesser),
            ];
        }
        for (firsts, plane) in firsts.into_iter().zip([1, 2]) {
            for (first, (right, below)) in firsts.into_iter().zip([(0, 0), (4, 0), (0, 4), (4, 4)])
            {
                let mut own: Numbers = [0; 16];
                if has == 2 {
                    read(bits, &PLAIN, (&ORDER, 1), scale, &mut own)?;
                }
                let [to, ..] = &mut own;
                *to = first.wrapping_mul(scale).wrapping_div(2);
                let at = |own: usize, more: usize| own.wrapping_mul(8).wrapping_add(more);
                let (to, step) = self.frame.at(plane, at(x, right), at(y, below));
                add(&own, to, step);
            }
        }
        Some(())
    }

    /// Says that the motions of a macroblock are known, or that it has none.
    fn know(&mut self, (x, y): (usize, usize)) {
        self.know_part((x.wrapping_mul(4), y.wrapping_mul(4)), (4, 4));
    }

    fn know_part(&mut self, (x, y): (usize, usize), (wide, high): (usize, usize)) {
        let row = self.frame.across.saturating_mul(4);
        let at = y.saturating_mul(row).saturating_add(x);
        let rows = self.known.get_mut(at..).unwrap_or_default().chunks_mut(row.max(1));
        for to in rows.take(high).flat_map(|row| row.iter_mut().take(wide)) {
            *to = true;
        }
    }

    /// Writes down a motion, in sixths of samples, for so many blocks of 4 by 4.
    fn keep(
        &mut self,
        is_after: bool,
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
        own: [i16; 2],
    ) {
        let row = self.frame.across.saturating_mul(4);
        let at = y.saturating_mul(row).saturating_add(x);
        let all = if is_after { &mut *self.after } else { &mut self.frame.motions };
        let rows = all.get_mut(at..).unwrap_or_default().chunks_mut(row.max(1));
        for to in rows.take(high).flat_map(|row| row.iter_mut().take(wide)) {
            *to = own;
        }
    }

    /// Foretells the motion of a part of a macroblock, in sixths, from those on its left, above, and above on the right; or if that is not known, above on the left.
    fn foretold(
        &self,
        is_after: bool,
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
    ) -> [i32; 2] {
        let row = self.frame.across.saturating_mul(4);
        let all = if is_after { &*self.after } else { &self.frame.motions };
        let at = |x: Option<usize>, y: Option<usize>| -> Option<[i32; 2]> {
            let x = x.filter(|x| *x < row)?;
            let at = y?.saturating_mul(row).saturating_add(x);
            self.known.get(at).filter(|own| **own)?;
            Some(all.get(at)?.map(i32::from))
        };
        let (before, up) = (x.checked_sub(1), y.checked_sub(1));
        let (a, b) = (at(before, Some(y)), at(Some(x), up));
        let c = at(x.checked_add(wide), up).or_else(|| at(before, up));
        let own = if let (Some(a), None, None) = (a, b, c) {
            a
        } else {
            let of = Option::unwrap_or_default;
            let ([ax, ay], [bx, by], [cx, cy]) = (of(a), of(b), of(c));
            [median(ax, bx, cx), median(ay, by, cy)]
        };
        // (Not so far that it would leave the picture: 24 sixths are a block.)
        let within = |own: i32, at: usize, long: usize, all: usize| {
            let least = signed(at).wrapping_mul(-24);
            let most = signed(all.wrapping_mul(4).wrapping_sub(long).wrapping_sub(at));
            own.min(most.wrapping_mul(24)).max(least)
        };
        let [right, below] = own;
        [within(right, x, wide, self.frame.across), within(below, y, high, self.frame.down)]
    }

    /// Reads how finely the motions of a macroblock are told.
    fn fineness(&self, bits: &mut Bits<'_>) -> Parts {
        let Setup { halves, thirds, .. } = *self.task.setup;
        if thirds && bits.flag() != halves {
            Parts::Thirds
        } else if halves && bits.flag() != thirds {
            Parts::Halves
        } else {
            Parts::Whole
        }
    }

    /// Reads the motion of a part, and writes it down.
    fn motion(
        &mut self,
        bits: &mut Bits<'_>,
        (is_after, parts): (bool, Parts),
        at: (usize, usize),
        size: (usize, usize),
    ) -> Option<[i32; 2]> {
        let [x, y] = self.foretold(is_after, at, size);
        // (Down before across.)
        let below = parts.nearest(y).checked_add(bits.signed()?)?;
        let right = parts.nearest(x).checked_add(bits.signed()?)?;
        let sixths = |own: i32| own.checked_mul(parts.sixths()).and_then(short);
        self.keep(is_after, at, size, [sixths(right)?, sixths(below)?]);
        Some([right, below])
    }

    /// One whose parts have a motion each in the picture before.
    fn parts(&mut self, bits: &mut Bits<'_>, (x, y): (usize, usize), own: u32) -> Option<()> {
        let fineness = self.fineness(bits);
        let (wide, high) = match own {
            1 => (4, 4),
            2 => (2, 4),
            3 => (4, 2),
            4 => (2, 2),
            5 => (1, 2),
            6 => (2, 1),
            _ => (1usize, 1usize),
        };
        for below in (0..4usize).step_by(high.max(1)) {
            for right in (0..4usize).step_by(wide.max(1)) {
                let at = (x.wrapping_add(right), y.wrapping_add(below));
                let motion = self.motion(bits, (false, fineness), at, (wide, high))?;
                self.know_part(at, (wide, high));
                self.of_other(false, at, (wide, high), (fineness, motion), false);
            }
        }
        Some(())
    }

    /// One between two others, of the one before, the one after, or both, with motions of its own.
    fn one(&mut self, bits: &mut Bits<'_>, at: (usize, usize), of: [bool; 2]) -> Option<()> {
        let fineness = self.fineness(bits);
        let [before, _] = of;
        for (is_there, is_after) in of.into_iter().zip([false, true]) {
            if is_there {
                let motion = self.motion(bits, (is_after, fineness), at, (4, 4))?;
                let is_mean = is_after && before;
                self.of_other(is_after, at, (4, 4), (fineness, motion), is_mean);
            }
        }
        Some(())
    }

    /// One between two others, of both, by the motion that the one after has there.
    fn between(&mut self, (x, y): (usize, usize)) -> Option<()> {
        let [since, all] = self.task.apart;
        // (Its part of it in twelfths, where what is less than one falls away; and the nearest half of that. Measured: see the README.)
        let part = |own: i16, many: i32| {
            let own = i32::from(own).wrapping_mul(2).wrapping_mul(many).checked_div(all)?;
            Some(own.wrapping_add(3).div_euclid(6))
        };
        let row = self.frame.across.saturating_mul(4);
        let mut motions = [[0i16; 2]; 16];
        if let Some(next) = self.task.next {
            let rows = next.motions.get(y.saturating_mul(row)..).unwrap_or_default();
            let rows = rows.chunks(row.max(1)).filter_map(|own| own.get(x..)?.first_chunk::<4>());
            for (to, own) in motions.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
                *to = *own;
            }
        }
        let [first, ..] = motions;
        // (All at once, if they are the same.)
        let is_one = motions.iter().all(|own| *own == first);
        let (size, many) = if is_one { (4, 1) } else { (1, 16) };
        for (number, motion) in (0..many).zip(motions) {
            let at = (x.wrapping_add(number & 3), y.wrapping_add(number.wrapping_shr(2)));
            let [right, below] = motion;
            for (is_after, many) in [(false, since), (true, since.wrapping_sub(all))] {
                let own = [part(right, many)?, part(below, many)?];
                let [a, b] = own.map(|own| short(own.wrapping_mul(3)));
                self.keep(is_after, at, (size, size), [a?, b?]);
                self.of_other(is_after, at, (size, size), (Parts::Halves, own), is_after);
            }
        }
        Some(())
    }

    /// Makes so many blocks of 4 by 4 out of another picture, in all planes; `is_mean`: the mean of that and of what is there.
    fn of_other(
        &mut self,
        is_after: bool,
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
        (parts, motion): (Parts, [i32; 2]),
        is_mean: bool,
    ) {
        let Some(from) = (if is_after { self.task.next } else { self.task.past }) else {
            self.lacks = true;
            return;
        };
        for (plane, size) in [(0, 4usize), (1, 2), (2, 2)] {
            let motion = if plane == 0 { motion } else { parts.of_colour(motion) };
            let Some(view) = from.view(plane) else { return };
            let to = (plane, x.wrapping_mul(size), y.wrapping_mul(size));
            let (high, how) = (high.wrapping_mul(size), (parts, motion, is_mean));
            match wide.wrapping_mul(size) {
                16 => take::<16>(self.frame, view, to, high, how),
                8 => take::<8>(self.frame, view, to, high, how),
                4 => take::<4>(self.frame, view, to, high, how),
                _ => take::<2>(self.frame, view, to, high, how),
            }
        }
    }
}

/// Makes a block of so many rows of `N` samples out of another picture.
fn take<const N: usize>(
    frame: &mut Frame,
    from: View<'_>,
    (plane, x, y): (usize, usize, usize),
    high: usize,
    (parts, [right, below], is_mean): (Parts, [i32; 2], bool),
) {
    let ((across, part_x), (down, part_y)) = (parts.split(right), parts.split(below));
    let at = (signed(x).saturating_add(across), signed(y).saturating_add(down));
    if let Some(own) = block::<N>(from, at, high, (parts, part_x, part_y)) {
        put(&own, high, is_mean, frame.at(plane, x, y));
    }
}

/// The mean of the samples there are; without any, the middle of all values.
fn mean_of<const N: usize>(above: Option<&[u8; N]>, left: Option<&[u8; N]>) -> u8 {
    let mut many = 0u32;
    let mut sum = 0u32;
    for own in [above, left].into_iter().flatten().flatten() {
        many = many.wrapping_add(1);
        sum = sum.wrapping_add((*own).into());
    }
    let mean = sum.wrapping_add(many.wrapping_shr(1)).checked_div(many);
    mean.and_then(|own| u8::try_from(own).ok()).unwrap_or(128)
}

/// Samples that rise or fall evenly, as those beside them do; `corner` is the one above on the left.
fn slope(corner: u8, above: &[u8; 16], left: &[u8; 16]) -> [[u8; 16]; 16] {
    let steep = |own: &[u8; 16]| {
        let [lower @ .., _, _, _, _, _, _, _, _, _] = own;
        let [_, _, _, _, _, _, _, _, upper @ ..] = own;
        let lower: &[u8; 7] = lower;
        let before = lower.iter().rev().chain([&corner]);
        let mut sum = 0i32;
        for ((after, before), weight) in upper.iter().zip(before).zip(1i32..) {
            let less = i32::from(*after).wrapping_sub((*before).into());
            sum = sum.wrapping_add(less.wrapping_mul(weight));
        }
        sum.wrapping_div(4).wrapping_mul(5).wrapping_div(16)
    };
    // (That of the left side is across, and that of the upper side is down: so the format is.)
    let (right, below) = (steep(left), steep(above));
    let ([.., a], [.., b]) = (above, left);
    let last = i32::from(*a).wrapping_add((*b).into()).wrapping_mul(16);
    let mut to = [[0; 16]; 16];
    for (row, y) in to.iter_mut().zip(-7i32..) {
        for (to, x) in row.iter_mut().zip(-7i32..) {
            let own = last.wrapping_add(right.wrapping_mul(x)).wrapping_add(below.wrapping_mul(y));
            let own = own.wrapping_add(16).wrapping_shr(5);
            *to = u8::try_from(own.clamp(0, 255)).unwrap_or(0);
        }
    }
    to
}
