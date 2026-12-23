//! Filling: the share of each pixel an outline covers.
//!
//! Each line adds, to every pixel of a row, the signed area between it and the row's right end; the sums
//! from the left are then the winding number, exact in the parts of a pixel too (the method of font-rs
//! and `stb_truetype`). Only the lines that cross a row are looked at in it, and only pixels from the first
//! line on: a long thin line costs its length, not the box around it.

use crate::{Error, Meter, Outline, Point, push};
use paranoid_unicode::sort;

/// Units of work an outline, however small.
const FILL_WORK: u64 = 256;
/// Units of work a line, and a line in a row.
const LINE_WORK: u64 = 16;
const CROSSING_WORK: u64 = 12;
/// Units of work a pixel a line passes through in a row.
const PASSED_WORK: u64 = 4;
/// Units of work a line in one part of a row, where a shape lies over itself.
const PART_WORK: u64 = 40;
/// The most lines of a row that are looked at in pairs, for where they cross; and the most places a row is
/// then parted at. With more of either it is parted evenly instead, which is near enough.
const MAX_PAIRED: usize = 24;
const MAX_CUTS: usize = 64;
/// The even parts of such a row.
const EVEN_PARTS: u8 = 16;
/// Units of work a pair of lines.
const PAIR_WORK: u64 = 8;
/// Units of work a pixel looked at.
const PIXEL_WORK: u64 = 2;

/// What is inside an outline that crosses itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rule {
    #[default]
    NonZero,
    EvenOdd,
}

/// A line that goes down, of those that go up the reverse.
#[derive(Debug, Clone, Copy)]
struct Line {
    top: f64,
    bottom: f64,
    /// Where it is at the top, and how far it goes sideways for each row.
    x: f64,
    slope: f64,
    /// 1 for one that goes down as drawn, -1 up.
    way: f32,
}

/// A number of pixels, from one that is not negative. (Nothing that is no number comes here.)
fn whole(v: f64) -> usize {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is too large or no number for the nearest there is"
    )]
    let whole = v as usize;
    whole
}

/// The nearest `f32`.
fn single(v: f64) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a coordinate within a row, whose last bits no pixel shows"
    )]
    let single = v as f32;
    single
}

fn real(v: usize) -> f64 {
    u32::try_from(v).map_or(f64::from(u32::MAX), f64::from)
}

/// Gives `row` each row of an image of `width` by `height` pixels that `outline` covers something of:
/// its number, the first pixel, and the share covered, of 255, from there on. Contours not closed are
/// closed by a line.
///
/// # Errors
/// [`Error::WorkLimit`], [`Error::OutOfMemory`], and what `row` gives.
pub fn fill(
    outline: &Outline,
    rule: Rule,
    (width, height): (usize, usize),
    meter: &mut Meter,
    mut row: impl FnMut(usize, usize, &[u8], &mut Meter) -> Result<(), Error>,
) -> Result<(), Error> {
    meter.spend(FILL_WORK)?;
    let mut lines = lines(outline, height, meter)?;
    // Only the rows and columns the outline has a part in are looked at.
    let over = |of: fn(f64, f64) -> f64, what: fn(&Line) -> f64| lines.iter().map(what).reduce(of);
    let (Some(first), Some(last)) =
        (over(f64::min, |line| line.top), over(f64::max, |line| line.bottom))
    else {
        return Ok(());
    };
    let end_x = |line: &Line| line.x + line.slope * (line.bottom - line.top);
    let low = lines.iter().map(|line| line.x.min(end_x(line))).fold(f64::MAX, f64::min);
    let high = lines.iter().map(|line| line.x.max(end_x(line))).fold(0.0, f64::max);
    let (top, left) = (whole(first), whole(low.max(0.0)).min(width));
    // (What is past the last column covers nothing more, so the image may as well end there.)
    let end = whole(high).saturating_add(1).min(width);
    let width = end.saturating_sub(left);
    let height = whole(last.ceil()).min(height).saturating_sub(top);
    for line in &mut lines {
        line.x -= real(left);
        line.top -= real(top);
        line.bottom -= real(top);
    }
    let right = real(width);
    let mut sums = Vec::new();
    sums.try_reserve_exact(width.saturating_add(2)).map_err(|_e| Error::OutOfMemory)?;
    sums.resize(width.saturating_add(2), 0.0f32);
    let mut covered = Vec::new();
    covered.try_reserve_exact(width).map_err(|_e| Error::OutOfMemory)?;
    // The lines by the row they begin in: the first of each, and after each the next.
    let mut begin: Vec<Option<usize>> = Vec::new();
    begin.try_reserve_exact(height).map_err(|_e| Error::OutOfMemory)?;
    begin.resize(height, None);
    let mut next: Vec<Option<usize>> = Vec::new();
    next.try_reserve_exact(lines.len()).map_err(|_e| Error::OutOfMemory)?;
    meter.spend_each(height.saturating_add(width), 1)?;
    for (i, line) in (0..).zip(&lines) {
        next.push(begin.get_mut(whole(line.top)).and_then(|slot| slot.replace(i)));
    }
    let mut crossing: Vec<usize> = Vec::new();
    let mut parts = Parts::default();
    for y in 0..height {
        let mut new = begin.get(y).copied().flatten();
        while let Some(i) = new {
            push(&mut crossing, i)?;
            new = next.get(i).copied().flatten();
        }
        if crossing.is_empty() {
            meter.spend(1)?;
            continue;
        }
        meter.spend_each(crossing.len(), CROSSING_WORK)?;
        let floor = real(y) + 1.0;
        // Where a shape lies over itself its edges' shares would be added up: there what is inside is
        // found first, and only its outline is added.
        let doubled = crossing.len() > 3 && parts.doubled(&crossing, &lines, floor, meter)?;
        let (mut low, mut high) = (width, 0usize);
        // All but level lines each pass through many pixels of a row. They are counted as they are
        // drawn, and no more are drawn once there is no work left for them.
        let budget = meter.max.saturating_sub(meter.spent);
        let mut passed = 0u64;
        // (Not `clamp`, which has a panic for bounds that are none.)
        let within = |x: f64| x.max(0.0).min(right);
        crossing.retain(|&i| {
            let Some(line) = lines.get_mut(i) else { return false };
            let bottom = line.bottom.min(floor);
            let to = line.x + line.slope * (bottom - line.top);
            let pixels = (within(to) - within(line.x)).abs();
            let pixels = u64::try_from(whole(pixels)).unwrap_or(u64::MAX);
            passed = passed.saturating_add(pixels.saturating_mul(PASSED_WORK));
            if passed > budget {
                return true;
            }
            if doubled {
                (line.x, line.top) = (to, bottom);
                return line.bottom > floor;
            }
            let (from, to_last) = add(&mut sums, line.x, to, (bottom - line.top, line.way), right);
            low = low.min(from);
            high = high.max(to_last);
            (line.x, line.top) = (to, bottom);
            line.bottom > floor
        });
        meter.spend(passed)?;
        if doubled {
            (low, high) = parts.outline(rule, floor, right, &mut sums, meter)?;
        }
        let span = sums.get_mut(low..high.min(width)).unwrap_or_default();
        meter.spend_each(span.len(), PIXEL_WORK)?;
        covered.clear();
        let sum = add_up(span, rule, &mut covered);
        // What was added past the image's edge; and what is still open there covers all to it.
        for slot in sums.iter_mut().skip(high.min(width)).take(2) {
            *slot = 0.0;
        }
        let rest = share(sum, rule);
        if rest > 0 && low < width {
            let more = width.saturating_sub(low);
            meter.spend_each(more.saturating_sub(covered.len()), PIXEL_WORK)?;
            covered.resize(more, rest);
        }
        if !covered.is_empty() {
            row(y.saturating_add(top), low.saturating_add(left), &covered, meter)?;
        }
    }
    Ok(())
}

/// A line's part in one row.
#[derive(Debug, Clone, Copy)]
struct Piece {
    top: f64,
    bottom: f64,
    x: f64,
    slope: f64,
    way: f32,
}

impl Piece {
    fn at(&self, y: f64) -> f64 {
        // (It is nowhere past its ends, where one all but level would be far away.)
        self.x + self.slope * (y.min(self.bottom).max(self.top) - self.top)
    }
}

/// A row in which a shape lies over itself.
#[derive(Debug, Default)]
struct Parts {
    pieces: Vec<Piece>,
    /// All of them, by where they are at one height; those that are not there, where they end.
    order: Vec<(f64, usize)>,
    /// Where one part ends and the next begins.
    cuts: Vec<f64>,
}

impl Parts {
    /// Takes in a row's lines, and says whether anything lies twice over in its middle; or near its top or
    /// bottom, if a line ends within it.
    fn doubled(
        &mut self,
        crossing: &[usize],
        lines: &[Line],
        floor: f64,
        meter: &mut Meter,
    ) -> Result<bool, Error> {
        self.pieces.clear();
        self.order.clear();
        for line in crossing.iter().filter_map(|&i| lines.get(i)) {
            let Line { top, bottom, x, slope, way } = *line;
            push(&mut self.pieces, Piece { top, bottom: bottom.min(floor), x, slope, way })?;
            let i = self.order.len();
            push(&mut self.order, (0.0, i))?;
        }
        let ends = |piece: &Piece| piece.top > floor - 1.0 || piece.bottom < floor;
        let heights = [0.5, 0.125, 0.875];
        let looks = if self.pieces.iter().any(ends) { heights.len() } else { 1 };
        for up in heights.into_iter().take(looks) {
            self.sort(floor - up, meter)?;
            let mut winding = 0.0f32;
            for piece in self.there(floor - up) {
                winding += piece.way;
                if winding.abs() > 1.5 {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Puts the lines in their order at `y`. (It begins with the last order, which is much the same.)
    fn sort(&mut self, y: f64, meter: &mut Meter) -> Result<(), Error> {
        // (Its steps are as many as the logarithm says.)
        let steps = usize::BITS.saturating_sub(self.order.len().leading_zeros());
        meter.spend_each(self.order.len(), u64::from(steps).saturating_mul(6).saturating_add(4))?;
        for (x, i) in &mut self.order {
            *x = self.pieces.get(*i).map_or(0.0, |piece| piece.at(y));
        }
        sort(&mut self.order, |a, b| a.0 <= b.0);
        Ok(())
    }

    /// Those that are at `y`, in the order they were put in.
    fn there(&self, y: f64) -> impl Iterator<Item = &Piece> {
        let pieces = self.order.iter().filter_map(|&(_, i)| self.pieces.get(i));
        pieces.filter(move |piece| piece.top <= y && y < piece.bottom)
    }

    /// Finds where lines end or cross within the row, between which none changes places with another;
    /// `false` if those are too many.
    fn cut(&mut self, roof: f64, floor: f64, meter: &mut Meter) -> Result<bool, Error> {
        self.cuts.clear();
        if self.pieces.len() > MAX_PAIRED {
            return Ok(false);
        }
        for (i, a) in (1..).zip(&self.pieces) {
            meter.spend_each(self.pieces.len(), PAIR_WORK)?;
            let crossings = self.pieces.iter().skip(i).filter_map(|b| {
                // (Side by side they cross nowhere: that is no number, or endless.)
                let y = a.top + (b.x + b.slope * (a.top - b.top) - a.x) / (a.slope - b.slope);
                (y > a.top.max(b.top) && y < a.bottom.min(b.bottom)).then_some(y)
            });
            for y in [a.top, a.bottom].into_iter().chain(crossings) {
                if y > roof && y < floor {
                    push(&mut self.cuts, y)?;
                }
            }
            if self.cuts.len() > MAX_CUTS {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Adds the outline of what is inside, part by part: the first pixel it touched, and past the last.
    fn outline(
        &mut self,
        rule: Rule,
        floor: f64,
        right: f64,
        sums: &mut [f32],
        meter: &mut Meter,
    ) -> Result<(usize, usize), Error> {
        let roof = floor - 1.0;
        if !self.cut(roof, floor, meter)? {
            self.cuts.clear();
            for i in 1..EVEN_PARTS {
                push(&mut self.cuts, roof + f64::from(i) / f64::from(EVEN_PARTS))?;
            }
        }
        push(&mut self.cuts, floor)?;
        sort(&mut self.cuts, |a, b| a <= b);
        let (mut low, mut high) = (usize::MAX, 0usize);
        let mut top = roof;
        for k in 0..self.cuts.len() {
            let Some(&bottom) = self.cuts.get(k) else { break };
            let above = std::mem::replace(&mut top, bottom);
            if bottom - above < 1e-6 {
                continue;
            }
            meter.spend_each(self.pieces.len(), PART_WORK)?;
            let middle = f64::midpoint(above, bottom);
            self.sort(middle, meter)?;
            let (mut winding, mut was) = (0.0f32, false);
            for piece in self.there(middle) {
                winding += piece.way;
                let inside = match rule {
                    Rule::NonZero => winding.abs() > 0.5,
                    Rule::EvenOdd => (winding.abs() % 2.0) > 0.5,
                };
                if inside == was {
                    continue;
                }
                was = inside;
                let way = if inside { 1.0 } else { -1.0 };
                let (from, to) = (piece.at(above), piece.at(bottom));
                let passed = (from.max(0.0).min(right) - to.max(0.0).min(right)).abs();
                meter.spend_each(whole(passed), PASSED_WORK)?;
                let (first, last) = add(sums, from, to, (bottom - above, way), right);
                (low, high) = (low.min(first), high.max(last));
            }
        }
        Ok((low.min(whole(right)), high))
    }
}

/// Adds up a row's sums, which are taken away, as the shares they come to; the last sum.
fn add_up(sums: &mut [f32], rule: Rule, covered: &mut Vec<u8>) -> f32 {
    let (mut sum, mut last) = (0.0f32, 0u8);
    for slot in sums {
        // (Between lines nothing changes, which is most of a large shape.)
        let more = std::mem::take(slot);
        if more != 0.0 {
            sum += more;
            last = share(sum, rule);
        }
        covered.push(last);
    }
    sum
}

/// A winding number, or the mean of a pixel's, as the share covered, of 255.
fn share(sum: f32, rule: Rule) -> u8 {
    let share = match rule {
        Rule::NonZero => sum.abs().min(1.0),
        // Up from 0 to 1 and down again, for ever.
        Rule::EvenOdd => {
            let sum = sum.abs();
            // (A remainder is slow, and mostly there is none.)
            let part = if sum < 2.0 { sum } else { sum % 2.0 };
            if part > 1.0 { 2.0 - part } else { part }
        }
    };
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "from 0 to 255 and a half"
    )]
    let share = (share * 255.0 + 0.5) as u8;
    share
}

/// The lines of an outline that go up or down, within the image's height.
fn lines(outline: &Outline, height: usize, meter: &mut Meter) -> Result<Vec<Line>, Error> {
    let floor = real(height);
    let mut lines = Vec::new();
    for (points, _) in outline.contours() {
        meter.spend_each(points.len(), LINE_WORK)?;
        let Some(mut from) = points.last().copied() else { continue };
        for &to in points {
            let (high, low, way): (Point, Point, f32) =
                if from.y < to.y { (from, to, 1.0) } else { (to, from, -1.0) };
            from = to;
            let (top, bottom) = (high.y.max(0.0), low.y.min(floor));
            if top >= bottom {
                continue;
            }
            let slope = (low.x - high.x) / (low.y - high.y);
            // (A line all but level has more slope than numbers hold. It covers nothing.)
            let x = high.x + slope * (top - high.y);
            if x.is_finite() && slope.is_finite() {
                push(&mut lines, Line { top, bottom, x, slope, way })?;
            }
        }
    }
    Ok(lines)
}

/// Adds a line's part in one row, from `x0` to `x1` sideways and `tall` high, to the row's `sums`; the
/// pixels it touched, from the first to past the last.
fn add(sums: &mut [f32], x0: f64, x1: f64, (tall, way): (f64, f32), right: f64) -> (usize, usize) {
    let (left_end, right_end) = if x0 < x1 { (x0, x1) } else { (x1, x0) };
    if left_end >= right {
        return (usize::MAX, 0);
    }
    let wide = right_end - left_end;
    let mut tall = tall;
    let mut touched = (usize::MAX, 0);
    if left_end < 0.0 {
        // What is left of the image covers its rows from the first pixel on.
        let out = if right_end <= 0.0 { tall } else { tall * -left_end / wide };
        put(sums, 0, single(out) * way);
        touched = (0, 1);
        if right_end <= 0.0 {
            return touched;
        }
        tall -= out;
    }
    let mut left_end = left_end.max(0.0);
    if right_end > right {
        // What is right of it covers nothing.
        tall *= (right - left_end) / (right_end - left_end);
    }
    let right_end = right_end.min(right);
    let wide = right_end - left_end;
    let first = whole(left_end);
    let mut i = first;
    let mut carried = 0.0f32;
    // Each pixel's share of the height, and in it the mean way to the pixel's right edge.
    loop {
        let edge = real(i) + 1.0;
        let last = right_end <= edge;
        let to = if last { right_end } else { edge };
        let part = if wide > 0.0 { tall * (to - left_end) / wide } else { tall };
        let covers = part * (edge - f64::midpoint(left_end, to));
        put(sums, i, carried + single(covers) * way);
        carried = single(part - covers) * way;
        i = i.saturating_add(1);
        left_end = to;
        if last {
            break;
        }
    }
    put(sums, i, carried);
    (touched.0.min(first), i.saturating_add(1))
}

fn put(sums: &mut [f32], i: usize, v: f32) {
    if let Some(slot) = sums.get_mut(i) {
        *slot += v;
    }
}
