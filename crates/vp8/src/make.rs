//! Makes the samples of a frame, a row of squares after the other: what each is guessed from, what is left, and the filter of edges.

use crate::bools::Bools;
use crate::frame::{Frame, Planes, side};
use crate::header::{Header, KEPT, Set};
use crate::inter::View;
use crate::intra::{
    ABOVE, BEFORE, COLOUR_LINES, LIGHT_LINES, LINE, START, add, guess, guess_small, held,
};
use crate::left::{Edge, Left, Reach, Steps, samples, steps};
use crate::smooth::{self, Strength, strength};
use crate::squares::{How, Square, Squares, Vector};
use crate::{Error, at, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// All that a frame is made of.
pub(crate) struct Whole<'a> {
    pub(crate) head: &'a Header,
    pub(crate) set: &'a Set,
    pub(crate) squares: &'a Squares,
    /// What follows the first part of its data.
    pub(crate) data: &'a [u8],
    pub(crate) frames: [Option<&'a Frame>; KEPT],
    pub(crate) stop: &'a AtomicBool,
}

/// The most parts that the numbers are in: each has every so-manieth row.
const PARTS: usize = 8;

/// The parts, and whether all are there (9.5).
fn parts(mut data: &[u8], count: usize) -> ([Bools<'_>; PARTS], bool) {
    let mut all = [(); PARTS].map(|()| Bools::new(&[]));
    let long = count.saturating_sub(1).saturating_mul(3);
    let Some((sizes, rest)) = data.split_at_checked(long) else { return (all, false) };
    data = rest;
    let mut is_whole = true;
    let mut sizes = sizes.as_chunks::<3>().0.iter();
    for own in all.iter_mut().take(count) {
        let long = sizes
            .next()
            .map_or(data.len(), |[a, b, c]| crate::size(u32::from_le_bytes([*a, *b, *c, 0])));
        let (part, rest) = data.split_at_checked(long).unwrap_or_else(|| {
            is_whole = false;
            (data, &[])
        });
        (*own, data) = (Bools::new(part), rest);
    }
    (all, is_whole)
}

/// A square of each plane while it is made: the line above it, and in each line the samples before it.
struct Bench {
    light: [[u8; LINE]; LIGHT_LINES],
    colours: [[[u8; LINE]; COLOUR_LINES]; 2],
}

impl Bench {
    fn planes(&mut self) -> [&mut [[u8; LINE]]; 3] {
        let [first, second] = &mut self.colours;
        [&mut self.light, first, second]
    }
}

/// The last lines of the squares above, as they were before they were smoothed.
struct Tops {
    lines: [Vec<u8>; 3],
    /// What there was of them above and to the left of the next square.
    corners: [u8; 3],
}

impl Tops {
    fn new(wide: usize) -> Result<Self, Error> {
        let one = |plane: usize| many(wide.saturating_mul(side(plane)).saturating_add(LINE), ABOVE);
        Ok(Self { lines: [one(0)?, one(1)?, one(2)?], corners: [ABOVE; 3] })
    }

    /// Before the first square of a row.
    fn begin(&mut self, y: usize) {
        self.corners = [if y > 0 { BEFORE } else { ABOVE }; 3];
    }

    /// What is above a square, for it.
    fn give(&self, x: usize, bench: &mut Bench) {
        for (plane, lines) in (0..3).zip(bench.planes()) {
            let own = self.lines.get(plane).map(Vec::as_slice).unwrap_or_default();
            let own = own.get(x.wrapping_mul(side(plane))..).and_then(<[u8]>::first_chunk::<LINE>);
            if let (Some(line), Some(own)) = (lines.first_mut(), own) {
                *line = *own;
                line[START - 1] = at(&self.corners, plane);
            }
        }
    }

    /// Takes the last line of a square that is made. `is_last` in its row: what is after it there is as its last sample.
    fn take(&mut self, x: usize, bench: &mut Bench, is_last: bool) {
        let planes = bench.planes().into_iter().zip(&mut self.lines).zip(&mut self.corners);
        for (plane, ((lines, own), corner)) in (0..3).zip(planes) {
            let side = side(plane);
            let Some(last) = lines.last() else { continue };
            let from = x.wrapping_mul(side).wrapping_add(START);
            let Some(own) = own.get_mut(from..).and_then(|own| own.get_mut(..side.wrapping_add(4)))
            else {
                continue;
            };
            *corner = at(own, side.wrapping_sub(1));
            for (to, own) in own.iter_mut().zip(last.iter().skip(START)).take(side) {
                *to = *own;
            }
            if is_last {
                let end = at(own, side.wrapping_sub(1));
                for to in own.iter_mut().skip(side) {
                    *to = end;
                }
            }
        }
    }
}

/// Makes a frame; whether all of its data was there.
pub(crate) fn make(planes: &mut Planes, whole: &Whole<'_>) -> Result<bool, Error> {
    let head = whole.head;
    let (wide, high) = head.squares();
    let (mut parts, mut is_whole) = parts(whole.data, head.parts);
    let steps = steps(head);
    let mut tops = Tops::new(wide)?;
    let mut edges = many(wide, Edge::default())?;
    let mut strengths = many(wide, Strength::default())?;
    let mut left = Left::default();
    let mut bench = Bench {
        light: [[BEFORE; LINE]; LIGHT_LINES],
        colours: [[[BEFORE; LINE]; COLOUR_LINES]; 2],
    };
    for (y, row) in (0..high).zip(whole.squares.all.chunks(wide.max(1))) {
        if whole.stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let Some(bits) = parts.get_mut(y & head.parts.wrapping_sub(1)) else { return Ok(false) };
        let mut before = Edge::default();
        tops.begin(y);
        for line in bench.planes().into_iter().flatten() {
            line[START - 1] = BEFORE;
        }
        for (x, own) in (0..wide).zip(row) {
            let Some(above) = edges.get_mut(x) else { continue };
            let has_means = !matches!(own.how, How::Small | How::Split);
            let mut any = false;
            if own.is_empty || bits.is_over() {
                Left::none(has_means, [above, &mut before]);
            } else {
                let steps: Steps = at(&steps, own.part.into());
                let edges = [above, &mut before];
                any = left.read(bits, &whole.set.chances, &steps, has_means, edges);
                if bits.is_over() {
                    // (What was read last was made of nothing.)
                    (any, is_whole) = (false, false);
                }
            }
            tops.give(x, &mut bench);
            let there = any.then_some(&left);
            if own.which == 0 {
                guessed(own, &mut bench, (x > 0, y > 0), there);
            } else {
                taken(own, &mut bench, (x, y), whole);
                if let Some(left) = there {
                    more(left, &mut bench, true);
                }
            }
            tops.take(x, &mut bench, x.wrapping_add(1) == wide);
            put(planes, (x, y), &mut bench);
            if let Some(to) = strengths.get_mut(x) {
                *to = strength(head, own, any);
            }
        }
        smooth::row(planes, y, &strengths, head.simple);
    }
    Ok(is_whole && whole.squares.is_whole)
}

/// Puts a square that is made in its place, and its last column where the next one looks for it.
fn put(planes: &mut Planes, (x, y): (usize, usize), bench: &mut Bench) {
    fn lines<const N: usize>(to: &mut [u8], stride: usize, lines: &mut [[u8; LINE]]) {
        let end = START.wrapping_add(N).wrapping_sub(1);
        for (to, line) in to.chunks_mut(stride.max(1)).zip(lines.iter_mut().skip(1)) {
            let own = line.get(START..).and_then(<[u8]>::first_chunk::<N>);
            if let (Some(to), Some(own)) = (to.first_chunk_mut::<N>(), own) {
                *to = *own;
            }
            line[START - 1] = at(line, end);
        }
    }
    let strides = [planes.stride(0), planes.stride(1), planes.stride(2)];
    for (plane, own) in (0..3).zip(bench.planes()) {
        let (side, stride) = (side(plane), at(&strides, plane));
        let from = y.wrapping_mul(side).wrapping_mul(stride).wrapping_add(x.wrapping_mul(side));
        let Some(to) = planes.all.get_mut(plane).and_then(|own| own.get_mut(from..)) else {
            continue;
        };
        if plane == 0 { lines::<16>(to, stride, own) } else { lines::<8>(to, stride, own) }
    }
}

/// Adds what is left of a square: of its colours, and of its light if that is all guessed.
fn more(left: &Left, bench: &mut Bench, is_light: bool) {
    let (light, colours) = left.blocks.split_at(16);
    let (light_reach, colour_reach) = left.reach.split_at(16);
    if is_light {
        plane::<16>(&mut bench.light, light, light_reach);
    }
    let planes = colours.chunks(4).zip(colour_reach.chunks(4)).zip(&mut bench.colours);
    for ((own, reach), lines) in planes {
        plane::<8>(lines, own, reach);
    }
}

/// Adds the blocks of a square of `N` by `N` samples, that are first put beside each other: so a whole line is added at once.
fn plane<const N: usize>(lines: &mut [[u8; LINE]], blocks: &[[i16; 16]], reach: &[Reach]) {
    if reach.iter().all(|own| *own == Reach::None) {
        return;
    }
    let mut all = [[0i16; N]; N];
    let wide = N / 4;
    let rows = blocks.chunks(wide.max(1)).zip(reach.chunks(wide.max(1)));
    for (rows, (blocks, reach)) in all.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
        for (at, (own, reach)) in (0..wide).zip(blocks.iter().zip(reach)) {
            if *reach == Reach::None {
                continue;
            }
            for (row, own) in rows.iter_mut().zip(samples(own, *reach)) {
                if let Some(to) = row.as_chunks_mut::<4>().0.get_mut(at) {
                    *to = own;
                }
            }
        }
    }
    for (line, more) in lines.iter_mut().skip(1).zip(&all) {
        let Some(own) = line.get_mut(START..).and_then(<[u8]>::first_chunk_mut::<N>) else {
            return;
        };
        for (own, more) in own.iter_mut().zip(more) {
            *own = held(i16::from(*own).saturating_add(*more));
        }
    }
}

/// A square that is guessed from those around it. `is_there` says whether there are some to the left, and above.
fn guessed(own: &Square, bench: &mut Bench, is_there: (bool, bool), left: Option<&Left>) {
    let there = (is_there.1, is_there.0);
    for lines in &mut bench.colours {
        guess::<8>(lines, own.colour, there);
    }
    if own.how != How::Small {
        guess::<16>(&mut bench.light, own.light, there);
        if let Some(left) = left {
            more(left, bench, true);
        }
        return;
    }
    // What is above and to the right of the last column is for all four rows that of the first.
    let mut right = [0u8; 4];
    for (to, own) in right.iter_mut().zip(bench.light[0].iter().skip(START + 16)) {
        *to = *own;
    }
    for line in [4usize, 8, 12] {
        let line = bench.light.get_mut(line).into_iter().flatten().skip(START + 16);
        for (to, own) in line.zip(right) {
            *to = own;
        }
    }
    for (i, &small) in (0..16usize).zip(&own.small) {
        let (col, row) = ((i & 3).wrapping_mul(4), (i / 4).wrapping_mul(4));
        guess_small(&mut bench.light, (col, row), small);
        let Some(left) = left else { continue };
        let reach = at(&left.reach, i);
        if let (true, Some(block)) = (reach != Reach::None, left.blocks.get(i))
            && let Some(lines) = bench.light.get_mut(row.wrapping_add(1)..)
        {
            add(lines, col, &samples(block, reach));
        }
    }
    if let Some(left) = left {
        more(left, bench, false);
    }
}

/// A square that is taken from another frame.
fn taken(own: &Square, bench: &mut Bench, (x, y): (usize, usize), whole: &Whole<'_>) {
    let frame = usize::from(own.which).checked_sub(1).and_then(|own| at(&whole.frames, own));
    let Some(frame) = frame else {
        // (It is as if it were grey.)
        for line in bench.planes().into_iter().flat_map(|lines| lines.iter_mut().skip(1)) {
            line.fill(crate::frame::MIDDLE);
        }
        return;
    };
    let planes = &frame.planes;
    let view = |plane: usize| {
        let wide = planes.stride(plane);
        View {
            samples: planes.all.get(plane).map(Vec::as_slice).unwrap_or_default(),
            wide,
            high: planes.squares.1.wrapping_mul(side(plane)),
        }
    };
    let is_soft = whole.head.version > 0;
    let whole_only = if whole.head.version == 3 { !7 } else { !0 };
    let (view, colours) = (view(0), [view(1), view(2)]);
    let (left, up) = (x.wrapping_mul(16), y.wrapping_mul(16));
    let wide = |own: Vector| (i32::from(own.x), i32::from(own.y));
    if own.how != How::Split {
        let by = wide(own.vectors[0]);
        view.take::<16>((left, up), by, is_soft, bench.light.get_mut(1..).unwrap_or_default(), 0);
        // (Half of it, and half an eighth further from nothing.)
        let half = |own: i32| (own.wrapping_add(if own < 0 { -1 } else { 1 }) / 2) & whole_only;
        for (view, lines) in colours.iter().zip(&mut bench.colours) {
            let lines = lines.get_mut(1..).unwrap_or_default();
            view.take::<8>((left / 2, up / 2), (half(by.0), half(by.1)), is_soft, lines, 0);
        }
        return;
    }
    for quarter in 0..4usize {
        let (col, row) = ((quarter & 1).wrapping_mul(8), (quarter / 2).wrapping_mul(8));
        let first = row.wrapping_add(col / 4);
        let all = [0usize, 1, 4, 5].map(|by| at(&own.vectors, first.wrapping_add(by)));
        let place = (left.wrapping_add(col), up.wrapping_add(row));
        if all.iter().all(|own| *own == all[0]) {
            let lines = bench.light.get_mut(row.wrapping_add(1)..).unwrap_or_default();
            view.take::<8>(place, wide(all[0]), is_soft, lines, col);
        } else {
            for (own, (dx, dy)) in all.iter().zip([(0usize, 0usize), (4, 0), (0, 4), (4, 4)]) {
                let place = (place.0.wrapping_add(dx), place.1.wrapping_add(dy));
                let row = row.wrapping_add(dy).wrapping_add(1);
                let lines = bench.light.get_mut(row..).unwrap_or_default();
                view.take::<4>(place, wide(*own), is_soft, lines, col.wrapping_add(dx));
            }
        }
        // (An eighth of the four together, and half more, away from nothing.)
        let mean = |one: fn(&Vector) -> i16| {
            let sum = all.iter().fold(0i32, |sum, own| sum.wrapping_add(one(own).into()));
            (sum.wrapping_add(if sum < 0 { -4 } else { 4 }) / 8) & whole_only
        };
        let by = (mean(|own| own.x), mean(|own| own.y));
        for (view, lines) in colours.iter().zip(&mut bench.colours) {
            let lines = lines.get_mut((row / 2).wrapping_add(1)..).unwrap_or_default();
            view.take::<4>((place.0 / 2, place.1 / 2), by, is_soft, lines, col / 2);
        }
    }
}
