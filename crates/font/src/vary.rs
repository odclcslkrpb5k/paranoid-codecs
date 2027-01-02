//! Fonts of many forms (`fvar`, `avar`, `gvar`, `HVAR`): what becomes of points and widths at one place
//! between the forms a font has.

use crate::layout::{nth, word};
use crate::reader::Reader;
use crate::{Error, Fuel, push, reserved};

/// The most axes a font may have here.
const MAX_AXES: usize = 64;
/// The most bends of an axis that are looked at: fonts have some ten.
const MAX_BENDS: usize = 1 << 10;
/// How many numbers of a row of a store are one unit of work,
const ROW_PER_UNIT: usize = 8;
/// and how many axes of a region.
const AXES_PER_UNIT: usize = 4;

/// A font's tables of variation.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tables<'a> {
    pub(crate) fvar: &'a [u8],
    pub(crate) avar: &'a [u8],
    pub(crate) gvar: &'a [u8],
    pub(crate) hvar: &'a [u8],
}

/// A number of 16 bits, 14 of them after the point.
fn small(table: &[u8], at: usize) -> Option<f64> {
    word(table, at).map(|v| f64::from(v.cast_signed()) / 16384.0)
}

/// One of 32 bits, 16 after the point.
fn fixed(table: &[u8], at: usize) -> Option<f64> {
    let v = Reader::at(table, at).ok()?.u32_be().ok()?;
    Some(f64::from(v.cast_signed()) / 65536.0)
}

/// What the offset of 32 bits at `at` leads to.
pub(crate) fn far(table: &[u8], at: usize) -> Option<&[u8]> {
    let offset = Reader::at(table, at).ok()?.offset().ok()?;
    if offset == 0 { None } else { table.get(offset..) }
}

/// Where a font stands on each of its axes, from -1 to 1, for some settings; those not said stand where
/// the font has them by itself. Nothing if it has no axes.
pub(crate) fn place(tables: &Tables<'_>, settings: &[([u8; 4], f64)]) -> Result<Vec<f64>, Error> {
    let mut out = Vec::new();
    let fvar = tables.fvar;
    let (Some(from), Some(count), Some(size)) = (word(fvar, 4), word(fvar, 8), word(fvar, 10))
    else {
        return Ok(out);
    };
    // The segments of `avar` for each axis, one after the other.
    let mut bent = 8usize;
    for i in 0..usize::from(count).min(MAX_AXES) {
        let axis = nth(from.into(), i, size.into());
        let at = |k: usize| fixed(fvar, axis.saturating_add(k));
        let (Some(least), Some(own), Some(most)) = (at(4), at(8), at(12)) else { break };
        let tag = fvar.get(axis..).and_then(|axis| axis.first_chunk::<4>());
        let said = settings.iter().rev().find(|setting| Some(&setting.0) == tag);
        let v = said.map_or(own, |setting| setting.1).max(least).min(most);
        let v = if v < own && own > least {
            (v - own) / (own - least)
        } else if v > own && most > own {
            (v - own) / (most - own)
        } else {
            0.0
        };
        // (As the format has it: so many parts and no finer.)
        let whole = |v: f64| (v * 16384.0).round() / 16384.0;
        push(&mut out, whole(bend(tables.avar, &mut bent, whole(v))))?;
    }
    Ok(out)
}

/// Bends a place on an axis as the segments at `at` say, and moves on to the next axis's.
fn bend(avar: &[u8], at: &mut usize, v: f64) -> f64 {
    let Some(count) = word(avar, *at).map(usize::from) else { return v };
    let from = at.saturating_add(2);
    *at = nth(from, count, 4);
    let mut last: Option<(f64, f64)> = None;
    for i in 0..count.min(MAX_BENDS) {
        let k = nth(from, i, 4);
        let (Some(a), Some(b)) = (small(avar, k), small(avar, k.saturating_add(2))) else { break };
        if v <= a {
            return match last {
                Some((a0, b0)) if a > a0 => b0 + (v - a0) / (a - a0) * (b - b0),
                _ => v - a + b,
            };
        }
        last = Some((a, b));
    }
    last.map_or(v, |(a, b)| v - a + b)
}

/// How much of a form counts at a place: along one axis, from where it begins to its peak to where it
/// ends.
fn share(at: f64, start: f64, peak: f64, end: f64) -> f64 {
    if peak == 0.0
        || (at - peak).abs() < 1e-9
        || start > peak
        || peak > end
        || (start < 0.0 && end > 0.0)
    {
        return 1.0;
    }
    if at <= start || at >= end {
        0.0
    } else if at < peak {
        (at - start) / (peak - start)
    } else {
        (end - at) / (end - peak)
    }
}

/// How much wider a glyph is at a place, if `HVAR` says; `None` when there is none, or the fuel ran out.
pub(crate) fn wider(hvar: &[u8], glyph: u16, place: &[f64], fuel: &mut Fuel) -> Option<f64> {
    let store = far(hvar, 4)?;
    // Which row of which part: by the glyph's number, or by a map.
    let (mut outer, mut inner) = (0usize, usize::from(glyph));
    if let Some(map) = far(hvar, 8) {
        let mut r = Reader::new(map);
        let (format, how) = (r.u8().ok()?, usize::from(r.u8().ok()?));
        let count = if format == 0 { usize::from(r.u16_be().ok()?) } else { r.offset().ok()? };
        let size = (how.wrapping_shr(4) & 3).saturating_add(1);
        let bits = (how & 0xF).saturating_add(1);
        let i = usize::from(glyph).min(count.checked_sub(1)?);
        r.skip(i.checked_mul(size)?).ok()?;
        let entry = r.take(size).ok()?;
        let entry = entry.iter().fold(0usize, |v, &b| v.wrapping_shl(8) | usize::from(b));
        let shift = u32::try_from(bits).ok()?;
        (outer, inner) = (entry.wrapping_shr(shift), entry & !(usize::MAX.wrapping_shl(shift)));
    }
    from_store(store, (outer, inner), place, fuel)
}

/// What a store of variation says for one of its rows at a place; `None` when it says nothing, or the fuel ran out (which is then
/// empty: whatever comes next fails).
pub(crate) fn from_store(
    store: &[u8],
    (outer, inner): (usize, usize),
    place: &[f64],
    fuel: &mut Fuel,
) -> Option<f64> {
    let regions = far(store, 2)?;
    if outer >= usize::from(word(store, 6)?) {
        return None;
    }
    let part = far(store, nth(8, outer, 4))?;
    let (items, words, count) = (word(part, 0)?, word(part, 2)?, usize::from(word(part, 4)?));
    let (long, words) = (words & 0x8000 != 0, usize::from(words & 0x7FFF));
    if inner >= usize::from(items) || words > count {
        return Some(0.0);
    }
    let (wide, narrow) = if long { (4usize, 2usize) } else { (2, 1) };
    let row =
        words.checked_mul(wide)?.checked_add(count.checked_sub(words)?.checked_mul(narrow)?)?;
    let mut r = Reader::at(part, nth(nth(6, count, 2), inner, row)).ok()?;
    let axes = usize::from(word(regions, 0)?);
    // (A row may be as long as the table, and each glyph may ask for it again.)
    fuel.spend_usize((count / ROW_PER_UNIT).saturating_add(1)).ok()?;
    let region_work = (axes.min(place.len()) / AXES_PER_UNIT).saturating_add(1);
    let mut sum = 0.0;
    for k in 0..count {
        let delta = match (long, k < words) {
            (true, true) => f64::from(r.u32_be().ok()?.cast_signed()),
            (true, false) | (false, true) => f64::from(r.i16_be().ok()?),
            (false, false) => f64::from(i8::from_be_bytes([r.u8().ok()?])),
        };
        let region = usize::from(word(part, nth(6, k, 2))?);
        if delta != 0.0 && region < usize::from(word(regions, 2)?) {
            fuel.spend_usize(region_work).ok()?;
            let from = nth(4, region, axes.checked_mul(6)?);
            let mut own = 1.0;
            for (axis, &at) in (0..axes).zip(place) {
                let from = nth(from, axis, 6);
                let part = |k: usize| small(regions, from.saturating_add(k));
                own *= share(at, part(0)?, part(2)?, part(4)?);
            }
            sum += own * delta;
        }
    }
    Some(sum)
}

/// Numbers of points, packed: `None` for all of them.
fn numbers(r: &mut Reader<'_>, fuel: &mut Fuel) -> Result<Option<Vec<u16>>, Error> {
    let first = r.u8()?;
    let count = if first & 0x80 == 0 {
        usize::from(first)
    } else {
        usize::from(first & 0x7F).wrapping_shl(8) | usize::from(r.u8()?)
    };
    if count == 0 {
        return Ok(None);
    }
    fuel.spend_usize(count)?;
    let mut out = reserved(count)?;
    let mut at = 0u16;
    while out.len() < count {
        // (A run may go on past the last that is wanted.)
        fuel.spend(2)?;
        let how = r.u8()?;
        for _ in 0..=(how & 0x7F) {
            let step = if how & 0x80 == 0 { u16::from(r.u8()?) } else { r.u16_be()? };
            at = at.wrapping_add(step);
            if out.len() < count {
                out.push(at);
            }
        }
    }
    Ok(Some(out))
}

/// `count` packed numbers.
fn changes(r: &mut Reader<'_>, count: usize, fuel: &mut Fuel) -> Result<Vec<f64>, Error> {
    fuel.spend_usize(count)?;
    let mut out = reserved(count)?;
    while out.len() < count {
        fuel.spend(1)?;
        let how = r.u8()?;
        for _ in 0..=(how & 0x3F) {
            let v = match how & 0xC0 {
                0x80 => 0.0,
                0x40 => f64::from(r.i16_be()?),
                0 => f64::from(i8::from_be_bytes([r.u8()?])),
                _ => f64::from(r.u32_be()?.cast_signed()),
            };
            if out.len() < count {
                out.push(v);
            }
        }
    }
    Ok(out)
}

/// A font at one place on its axes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Vary<'v> {
    pub(crate) gvar: &'v [u8],
    pub(crate) place: &'v [f64],
}

impl Vary<'_> {
    /// Whether anything of a glyph is moved.
    pub(crate) fn moves(&self, glyph: u16) -> bool {
        self.data(glyph).is_some()
    }

    fn data(&self, glyph: u16) -> Option<(&[u8], usize)> {
        let table = self.gvar;
        let axes = usize::from(word(table, 4)?);
        if glyph >= word(table, 12)? || axes != self.place.len() {
            return None;
        }
        let at = |i: usize| -> Option<usize> {
            if word(table, 14)? & 1 == 0 {
                Some(usize::from(word(table, nth(20, i, 2))?).saturating_mul(2))
            } else {
                Reader::at(table, nth(20, i, 4)).ok()?.offset().ok()
            }
        };
        let (from, to) = (at(glyph.into())?, at(usize::from(glyph).saturating_add(1))?);
        let all = far(table, 16)?;
        let own = all.get(from..to).filter(|own| !own.is_empty())?;
        Some((own, axes))
    }

    /// Moves a glyph's points to where they are at this place: `ends` are the last of each contour, and
    /// points past the last contour (what a glyph is wide) are moved only if they are named.
    pub(crate) fn move_points(
        &self,
        glyph: u16,
        points: &mut [(f64, f64)],
        ends: &[usize],
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        let Some((data, axes)) = self.data(glyph) else { return Ok(()) };
        let mut head = Reader::new(data);
        let (count, from) = (head.u16_be()?, usize::from(head.u16_be()?));
        // (The lower 12 bits are how many there are.)
        if count.trailing_zeros() >= 12 {
            return Ok(());
        }
        let mut own = reserved(points.len())?;
        own.extend_from_slice(points);
        let mut body = Reader::at(data, from)?;
        let shared = if count & 0x8000 != 0 { numbers(&mut body, fuel)? } else { None };
        // How far each point is moved by one form, and whether the form says so itself.
        let mut moved: Vec<(f64, f64)> = reserved(points.len())?;
        let mut told: Vec<bool> = reserved(points.len())?;
        for _ in 0..count & 0x0FFF {
            // (Each has up to five lists of its own.)
            fuel.spend(8)?;
            let (size, how) = (usize::from(head.u16_be()?), head.u16_be()?);
            let mut part = Reader::new(body.take(size)?);
            let mut row = |has: bool| -> Result<Option<&[u8]>, Error> {
                if has { head.take(axes.saturating_mul(2)).map(Some) } else { Ok(None) }
            };
            let peak = row(how & 0x8000 != 0)?;
            let (start, end) = (row(how & 0x4000 != 0)?, row(how & 0x4000 != 0)?);
            let known = far(self.gvar, 8).and_then(|all| {
                all.get(nth(0, usize::from(how & 0x0FFF), axes.saturating_mul(2))..)
            });
            let Some(peak) = peak.or(known) else { continue };
            fuel.spend_usize(axes)?;
            let mut by = 1.0;
            for (axis, &at) in (0..axes).zip(self.place) {
                let of = |row: &[u8]| small(row, nth(0, axis, 2)).unwrap_or(0.0);
                let top = of(peak);
                let (low, high) = match (start, end) {
                    (Some(start), Some(end)) => (of(start), of(end)),
                    _ => (top.min(0.0), top.max(0.0)),
                };
                // (Without a beginning and end of its own a form goes on past its peak.)
                by *= if start.is_none()
                    && top != 0.0
                    && (at - top) * top.signum() >= 0.0
                    && at * top > 0.0
                {
                    1.0
                } else {
                    share(at, low, top, high)
                };
            }
            if by == 0.0 {
                continue;
            }
            let private = if how & 0x2000 != 0 { Some(numbers(&mut part, fuel)?) } else { None };
            let names = private.as_ref().unwrap_or(&shared).as_deref();
            let count = names.map_or(points.len(), <[u16]>::len);
            let (xs, ys) = (changes(&mut part, count, fuel)?, changes(&mut part, count, fuel)?);
            fuel.spend_usize(points.len())?;
            moved.clear();
            moved.resize(points.len(), (0.0, 0.0));
            if let Some(names) = names {
                told.clear();
                told.resize(points.len(), false);
                for ((&i, &x), &y) in names.iter().zip(&xs).zip(&ys) {
                    let i = usize::from(i);
                    if let (Some(slot), Some(told)) = (moved.get_mut(i), told.get_mut(i)) {
                        (*slot, *told) = ((x, y), true);
                    }
                }
                let mut first = 0usize;
                for &last in ends {
                    follow_the_told(&own, &mut moved, &told, first, last);
                    first = last.saturating_add(1);
                }
            } else {
                for ((slot, &x), &y) in moved.iter_mut().zip(&xs).zip(&ys) {
                    *slot = (x, y);
                }
            }
            for (point, moved) in points.iter_mut().zip(&moved) {
                *point = (point.0 + by * moved.0, point.1 + by * moved.1);
            }
        }
        Ok(())
    }
}

/// Moves the points of a contour that a form does not name as those named on either side of them are.
fn follow_the_told(
    own: &[(f64, f64)],
    moved: &mut [(f64, f64)],
    told: &[bool],
    first: usize,
    last: usize,
) {
    let named = |i: usize| told.get(i).copied().unwrap_or(false);
    let Some(begin) = (first..=last).find(|&i| named(i)) else { return };
    let after = |i: usize| if i >= last { first } else { i.saturating_add(1) };
    let at = |of: &[(f64, f64)], i: usize| of.get(i).copied().unwrap_or_default();
    // From one that is named to the next, all the way round.
    let mut from = begin;
    loop {
        let mut to = after(from);
        while !named(to) {
            to = after(to);
        }
        let (a, b) = (at(own, from), at(own, to));
        let (da, db) = (at(moved, from), at(moved, to));
        let mut i = after(from);
        while i != to {
            let p = at(own, i);
            let one = |p: f64, a: f64, b: f64, da: f64, db: f64| {
                let (a, b, da, db) = if a <= b { (a, b, da, db) } else { (b, a, db, da) };
                if a >= b {
                    // (Both stand in one place: moved alike, it goes with them.)
                    if (da - db).abs() < f64::EPSILON { da } else { 0.0 }
                } else if p <= a {
                    da
                } else if p >= b {
                    db
                } else {
                    da + (p - a) / (b - a) * (db - da)
                }
            };
            if let Some(slot) = moved.get_mut(i) {
                *slot = (one(p.0, a.0, b.0, da.0, db.0), one(p.1, a.1, b.1, da.1, db.1));
            }
            i = after(i);
        }
        from = to;
        if from == begin {
            return;
        }
    }
}
