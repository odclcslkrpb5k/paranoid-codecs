//! Which part and channels are the picture, and its pieces put in their places.

use crate::head::{Channel, Document, Kind, Part, Window, long};
use crate::unpack::{Block, Order, Room, has, sampled, unpack};
use crate::{Error, Limits, Meter, many};
use paranoid_pixels::{Primaries, Size, from_half};

/// Units of work a piece; a row of one for each channel; a pixel put in its place; and one of a picture that
/// has fewer colours than pixels; and a channel looked at.
const PIECE_WORK: u64 = 256;
const ROW_WORK: u64 = 8;
const PIXEL_WORK: u64 = 14;
const SPARSE_WORK: u64 = 20;
const LOOK_WORK: u64 = 16;
/// The most bytes there may be in a piece that is unpacked at once.
const MAX_PIECE: usize = 1 << 30;

/// The channels a picture is made of, by their numbers in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Colours {
    /// Red, green and blue; those there are.
    Three([Option<usize>; 3]),
    Grey(usize),
    /// How light it is; and red and blue less that, by it, at fewer places.
    Sparse(usize, [usize; 2]),
}

/// The picture that is shown.
pub(crate) struct Picture<'a> {
    document: &'a Document<'a>,
    part: &'a Part<'a>,
    /// Which part it is.
    number: usize,
    colours: Colours,
    alpha: Option<usize>,
    /// What of it is shown, and how large that is.
    shown: Window,
    pub(crate) size: Size,
}

/// Rows of what is asked for, in a piece: red (or how light it is), green, blue, alpha.
type Rows = [Vec<f32>; 4];

/// What is done with the rows found: with where they are, how far from the left and at which y.
type Act<'a> = dyn FnMut(&mut Meter, (usize, i32), &Rows) -> Result<(), Error> + 'a;
/// Puts pixels from a place on, as the file counts them.
type Put<'a> = dyn FnMut((i64, i64), &mut dyn Iterator<Item = [f32; 4]>) + 'a;

fn whole(v: u32) -> Result<usize, Error> {
    usize::try_from(v).map_err(|_e| Error::OutOfMemory)
}

/// Channels whose names begin so, if they are colours.
fn colours(channels: &[Channel<'_>], begin: &[u8]) -> Option<(Colours, Option<usize>)> {
    let find = |end: &[u8]| {
        channels.iter().position(|own| {
            own.name.strip_prefix(begin).is_some_and(|own| own.eq_ignore_ascii_case(end))
        })
    };
    let all = |which: usize| channels.get(which).is_some_and(|own| own.every == (1, 1));
    let alpha = find(b"A").filter(|&which| all(which));
    let three = [b"R", b"G", b"B"].map(|end| find(end).filter(|&which| all(which)));
    if three.iter().any(Option::is_some) {
        return Some((Colours::Three(three), alpha));
    }
    let light = find(b"Y").filter(|&which| all(which))?;
    Some(match (find(b"RY"), find(b"BY")) {
        (Some(red), Some(blue)) => (Colours::Sparse(light, [red, blue]), alpha),
        _ => (Colours::Grey(light), alpha),
    })
}

fn named(part: &Part<'_>, meter: &mut Meter) -> Result<Option<(Colours, Option<usize>)>, Error> {
    let mut last: Option<&[u8]> = None;
    for own in &part.channels {
        let end = own.name.iter().rposition(|&v| v == b'.').map_or(0, |at| at.saturating_add(1));
        let begin = own.name.get(..end);
        if begin == last {
            continue;
        }
        last = begin;
        meter.each(part.channels.len(), LOOK_WORK)?;
        if let Some(found) = colours(&part.channels, begin.unwrap_or_default()) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

impl<'a> Picture<'a> {
    /// Chooses the first part with colours of no layer's; else with those of the first layer that has any; else
    /// the first channel there is, as grey.
    pub(crate) fn choose(
        document: &'a Document<'a>,
        limits: Limits,
        meter: &mut Meter,
    ) -> Result<Self, Error> {
        let flat = || (0..usize::MAX).zip(&document.parts).filter(|(_, part)| !part.deep);
        let mut found = None;
        for (number, part) in flat() {
            meter.each(part.channels.len(), LOOK_WORK)?;
            if let Some(own) = colours(&part.channels, b"") {
                found = Some((number, part, own));
                break;
            }
        }
        if found.is_none() {
            for (number, part) in flat() {
                if let Some(own) = named(part, meter)? {
                    found = Some((number, part, own));
                    break;
                }
            }
        }
        let grey = || {
            flat().find_map(|(number, part)| {
                let which = part.channels.iter().position(|own| own.every == (1, 1))?;
                Some((number, part, (Colours::Grey(which), None)))
            })
        };
        let deep = document.parts.iter().any(|part| part.deep);
        let (number, part, (colours, alpha)) = found.or_else(grey).ok_or(if deep {
            Error::Unsupported("pixels of many depths")
        } else {
            Error::Corrupt("no channels")
        })?;
        let data = part.data.size().ok_or(Error::Corrupt("a picture of no pixels"))?;
        // What is to be seen, unless that is nothing of what is there, or too much.
        let fits = |(width, height): (u32, u32)| {
            let size = Size::new(width, height)?;
            let good = width.max(height) <= limits.max_side && size.pixels() <= limits.max_pixels;
            good.then_some(size)
        };
        let too_large = Error::TooLarge { width: data.0, height: data.1 };
        let whole = fits(data).ok_or(too_large)?;
        let shown = part.display.size().filter(|_| part.display.meets(part.data)).and_then(fits);
        let (shown, size) = shown.map_or((part.data, whole), |size| (part.display, size));
        Ok(Self { document, part, number, colours, alpha, shown, size })
    }

    /// Whether it may be seen through.
    pub(crate) fn alpha(&self) -> bool {
        self.alpha.is_some()
    }

    /// Where a piece is: its data, if its place is known and it is the one there.
    fn piece(&self, at: usize, name: (u32, u32)) -> Option<(&'a [u8], usize)> {
        let data = self.document.data;
        let mut at = at;
        if self.document.many {
            if usize::try_from(long(data, at)?).ok()? != self.number {
                return None;
            }
            at = at.checked_add(4)?;
        }
        let head = if self.part.tile.is_some() {
            let last = (long(data, at.checked_add(8)?)?, long(data, at.checked_add(12)?)?);
            let good = (long(data, at)?, long(data, at.checked_add(4)?)?) == name && last == (0, 0);
            good.then_some(16)?
        } else {
            (long(data, at)? == name.1).then_some(4)?
        };
        let at = at.checked_add(head)?;
        let len = usize::try_from(long(data, at)?).ok()?;
        let rest = data.get(at.checked_add(4)?..)?;
        Some((rest.get(..len).unwrap_or(rest), len))
    }

    /// Goes from piece to piece to find where each is, when the list of them is of no use.
    fn search(&self, count: usize, meter: &mut Meter) -> Result<Vec<usize>, Error> {
        let mut all = many(count, 0usize)?;
        let ((_, down), (across, _)) = self.part.grid().unwrap_or(((1, 1), (1, 1)));
        let data = self.document.data;
        let mut at = self.document.pieces;
        loop {
            meter.spend(PIECE_WORK)?;
            let start = at;
            let mut next = || {
                let v = long(data, at)?;
                at = at.checked_add(4)?;
                Some(v)
            };
            let number = if self.document.many { next() } else { Some(0) };
            let part = number.and_then(|number| usize::try_from(number).ok());
            let Some(part) = part.and_then(|number| self.document.parts.get(number)) else { break };
            let Some(first) = next() else { break };
            let which = if part.tile.is_some() {
                let (Some(y), Some(level), Some(level2)) = (next(), next(), next()) else { break };
                let good = first < across && (level, level2) == (0, 0);
                good.then(|| {
                    u64::from(y).saturating_mul(across.into()).saturating_add(first.into())
                })
            } else {
                let y = i64::from(first.cast_signed()).saturating_sub(self.part.data.top.into());
                u64::try_from(y).ok().and_then(|y| y.checked_div(down.into()))
            };
            let len = if part.deep {
                // (Two lengths, and how long it is unpacked.)
                let (Some(a), Some(_), Some(b), Some(_)) = (next(), next(), next(), next()) else {
                    break;
                };
                let more = next().and(next());
                if more.is_none() {
                    break;
                }
                a.checked_add(b)
            } else {
                next()
            };
            let Some(len) = len.and_then(|len| usize::try_from(len).ok()) else { break };
            if number == u32::try_from(self.number).ok()
                && let Some(slot) =
                    which.and_then(|v| usize::try_from(v).ok()).and_then(|v| all.get_mut(v))
            {
                *slot = start;
            }
            at = at.saturating_add(len);
            if at >= data.len() {
                break;
            }
        }
        Ok(all)
    }

    /// Unpacks every piece and gives its rows to `act`: where in the picture's data each is, and the samples of
    /// each channel asked for. Whether all was there.
    fn walk(
        &self,
        wanted: [Option<usize>; 4],
        meter: &mut Meter,
        act: &mut Act<'_>,
    ) -> Result<bool, Error> {
        let part = self.part;
        let bad = Error::Corrupt("pixels in no order");
        let ((wide, high), (across, down)) = part.grid().ok_or(bad)?;
        let (width, height) = part.data.size().ok_or(bad)?;
        let count = whole(across)?.checked_mul(whole(down)?).ok_or(Error::OutOfMemory)?;
        let mut rows = [const { Vec::new() }; 4];
        for (row, _) in rows.iter_mut().zip(&wanted).filter(|(_, wanted)| wanted.is_some()) {
            *row = many(whole(wide.min(width))?, 0.0f32)?;
        }
        let mut room = Room::default();
        let mut out: Vec<u8> = Vec::new();
        let mut found: Option<Vec<usize>> = None;
        let mut complete = true;
        let names = (0..down).flat_map(|y| (0..across).map(move |x| (x, y)));
        for (number, (x, y)) in (0..count).zip(names) {
            meter.spend(PIECE_WORK)?;
            let from = (x.saturating_mul(wide), y.saturating_mul(high));
            let columns = whole(width.saturating_sub(from.0).min(wide))?;
            let count_of_rows = whole(height.saturating_sub(from.1).min(high))?;
            let left = part.data.left.saturating_add_unsigned(from.0);
            let top = part.data.top.saturating_add_unsigned(from.1);
            let channels = &part.channels[..];
            let block = Block { channels, left, top, columns, rows: count_of_rows };
            let name = if part.tile.is_some() { (x, y) } else { (0, top.cast_unsigned()) };
            let place = part.places.saturating_add(number.saturating_mul(8));
            let place = long(self.document.data, place)
                .zip(long(self.document.data, place.saturating_add(4)));
            let place = place.and_then(|(low, high)| {
                usize::try_from(u64::from(low) | u64::from(high).wrapping_shl(32)).ok()
            });
            let mut piece = place.and_then(|at| self.piece(at, name));
            if piece.is_none() {
                if found.is_none() {
                    found = Some(self.search(count, meter)?);
                }
                let at = found.as_ref().and_then(|all| all.get(number)).copied();
                piece = at.filter(|&at| at > 0).and_then(|at| self.piece(at, name));
            }
            let Some((data, len)) = piece else {
                complete = false;
                continue;
            };
            meter.each(channels.len().saturating_mul(count_of_rows), ROW_WORK)?;
            let size = block.len();
            if size > MAX_PIECE {
                return Err(Error::Unsupported("a piece of more than a gigabyte"));
            }
            if out.len() < size {
                out = many(size, 0)?;
            }
            let own = out.get_mut(..size).unwrap_or_default();
            let (order, good) = unpack(part.packing, data, &block, (own, &mut room), meter)?;
            complete &= good && data.len() == len;
            rows_of(&block, (order, own), wanted, &mut rows, &mut |y, rows| {
                act(meter, (whole(from.0)?, y), rows)
            })?;
        }
        Ok(complete)
    }

    /// All of it, each pixel made what is wanted of it.
    pub(crate) fn paint<T: Copy + Default>(
        &self,
        meter: &mut Meter,
        make: impl Fn([f32; 4]) -> [T; 4],
    ) -> Result<(Vec<T>, bool), Error> {
        let each = if self.alpha() { 4 } else { 3 };
        let (width, height) = (whole(self.size.width())?, whole(self.size.height())?);
        let row = width.checked_mul(each).ok_or(Error::OutOfMemory)?;
        meter.spend(self.size.pixels())?;
        let nothing = make([0.0, 0.0, 0.0, 0.0]);
        let len = row.checked_mul(height).ok_or(Error::OutOfMemory)?;
        let mut out = many(len, T::default())?;
        for pixel in out.chunks_exact_mut(each.max(1)) {
            pixel.iter_mut().zip(nothing).for_each(|(slot, v)| *slot = v);
        }
        let to_srgb = self.part.colours.and_then(Primaries::to_srgb);
        let alpha = self.alpha.is_some();
        let make = |[r, g, b, a]: [f32; 4]| {
            // In files colours are as much as is seen of them.
            let a = if alpha { if a > 0.0 { a.min(1.0) } else { 0.0 } } else { 1.0 };
            let by = if a > 0.0 && a < 1.0 { 1.0 / a } else { 1.0 };
            let [r, g, b] = [r * by, g * by, b * by];
            let [r, g, b] =
                to_srgb.map_or([r, g, b], |by| by.map(|[x, y, z]| x * r + y * g + z * b));
            make([r, g, b, a])
        };
        let mut put = |(x, y): (i64, i64), pixels: &mut dyn Iterator<Item = [f32; 4]>| {
            // Where in what is shown the row begins, or how many of its pixels are before that.
            let x = x.saturating_sub(self.shown.left.into());
            let y = y.saturating_sub(self.shown.top.into());
            let before = usize::try_from(x.saturating_neg()).unwrap_or(0);
            let (Ok(x), Ok(y)) = (usize::try_from(x.max(0)), usize::try_from(y)) else { return };
            let start = y.saturating_mul(row);
            let slots = out.get_mut(start..start.saturating_add(row)).unwrap_or_default();
            let slots = slots.chunks_exact_mut(each.max(1)).skip(x);
            for (slot, pixel) in slots.zip(pixels.skip(before)) {
                slot.iter_mut().zip(make(pixel)).for_each(|(slot, v)| *slot = v);
            }
        };
        let data = self.part.data;
        let complete = match self.colours {
            Colours::Three([red, green, blue]) => {
                self.walk([red, green, blue, self.alpha], meter, &mut |meter, (x, y), rows| {
                    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
                    meter.each(columns, PIXEL_WORK)?;
                    let x = i64::from(data.left).saturating_add_unsigned(x.try_into().unwrap_or(0));
                    let own = |i: usize, which: usize| {
                        rows.get(which).and_then(|row| row.get(i)).copied().unwrap_or(0.0)
                    };
                    let pixels = &mut (0..columns).map(|i| [0, 1, 2, 3].map(|which| own(i, which)));
                    put((x, y.into()), pixels);
                    Ok(())
                })?
            }
            Colours::Grey(light) => self.walk(
                [Some(light), None, None, self.alpha],
                meter,
                &mut |meter, (x, y), rows| {
                    let [row, _, _, alpha] = rows;
                    meter.each(row.len(), PIXEL_WORK)?;
                    let x = i64::from(data.left).saturating_add_unsigned(x.try_into().unwrap_or(0));
                    let mut alpha = alpha.iter().copied().chain(std::iter::repeat(1.0));
                    let pixels = &mut row.iter().map(|&v| [v, v, v, alpha.next().unwrap_or(1.0)]);
                    put((x, y.into()), pixels);
                    Ok(())
                },
            )?,
            Colours::Sparse(light, pair) => self.sparse(light, pair, meter, &mut put)?,
        };
        Ok((out, complete))
    }
}

impl Picture<'_> {
    /// A picture of which only how light it is is known at each pixel, and colours at some, between which they
    /// are taken to change evenly.
    fn sparse(
        &self,
        light: usize,
        pair: [usize; 2],
        meter: &mut Meter,
        put: &mut Put<'_>,
    ) -> Result<bool, Error> {
        let bad = Error::Corrupt("pixels in no order");
        let data = self.part.data;
        let (width, height) = data.size().ok_or(bad)?;
        let (width, height) = (whole(width)?, whole(height)?);
        let every = |which: usize| self.part.channels.get(which).map_or((1, 1), |own| own.every);
        let all = width.checked_mul(height).ok_or(Error::OutOfMemory)?;
        meter.each(all, SPARSE_WORK)?;
        let sizes = pair.map(|which| {
            let (x, y) = every(which);
            (sampled(data.left, width, x), sampled(data.top, height, y))
        });
        let [red, blue] = sizes.map(|(across, down)| many(across.saturating_mul(down), 0.0f32));
        let mut colours = [red?, blue?];
        let mut lights = many(all, 0.0f32)?;
        let mut alphas = many(if self.alpha.is_some() { all } else { 0 }, 1.0f32)?;
        let [first, second] = pair;
        let wanted = [Some(light), Some(first), Some(second), self.alpha];
        let complete = self.walk(wanted, meter, &mut |_, (x, y), rows| {
            let row = i64::from(y).saturating_sub(data.top.into());
            let row = usize::try_from(row).unwrap_or(usize::MAX);
            let [own, red, blue, alpha] = rows;
            // (A row in a tile may be longer than what is left of the picture.)
            let put = |out: &mut [f32], from: &[f32], x: usize, row: usize, width: usize| {
                let start = row.saturating_mul(width).saturating_add(x);
                let len = width.saturating_sub(x).min(from.len());
                let slots = out.get_mut(start..start.saturating_add(len)).unwrap_or_default();
                slots.iter_mut().zip(from).for_each(|(slot, &v)| *slot = v);
            };
            put(&mut lights, own, x, row, width);
            if self.alpha.is_some() {
                put(&mut alphas, alpha, x, row, width);
            }
            let both = colours.iter_mut().zip([red, blue]).zip(pair).zip(sizes);
            for (((out, from), which), (across, _)) in both {
                let every = every(which);
                if i64::from(y).rem_euclid(i64::from(every.1).max(1)) == 0 {
                    let x = sampled(data.left, x, every.0);
                    put(out, from, x, sampled(data.top, row, every.1), across);
                }
            }
            Ok(())
        })?;
        let [r2, g2, b2] = self.part.colours.unwrap_or(Primaries::SRGB).luma();
        let mut rows = [many(width, 0.0f32)?, many(width, 0.0f32)?];
        for (y, light) in (0..height).zip(lights.chunks_exact(width.max(1))) {
            for (((row, own), which), size) in rows.iter_mut().zip(&colours).zip(pair).zip(sizes) {
                spread(own, size, every(which), (data.left, data.top), y, row);
            }
            let start = y.saturating_mul(width);
            let mut alpha = alphas.get(start..).unwrap_or_default().iter().copied();
            let [red, blue] = &rows;
            let pixels = &mut light.iter().zip(red).zip(blue).map(|((&light, &red), &blue)| {
                let (r, b) = ((red + 1.0) * light, (blue + 1.0) * light);
                let g = (light - r * r2 - b * b2) / g2;
                [r, g, b, alpha.next().unwrap_or(1.0)]
            });
            let y = i64::from(data.top).saturating_add(i64::try_from(y).unwrap_or(i64::MAX));
            put((data.left.into(), y), pixels);
        }
        Ok(complete)
    }
}

/// How far a place is on the way from one sample to the next: which that is, which the next, and how far.
fn between(place: usize, from: i32, every: u32, count: usize) -> (usize, usize, f32) {
    let every = i64::from(every).max(1);
    let place = i64::from(from).saturating_add(i64::try_from(place).unwrap_or(i64::MAX));
    // The first sample is at the first multiple from the beginning on.
    let first = i64::from(from).saturating_add(every).saturating_sub(1).div_euclid(every);
    let last = count.saturating_sub(1);
    let (at, rest) = (place.div_euclid(every).saturating_sub(first), place.rem_euclid(every));
    #[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "a part of 1")]
    let much = rest as f32 / every as f32;
    let index = |v: i64| usize::try_from(v.max(0)).unwrap_or(0).min(last);
    (index(at), index(at.saturating_add(1)), much)
}

/// One row of colours at all pixels, from those there are.
fn spread(
    own: &[f32],
    (across, down): (usize, usize),
    every: (u32, u32),
    from: (i32, i32),
    y: usize,
    out: &mut [f32],
) {
    let (above, below, much) = between(y, from.1, every.1, down);
    let row = |which: usize| own.get(which.saturating_mul(across)..).unwrap_or_default();
    let (above, below) = (row(above), row(below));
    let at = |x: usize| {
        let (a, b) = (above.get(x).copied(), below.get(x).copied());
        let (a, b) = (a.unwrap_or(0.0), b.unwrap_or(0.0));
        a + (b - a) * much
    };
    for (x, slot) in (0..usize::MAX).zip(out) {
        let (left, right, much) = between(x, from.0, every.0, across);
        let (a, b) = (at(left), at(right));
        *slot = a + (b - a) * much;
    }
}

/// Goes through a piece's rows, and finds in each the samples of those channels that are asked for.
fn rows_of(
    block: &Block<'_>,
    (order, data): (Order, &[u8]),
    wanted: [Option<usize>; 4],
    rows: &mut Rows,
    act: &mut dyn FnMut(i32, &Rows) -> Result<(), Error>,
) -> Result<(), Error> {
    // Where the next row of each channel asked for is, when they come one after the other.
    let mut starts = [0usize; 4];
    for (start, wanted) in starts.iter_mut().zip(wanted) {
        let before = block.planes().take(wanted.unwrap_or(0));
        *start = before.fold(0, |all, own| all.saturating_add(own.len()));
    }
    let mut at = 0usize;
    for y in block.ys() {
        for (which, (channel, plane)) in
            (0..usize::MAX).zip(block.channels.iter().zip(block.planes()))
        {
            if !has(channel, y) {
                continue;
            }
            let len = plane.row();
            for ((row, start), wanted) in rows.iter_mut().zip(&mut starts).zip(wanted) {
                if wanted == Some(which) {
                    let from = if order == Order::Rows { at } else { *start };
                    *start = start.saturating_add(len);
                    let own = data.get(from..from.saturating_add(len)).unwrap_or_default();
                    samples(own, channel.kind, row);
                }
            }
            at = at.saturating_add(len);
        }
        act(y, rows)?;
    }
    Ok(())
}

/// A row of samples as numbers. (What is no number is nothing.)
fn samples(data: &[u8], kind: Kind, out: &mut [f32]) {
    match kind {
        Kind::Half => {
            for (slot, own) in out.iter_mut().zip(data.as_chunks::<2>().0) {
                *slot = from_half(u16::from_le_bytes(*own));
            }
        }
        Kind::Float => {
            for (slot, own) in out.iter_mut().zip(data.as_chunks::<4>().0) {
                *slot = f32::from_le_bytes(*own);
            }
        }
        Kind::Whole => {
            for (slot, own) in out.iter_mut().zip(data.as_chunks::<4>().0) {
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "`as` takes the nearest there is"
                )]
                let v = u32::from_le_bytes(*own) as f32;
                *slot = v;
            }
        }
    }
    for v in out.iter_mut() {
        if v.is_nan() {
            *v = 0.0;
        }
    }
}
