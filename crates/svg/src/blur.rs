//! Blurring, and other work on whole lines of pixels: rows or columns, some of them side by side.

use crate::Error;
use crate::effects::{Pixel, whole};

/// How many lines are worked on side by side: a processor does as much to several numbers as to one.
const BESIDE: usize = 8;
/// Pixels in one place of lines side by side, 0 to 255 each of their four.
pub(crate) type Wide = [f32; 4 * BESIDE];
/// Clear ones.
pub(crate) const NOTHING: Wide = [0.0; 4 * BESIDE];

/// The widest box: beyond any picture.
const MAX_BOX: usize = 1 << 24;
/// The least deviation a blur has on a smaller copy, in that copy's pixels: what is then drawn between two
/// of them is nowhere half a level from where it should be.
const LEAST_DEVIATION: f64 = 5.0;
/// The most pixels one of a smaller copy stands for, each way.
const MAX_SMALLER: u16 = 1 << 12;

/// The nearest level.
pub(crate) fn level(v: f32) -> u8 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is past either end, or no number, for the nearest there is"
    )]
    let level = (v + 0.5) as u8;
    level
}

fn single(v: f64) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a share or a width, of which no level shows the last bits"
    )]
    let single = v as f32;
    single
}

fn real(v: usize) -> f64 {
    u32::try_from(v).map_or(f64::from(u32::MAX), f64::from)
}

fn zeroed<T: Copy>(len: usize, zero: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, zero);
    Ok(v)
}

/// Does `run` to every row of `pixels`, or to every column, as a line of its own; it has a second line
/// to use, with room for three. Lines with nothing in them stay so.
pub(crate) fn lines<P: Copy>(
    pixels: &mut [P],
    width: usize,
    across: bool,
    open: impl Fn(P) -> [f32; 4],
    close: impl Fn([f32; 4]) -> P,
    mut run: impl FnMut(&mut Vec<Wide>, &mut Vec<Wide>),
) -> Result<(), Error> {
    let width = width.max(1);
    let height = pixels.len().checked_div(width).unwrap_or(0);
    let (len, count) = if across { (width, height) } else { (height, width) };
    let mut line = zeroed(len, NOTHING)?;
    let mut spare: Vec<Wide> = Vec::new();
    spare.try_reserve_exact(len.saturating_mul(3)).map_err(|_e| Error::OutOfMemory)?;
    for first in (0..count).step_by(BESIDE) {
        line.clear();
        line.resize(len, NOTHING);
        let mut any = false;
        let mut take = |slot: &mut [f32; 4], pixel: P| {
            *slot = open(pixel);
            any |= slot.iter().any(|&v| v > 0.0);
        };
        if across {
            for (i, row) in (0..BESIDE).zip(pixels.chunks(width).skip(first)) {
                for (wide, &pixel) in line.iter_mut().zip(row) {
                    if let Some(slot) = wide.as_chunks_mut().0.get_mut(i) {
                        take(slot, pixel);
                    }
                }
            }
        } else {
            for (wide, row) in line.iter_mut().zip(pixels.chunks(width)) {
                let slots = wide.as_chunks_mut().0.iter_mut();
                for (slot, &pixel) in slots.zip(row.iter().skip(first)) {
                    take(slot, pixel);
                }
            }
        }
        if !any {
            continue;
        }
        run(&mut line, &mut spare);
        if across {
            for (i, row) in (0..BESIDE).zip(pixels.chunks_mut(width).skip(first)) {
                for (wide, pixel) in line.iter().zip(row) {
                    if let Some(&slot) = wide.as_chunks().0.get(i) {
                        *pixel = close(slot);
                    }
                }
            }
        } else {
            for (wide, row) in line.iter().zip(pixels.chunks_mut(width)) {
                let slots = wide.as_chunks().0.iter();
                for (&slot, pixel) in slots.zip(row.iter_mut().skip(first)) {
                    *pixel = close(slot);
                }
            }
        }
    }
    Ok(())
}

/// An average of what is around a pixel: how far it goes back and on, and what share of one more pixel at
/// either end it takes in.
#[derive(Debug, Clone, Copy)]
struct Average {
    back: usize,
    on: usize,
    ends: f32,
}

/// How to blur along a line.
#[derive(Debug, Clone, Copy)]
enum Blur {
    /// Shares of the pixel itself and of those to either side.
    Near([f32; 7]),
    /// Three averages, one after the other, which come close to a bell curve. The cost is the same for
    /// every size.
    Averages([Average; 3]),
}

impl Blur {
    fn new(deviation: f64) -> Self {
        if deviation < 2.0 {
            let mut shares = [0.0f64; 7];
            for (slot, i) in shares.iter_mut().zip(0..u8::MAX) {
                let i = f64::from(i);
                *slot = (-i * i / (2.0 * deviation * deviation)).exp();
            }
            let all = 2.0 * shares.iter().sum::<f64>() - shares[0];
            return Self::Near(shares.map(|share| single(share / all)));
        }
        // (Filter Effects 1, 9.14.)
        let size = deviation * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5;
        let size = whole(size, MAX_BOX);
        let half = size / 2;
        let less = half.saturating_sub(1);
        let sides = if size % 2 == 1 {
            [(half, half); 3]
        } else {
            [(half, less), (less, half), (half, half)]
        };
        Self::Averages(sides.map(|(back, on)| Average { back, on, ends: 0.0 }))
    }

    /// The same blur for a copy `smaller` times smaller, made of averages and drawn large again by
    /// straight lines: those two blur too, and what it does with them spreads as far as this alone.
    fn on_smaller(&self, smaller: u16) -> Self {
        let Self::Averages(all) = self else { return *self };
        if smaller <= 1 {
            return *self;
        }
        // How far `n` in a row are spread, as the mean square.
        let of_row = |n: f64| (n * n - 1.0) / 12.0;
        let spread: f64 = all.iter().map(|one| of_row(real(one.back) + real(one.on) + 1.0)).sum();
        let side = f64::from(smaller) * f64::from(smaller);
        let each = (spread - side / 4.0) / 3.0 / side;
        // As many whole ones as go in, and the share of the next that makes up the rest.
        let half = ((0.25 + 3.0 * each).max(0.25).sqrt() - 0.5).floor().max(0.0);
        let own = half * (half + 1.0) * (2.0 * half + 1.0) / 3.0;
        let next = (half + 1.0) * (half + 1.0);
        let ends = (each * (2.0 * half + 1.0) - own) / (2.0 * (next - each));
        let half = whole(half, MAX_BOX);
        let one = Average { back: half, on: half, ends: single(ends.clamp(0.0, 1.0)) };
        Self::Averages([one; 3])
    }

    /// Blurs a line. Of a copy with a pixel around it `last` says what share of its last own pixel is in
    /// the picture: what comes to be outside is gone after each average, as it is without a copy.
    fn run(&self, line: &mut Vec<Wide>, spare: &mut Vec<Wide>, last: Option<f32>) {
        match self {
            Self::Near(shares) => {
                spare.clear();
                for i in 0..line.len() {
                    let mut sum = NOTHING;
                    let mut add = |pixel: Option<&Wide>, share: f32| {
                        for (sum, &v) in sum.iter_mut().zip(pixel.unwrap_or(&NOTHING)) {
                            *sum += v * share;
                        }
                    };
                    add(line.get(i), shares[0]);
                    for (away, &share) in (1..usize::MAX).zip(shares.iter().skip(1)) {
                        // (Less than any level shows.)
                        if share < 1e-5 {
                            break;
                        }
                        add(i.checked_sub(away).and_then(|i| line.get(i)), share);
                        add(line.get(i.saturating_add(away)), share);
                    }
                    spare.push(sum);
                }
                std::mem::swap(line, spare);
            }
            Self::Averages(all) => {
                for (i, one) in (1..).zip(all) {
                    one.run(line, spare);
                    std::mem::swap(line, spare);
                    if let Some(share) = last.filter(|_| i < all.len()) {
                        let ends = [line.len().saturating_sub(1), line.len().saturating_sub(2)];
                        for (at, share) in [(0, 0.0), (ends[0], 0.0), (ends[1], share)] {
                            for v in line.get_mut(at).into_iter().flatten() {
                                *v *= share;
                            }
                        }
                    }
                }
            }
        }
    }
}

impl Average {
    /// Each pixel's; outside the line there is nothing.
    fn run(self, line: &[Wide], out: &mut Vec<Wide>) {
        out.clear();
        let size = real(self.back) + real(self.on) + 1.0 + 2.0 * f64::from(self.ends);
        let by = single(1.0 / size);
        let (ends, back, on) = (self.ends, self.back, self.on);
        let mut sum = NOTHING;
        for pixel in line.iter().take(on) {
            for (sum, &v) in sum.iter_mut().zip(pixel) {
                *sum += v;
            }
        }
        let place = |i: Option<usize>| i.and_then(|i| line.get(i)).unwrap_or(&NOTHING);
        for i in 0..line.len() {
            let mut pixel = NOTHING;
            let coming = place(i.checked_add(on));
            let going = place(i.checked_sub(back));
            if ends > 0.0 {
                let first = place(i.checked_sub(back.saturating_add(1)));
                let last = place(i.checked_add(on).and_then(|i| i.checked_add(1)));
                for (slot, (&a, &b)) in pixel.iter_mut().zip(first.iter().zip(last)) {
                    *slot = (a + b) * ends;
                }
            }
            let sides = coming.iter().zip(going);
            for ((slot, sum), (&coming, &going)) in pixel.iter_mut().zip(&mut sum).zip(sides) {
                *sum += coming;
                *slot = (*slot + *sum) * by;
                *sum -= going;
            }
            out.push(pixel);
        }
    }
}

/// How many times smaller the copy a blur of this deviation is done on may be.
fn smaller(deviation: f64) -> u16 {
    let mut by = 1u16;
    while by < MAX_SMALLER && deviation / f64::from(by) >= 2.0 * LEAST_DEVIATION {
        by = by.saturating_mul(2);
    }
    by
}

/// Whether a blur is done on a smaller copy, which costs less.
pub(crate) fn is_wide((x, y): (f64, f64)) -> bool {
    smaller(x) > 1 || smaller(y) > 1
}

/// Blurs rows of `width` pixels by a deviation of this many pixels across and down.
pub(crate) fn blur(pixels: &mut [Pixel], width: usize, by: (f64, f64)) -> Result<(), Error> {
    if is_wide(by) {
        return blur_smaller(pixels, width, by);
    }
    for (deviation, across) in [(by.0, true), (by.1, false)] {
        if deviation > 0.0 {
            let blur = Blur::new(deviation);
            let open = |pixel: Pixel| pixel.map(f32::from);
            lines(pixels, width, across, open, |v| v.map(level), |a, b| blur.run(a, b, None))?;
        }
    }
    Ok(())
}

/// The same on a smaller copy, with one more pixel around it: what is blurred goes past the edge.
fn blur_smaller(pixels: &mut [Pixel], width: usize, by: (f64, f64)) -> Result<(), Error> {
    let width = width.max(1);
    let height = pixels.len().checked_div(width).unwrap_or(0);
    let ways = [by.0, by.1].map(|deviation| (deviation, smaller(deviation)));
    let [across, down] = ways.map(|way| usize::from(way.1));
    let around = |smaller: usize| usize::from(smaller > 1);
    let small = |len: usize, smaller: usize| {
        len.div_ceil(smaller.max(1)).saturating_add(around(smaller).saturating_mul(2))
    };
    let (own_width, own_height) = (small(width, across), small(height, down));
    let mut copy = zeroed(own_width.saturating_mul(own_height), [0.0f32; 4])?;
    for (y, row) in (0..height).zip(pixels.chunks(width)) {
        let at = y.checked_div(down).unwrap_or(0).saturating_add(around(down));
        let from = at.saturating_mul(own_width);
        let to = copy.get_mut(from..from.saturating_add(own_width)).unwrap_or_default();
        for (slot, some) in to.iter_mut().skip(around(across)).zip(row.chunks(across.max(1))) {
            for pixel in some {
                for (sum, &v) in slot.iter_mut().zip(pixel) {
                    *sum += f32::from(v);
                }
            }
        }
    }
    let sides = [(true, width), (false, height)];
    for ((deviation, smaller), (across, len)) in ways.into_iter().zip(sides) {
        if deviation > 0.0 {
            let rest = len.checked_rem(usize::from(smaller)).filter(|&rest| rest > 0);
            let last = rest.map_or(1.0, |rest| real(rest) / f64::from(smaller));
            let last = (smaller > 1).then_some(single(last));
            let blur = Blur::new(deviation).on_smaller(smaller);
            lines(&mut copy, own_width, across, |v| v, |v| v, |a, b| blur.run(a, b, last))?;
        }
    }
    // (Each is the sum of those it stands for so far.)
    let one = single(1.0 / (real(across) * real(down)));
    let mut mixed = zeroed(own_width, [0.0f32; 4])?;
    for (y, row) in (0..height).zip(pixels.chunks_mut(width)) {
        let (at, share) = between(y, down);
        let line = |at: usize| {
            let from = at.saturating_mul(own_width);
            copy.get(from..from.saturating_add(own_width)).unwrap_or_default()
        };
        let (first, second) = ((1.0 - share) * one, share * one);
        for (slot, (a, b)) in
            mixed.iter_mut().zip(line(at).iter().zip(line(at.saturating_add(around(down)))))
        {
            for (slot, (a, b)) in slot.iter_mut().zip(a.iter().zip(b)) {
                *slot = a * first + b * second;
            }
        }
        if across == 1 {
            for (pixel, v) in row.iter_mut().zip(&mixed) {
                *pixel = v.map(level);
            }
            continue;
        }
        // From one of the copy's middles to the next.
        let (step, half) = (single(1.0 / real(across)), across / 2);
        let (start, rest) = row.split_at_mut_checked(half.min(width)).unwrap_or_default();
        let parts =
            std::iter::once((start, half)).chain(rest.chunks_mut(across).map(|part| (part, 0)));
        for ((part, skipped), pair) in parts.zip(mixed.windows(2)) {
            let [a, b] = pair else { continue };
            let mut way = [0.0f32; 4];
            let mut v = *a;
            for ((way, v), (a, b)) in way.iter_mut().zip(&mut v).zip(a.iter().zip(b)) {
                *way = (b - a) * step;
                *v = a + *way * (single(real(skipped)) + 0.5);
            }
            for pixel in part {
                *pixel = v.map(level);
                for (v, way) in v.iter_mut().zip(way) {
                    *v += way;
                }
            }
        }
    }
    Ok(())
}

/// Which pixel of a copy so many times smaller, with one more around it, is the last whose middle is not
/// past that of pixel `at`; and how far on it is to the next.
fn between(at: usize, smaller: usize) -> (usize, f32) {
    if smaller <= 1 {
        return (at, 0.0);
    }
    let from = at.saturating_add(smaller / 2);
    let whole = from.checked_div(smaller).unwrap_or(0);
    let rest = from.checked_rem(smaller).unwrap_or(0);
    (whole, single((real(rest) + 0.5) / real(smaller)))
}
