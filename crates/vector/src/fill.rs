//! Filling: the share of each pixel an outline covers.
//!
//! Each line adds, to every pixel of a row, the signed area between it and the row's right end; the sums
//! from the left are then the winding number, exact in the parts of a pixel too (the method of font-rs
//! and `stb_truetype`). Only the lines that cross a row are looked at in it, and only pixels from the first
//! line on: a long thin line costs its length, not the box around it.

use crate::{Error, Meter, Outline, Point, push};

/// Units of work a line, and a line in a row.
const LINE_WORK: u64 = 16;
const CROSSING_WORK: u64 = 12;
/// Units of work a pixel a line passes through in a row.
const PASSED_WORK: u64 = 4;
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
            let (from, to_last) = add(&mut sums, line.x, to, (bottom - line.top, line.way), right);
            low = low.min(from);
            high = high.max(to_last);
            (line.x, line.top) = (to, bottom);
            line.bottom > floor
        });
        meter.spend(passed)?;
        let span = sums.get_mut(low..high.min(width)).unwrap_or_default();
        meter.spend_each(span.len(), PIXEL_WORK)?;
        covered.clear();
        let mut sum = 0.0f32;
        for slot in span {
            sum += std::mem::take(slot);
            covered.push(share(sum, rule));
        }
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

/// A winding number, or the mean of a pixel's, as the share covered, of 255.
fn share(sum: f32, rule: Rule) -> u8 {
    let share = match rule {
        Rule::NonZero => sum.abs().min(1.0),
        // Up from 0 to 1 and down again, for ever.
        Rule::EvenOdd => {
            let part = sum.abs() % 2.0;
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
