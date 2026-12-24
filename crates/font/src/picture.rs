//! Glyphs in colours: `COLR` with `CPAL`, `SVG `, `sbix`, and `CBDT` with `CBLC`.
//!
//! None is drawn here. What a glyph is made of is given as a file in a format others read: a PNG or JPEG as
//! the font has it, an SVG document it carries, or one written here from its layers and paints.

use crate::layout::{nth, search, word};
use crate::reader::Reader;
use crate::vary::far;
use crate::{Error, Face, Fuel, Op, push};
use paranoid_unicode::sort;
use std::fmt::Write as _;

/// The longest drawing written for one glyph, and the deepest its paints may be within each other.
const MAX_LENGTH: usize = 1 << 20;
const MAX_DEPTH: u8 = 24;
/// The most stops of a gradient.
const MAX_STOPS: usize = 256;

/// A glyph in colours.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture<'a> {
    /// A PNG or a JPEG, and the box it fills: left, bottom, right and top in font units, up from the
    /// baseline.
    Image { data: &'a [u8], frame: [f64; 4] },
    /// An SVG document the font carries, maybe compressed. The glyph is its element `glyph` and the
    /// number, in font units, down from the baseline.
    Document { data: &'a [u8], glyph: u16 },
    /// An SVG document made here, whose `viewBox` is this frame turned about: down from the baseline.
    Drawing { text: String, frame: [f64; 4], complete: bool },
}

/// The tables with glyphs in colours.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tables<'a> {
    pub(crate) colr: &'a [u8],
    pub(crate) cpal: &'a [u8],
    pub(crate) svg: &'a [u8],
    pub(crate) sbix: &'a [u8],
    pub(crate) cblc: &'a [u8],
    pub(crate) cbdt: &'a [u8],
}

fn long(table: &[u8], at: usize) -> Option<usize> {
    Reader::at(table, at).ok()?.offset().ok()
}

fn signed(table: &[u8], at: usize) -> Option<f64> {
    word(table, at).map(|v| f64::from(v.cast_signed()))
}

fn fraction(table: &[u8], at: usize) -> Option<f64> {
    signed(table, at).map(|v| v / 16384.0)
}

fn byte(table: &[u8], at: usize) -> Option<u8> {
    table.get(at).copied()
}

/// What an offset of 24 bits leads to.
fn near(table: &[u8], at: usize) -> Option<&[u8]> {
    let mut r = Reader::at(table, at).ok()?;
    let [a, b, c] = r.array::<3>().ok()?;
    let offset = usize::try_from(u32::from_be_bytes([0, a, b, c])).ok()?;
    if offset == 0 { None } else { table.get(offset..) }
}

/// The sides of a PNG or JPEG in pixels, if its first bytes say.
fn sides(data: &[u8]) -> Option<(f64, f64)> {
    let side = |at| long(data, at).and_then(|v| u32::try_from(v).ok()).map(f64::from);
    if data.starts_with(b"\x89PNG") { Some((side(16)?, side(20)?)) } else { None }
}

impl<'a> Tables<'a> {
    pub(crate) fn any(&self) -> bool {
        [self.colr, self.svg, self.sbix, self.cbdt].iter().any(|table| !table.is_empty())
    }

    /// The document of `SVG ` that has a glyph.
    fn document(&self, glyph: u16) -> Option<Picture<'a>> {
        let list = far(self.svg, 2)?;
        let count = usize::from(word(list, 0)?);
        let at = |i| nth(2, i, 12);
        let i = search(count, |i| {
            let (first, end) = (word(list, at(i))?, word(list, at(i).saturating_add(2))?);
            Some(if end < glyph {
                std::cmp::Ordering::Less
            } else if first > glyph {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            })
        })?;
        let (from, len) =
            (long(list, at(i).saturating_add(4))?, long(list, at(i).saturating_add(8))?);
        let data = list.get(from..from.checked_add(len)?)?;
        Some(Picture::Document { data, glyph })
    }

    /// The largest picture `sbix` has of a glyph.
    fn strike(&self, glyph: u16, em: f64) -> Option<Picture<'a>> {
        let table = self.sbix;
        let count = long(table, 4)?.min(64);
        let mut best: Option<(u16, &'a [u8])> = None;
        for i in 0..count {
            let Some(strike) = far(table, nth(8, i, 4)) else { continue };
            let Some(size) = word(strike, 0).filter(|&size| size > 0) else { continue };
            // (One may say it is as another is.)
            let mut own = glyph;
            for _ in 0..2 {
                let at = nth(4, own.into(), 4);
                let (from, to) = (long(strike, at), long(strike, at.saturating_add(4)));
                let data = from.zip(to).and_then(|(from, to)| strike.get(from..to));
                let Some(data) = data.filter(|data| data.len() > 8) else { break };
                if data.get(4..8) == Some(b"dupe") {
                    own = word(data, 8).unwrap_or(0);
                    continue;
                }
                if best.is_none_or(|(known, _)| size > known) {
                    best = Some((size, data));
                }
                break;
            }
        }
        let (size, own) = best?;
        let data = own.get(8..)?;
        let (width, height) = sides(data)?;
        let scale = em / f64::from(size);
        let (x, y) = (signed(own, 0)? * scale, signed(own, 2)? * scale);
        Some(Picture::Image { data, frame: [x, y, x + width * scale, y + height * scale] })
    }

    /// The largest picture `CBDT` has of a glyph.
    fn bitmap(&self, glyph: u16, em: f64) -> Option<Picture<'a>> {
        let index = self.cblc;
        let count = long(index, 4)?.min(64);
        let mut best: Option<(u8, Picture<'a>)> = None;
        for i in 0..count {
            let size = nth(8, i, 48);
            let Some(high) = byte(index, size.saturating_add(45)).filter(|&high| high > 0) else {
                continue;
            };
            if best.as_ref().is_none_or(|(known, _)| high > *known)
                && let Some(found) = self.bitmap_of(glyph, size, em / f64::from(high))
            {
                best = Some((high, found));
            }
        }
        best.map(|(_, picture)| picture)
    }

    fn bitmap_of(&self, glyph: u16, size: usize, scale: f64) -> Option<Picture<'a>> {
        let list = far(self.cblc, size)?;
        let count = long(self.cblc, size.checked_add(8)?)?;
        let i = search(count, |i| {
            let at = nth(0, i, 8);
            let (first, end) = (word(list, at)?, word(list, at.saturating_add(2))?);
            Some(if end < glyph {
                std::cmp::Ordering::Less
            } else if first > glyph {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            })
        })?;
        let first = word(list, nth(0, i, 8))?;
        let part = list.get(long(list, nth(4, i, 8))?..)?;
        let k = usize::from(glyph.checked_sub(first)?);
        let (kind, form, from) = (word(part, 0)?, word(part, 2)?, long(part, 4)?);
        let mut metrics = None;
        let at = match kind {
            1 => long(part, nth(8, k, 4))?,
            2 => {
                metrics = part.get(12..);
                long(part, 8)?.checked_mul(k)?
            }
            3 => usize::from(word(part, nth(8, k, 2))?),
            4 => {
                let count = long(part, 8)?;
                let i = search(count, |i| Some(word(part, nth(12, i, 4))?.cmp(&glyph)))?;
                usize::from(word(part, nth(14, i, 4))?)
            }
            5 => {
                metrics = part.get(12..);
                let i = search(long(part, 20)?, |i| Some(word(part, nth(24, i, 2))?.cmp(&glyph)))?;
                long(part, 8)?.checked_mul(i)?
            }
            _ => return None,
        };
        let own = self.cbdt.get(from.checked_add(at)?..)?;
        let (metrics, rest) = match form {
            17 => (own, own.get(5..)?),
            18 => (own, own.get(8..)?),
            19 => (metrics?, own),
            _ => return None,
        };
        let len = long(rest, 0)?;
        let data = rest.get(4..len.checked_add(4)?)?;
        let near = |at| byte(metrics, at).map(|v| f64::from(i8::from_be_bytes([v])));
        let (height, width) = (f64::from(byte(metrics, 0)?), f64::from(byte(metrics, 1)?));
        let (x, top) = (near(2)?, near(3)?);
        let frame = [x, top - height, x + width, top].map(|v| v * scale);
        Some(Picture::Image { data, frame })
    }

    /// A colour of the first palette, and how opaque; the letters' own for the last there may be.
    fn colour(&self, entry: u16, own: [u8; 4]) -> [u8; 4] {
        if entry == 0xFFFF {
            return own;
        }
        let read = || {
            let first = usize::from(word(self.cpal, 12)?).checked_add(entry.into())?;
            if first >= usize::from(word(self.cpal, 6)?) || entry >= word(self.cpal, 2)? {
                return None;
            }
            let all = far(self.cpal, 8)?;
            let [b, g, r, a] = Reader::at(all, nth(0, first, 4)).ok()?.array::<4>().ok()?;
            Some([r, g, b, a])
        };
        read().unwrap_or(own)
    }
}

/// A drawing being written.
struct Writer<'w> {
    face: &'w Face<'w>,
    fuel: &'w mut Fuel,
    /// The colour of the letters themselves.
    own: [u8; 4],
    text: String,
    /// The definitions so far.
    names: usize,
    /// Around all shapes: left, top, right, bottom, down from the baseline.
    frame: Option<[f64; 4]>,
    complete: bool,
}

/// A transform: x' = a·x + c·y + e, y' = b·x + d·y + f.
type Matrix = [f64; 6];

const SAME: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `inner`, and then `outer`.
#[expect(clippy::many_single_char_names, reason = "the names of a transform's parts")]
fn after(outer: Matrix, inner: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = outer;
    let [p, q, r, s, t, u] = inner;
    [
        a * p + c * q,
        b * p + d * q,
        a * r + c * s,
        b * r + d * s,
        a * t + c * u + e,
        b * t + d * u + f,
    ]
}

fn around(centre: (f64, f64), own: Matrix) -> Matrix {
    let to = [1.0, 0.0, 0.0, 1.0, centre.0, centre.1];
    let from = [1.0, 0.0, 0.0, 1.0, -centre.0, -centre.1];
    after(to, after(own, from))
}

impl Writer<'_> {
    fn write(&mut self, text: std::fmt::Arguments<'_>) -> Result<(), Error> {
        // (Room for the longest single piece, ten numbers of 330 digits, so that writing reserves
        // nothing itself.)
        self.text.try_reserve(4096).map_err(|_e| Error::OutOfMemory)?;
        let before = self.text.len();
        let _written = self.text.write_fmt(text);
        // (Numbers are what takes the time: a step for two digits.)
        self.fuel.spend_usize(self.text.len().saturating_sub(before) / 2)?;
        if self.text.len() > MAX_LENGTH { Err(Error::Exhausted) } else { Ok(()) }
    }

    fn name(&mut self) -> usize {
        self.names = self.names.saturating_add(1);
        self.names
    }

    /// Writes a glyph's outline as a path's data, and takes it into the frame.
    fn outline(&mut self, glyph: u16, at: Matrix) -> Result<(), Error> {
        let outline = match self.face.outline(glyph, self.fuel) {
            Ok(outline) => outline,
            Err(error @ (Error::Exhausted | Error::OutOfMemory)) => return Err(error),
            // (One shape that is damaged leaves the others.)
            Err(_) => {
                self.complete = false;
                return Ok(());
            }
        };
        let mut seen = |x: f64, y: f64| {
            let (px, py) = (at[0] * x + at[2] * y + at[4], at[1] * x + at[3] * y + at[5]);
            let own = [px, py, px, py];
            self.frame = Some(
                self.frame
                    .map_or(own, |f| [f[0].min(px), f[1].min(py), f[2].max(px), f[3].max(py)]),
            );
        };
        for op in &outline.ops {
            match *op {
                Op::MoveTo(p) | Op::LineTo(p) => seen(p.x, p.y),
                Op::QuadTo(a, p) => [a, p].iter().for_each(|p| seen(p.x, p.y)),
                Op::CurveTo(a, b, p) => [a, b, p].iter().for_each(|p| seen(p.x, p.y)),
                Op::Close => {}
            }
        }
        for op in outline.ops {
            match op {
                Op::MoveTo(p) => self.write(format_args!("M{} {}", p.x, p.y))?,
                Op::LineTo(p) => self.write(format_args!("L{} {}", p.x, p.y))?,
                Op::QuadTo(a, p) => self.write(format_args!("Q{} {} {} {}", a.x, a.y, p.x, p.y))?,
                Op::CurveTo(a, b, p) => {
                    self.write(format_args!("C{} {} {} {} {} {}", a.x, a.y, b.x, b.y, p.x, p.y))?;
                }
                Op::Close => self.write(format_args!("Z"))?,
            }
        }
        Ok(())
    }

    /// Writes a colour as the value of a property, with its opacity in another.
    fn colour(&mut self, name: &str, entry: u16, alpha: f64) -> Result<(), Error> {
        let [r, g, b, a] = self.face.pictures().colour(entry, self.own);
        let alpha = (f64::from(a) / 255.0 * alpha).clamp(0.0, 1.0);
        let faint = if name == "fill" { "fill-opacity" } else { "stop-opacity" };
        self.write(format_args!(" {name}='rgb({r},{g},{b})' {faint}='{alpha}'"))
    }

    /// The layers of version 0: glyphs one on the other, each of one colour.
    fn layers(&mut self, colr: &[u8], first: usize, count: usize) -> Result<Option<()>, Error> {
        let Some(all) = far(colr, 8) else { return Ok(None) };
        for i in first..first.saturating_add(count) {
            self.fuel.spend(4)?;
            let at = nth(0, i, 4);
            let (Some(glyph), Some(entry)) = (word(all, at), word(all, at.saturating_add(2)))
            else {
                break;
            };
            self.write(format_args!("<path d='"))?;
            self.outline(glyph, [1.0, 0.0, 0.0, -1.0, 0.0, 0.0])?;
            self.write(format_args!("'"))?;
            self.colour("fill", entry, 1.0)?;
            self.write(format_args!("/>"))?;
        }
        Ok(Some(()))
    }

    /// The paint of a glyph in version 1.
    fn base<'c>(&mut self, colr: &'c [u8], glyph: u16) -> Result<Option<&'c [u8]>, Error> {
        self.fuel.spend(4)?;
        let Some(list) = far(colr, 14) else { return Ok(None) };
        let find = || {
            let i = search(long(list, 0)?, |i| Some(word(list, nth(4, i, 6))?.cmp(&glyph)))?;
            far(list, nth(6, i, 6))
        };
        Ok(find())
    }

    /// Writes what a paint paints: everywhere, or, in `within`, through a glyph around it. `at` is from
    /// its own space to the drawing's.
    fn paint(
        &mut self,
        colr: &[u8],
        paint: &[u8],
        within: Option<(u16, Matrix)>,
        at: Matrix,
        depth: u8,
    ) -> Result<(), Error> {
        self.fuel.spend(4)?;
        if depth >= MAX_DEPTH {
            self.complete = false;
            return Ok(());
        }
        let deeper = depth.saturating_add(1);
        let kind = byte(paint, 0).unwrap_or(0);
        // (One that is cut short paints nothing.)
        match kind {
            1 => {
                let (Some(count), Some(first), Some(all)) =
                    (byte(paint, 1), long(paint, 2), far(colr, 18))
                else {
                    return Ok(());
                };
                for i in 0..usize::from(count) {
                    let at_list = nth(4, first.saturating_add(i), 4);
                    if let Some(layer) = far(all, at_list) {
                        self.paint(colr, layer, within, at, deeper)?;
                    }
                }
                Ok(())
            }
            2..=9 => self.fill(paint, kind, within, at),
            10 => {
                let (Some(inner), Some(glyph)) = (near(paint, 1), word(paint, 4)) else {
                    return Ok(());
                };
                if let Some((around, to)) = within {
                    // A glyph seen through another: cut by both.
                    let name = self.name();
                    self.write(format_args!("<clipPath id='c{name}'><path d='"))?;
                    self.outline(around, to)?;
                    self.transform("' transform", to)?;
                    self.write(format_args!("/></clipPath><g clip-path='url(#c{name})'>"))?;
                    self.paint(colr, inner, Some((glyph, at)), at, deeper)?;
                    return self.write(format_args!("</g>"));
                }
                self.paint(colr, inner, Some((glyph, at)), at, deeper)
            }
            11 => {
                let Some(glyph) = word(paint, 1) else { return Ok(()) };
                match self.base(colr, glyph)? {
                    Some(other) => self.paint(colr, other, within, at, deeper),
                    None => Ok(()),
                }
            }
            12..=31 => {
                let Some(inner) = near(paint, 1) else { return Ok(()) };
                let Some(own) = moved(paint, kind) else { return Ok(()) };
                self.paint(colr, inner, within, after(at, own), deeper)
            }
            32 => {
                let (Some(source), Some(mode), Some(under)) =
                    (near(paint, 1), byte(paint, 4), near(paint, 5))
                else {
                    return Ok(());
                };
                self.compose(colr, (source, under), mode, within, at, deeper)
            }
            _ => Ok(()),
        }
    }

    /// Writes ` name='matrix(…)'`; `name` may begin with what ends the last attribute.
    fn transform(&mut self, name: &str, by: Matrix) -> Result<(), Error> {
        self.write(format_args!(
            "{name}='matrix({} {} {} {} {} {})'",
            by[0], by[1], by[2], by[3], by[4], by[5]
        ))
    }

    /// Writes one glyph filled with a colour or a gradient.
    fn fill(
        &mut self,
        paint: &[u8],
        kind: u8,
        within: Option<(u16, Matrix)>,
        at: Matrix,
    ) -> Result<(), Error> {
        // (Over everything, a paint has no end; no font seen has one so.)
        let Some((glyph, to)) = within else {
            self.complete = false;
            return Ok(());
        };
        let mut solid = None;
        let mut name = 0;
        if kind <= 3 {
            solid = word(paint, 1).zip(fraction(paint, 3));
        } else {
            name = self.name();
            if !self.gradient(paint, kind, name, to, at)? {
                return Ok(());
            }
        }
        self.write(format_args!("<path d='"))?;
        self.outline(glyph, to)?;
        self.transform("' transform", to)?;
        match solid {
            Some((entry, alpha)) => self.colour("fill", entry, alpha)?,
            None if kind <= 3 => self.write(format_args!(" fill='none'"))?,
            None => self.write(format_args!(" fill='url(#g{name})'"))?,
        }
        self.write(format_args!("/>"))
    }

    /// Writes a gradient in the space `at`, for a shape in the space `to`.
    fn gradient(
        &mut self,
        paint: &[u8],
        kind: u8,
        name: usize,
        to: Matrix,
        at: Matrix,
    ) -> Result<bool, Error> {
        let Some(line) = near(paint, 1) else { return Ok(false) };
        let (Some(extend), Some(count)) = (byte(line, 0), word(line, 1)) else { return Ok(false) };
        let size = if kind % 2 == 1 { 10 } else { 6 };
        let mut stops: Vec<(f64, usize, u16, f64)> = Vec::new();
        for i in 0..usize::from(count).min(MAX_STOPS) {
            self.fuel.spend(2)?;
            let from = nth(3, i, size);
            let stop = || {
                let more = |by| from.checked_add(by);
                Some((fraction(line, from)?, word(line, more(2)?)?, fraction(line, more(4)?)?))
            };
            let Some(stop) = stop() else { break };
            push(&mut stops, (stop.0, i, stop.1, stop.2))?;
        }
        // (In their order, those of one place as they come.)
        sort(&mut stops, |a, b| a.0 < b.0 || (a.0 <= b.0 && a.1 <= b.1));
        let (Some(&(low, ..)), Some(&(high, ..))) = (stops.first(), stops.last()) else {
            return Ok(false);
        };
        // From the first stop to the last, wherever they are.
        let long = if high > low { high - low } else { 1.0 };
        let number = |i: usize| signed(paint, nth(4, i, 2)).unwrap_or(0.0);
        let along = |a: f64, b: f64, t: f64| a + (b - a) * t;
        // (The gradient's space, as the shape's own sees it.)
        let Some(own) = inverse(to).map(|back| after(back, at)) else { return Ok(false) };
        let spread = match extend {
            1 => "repeat",
            2 => "reflect",
            _ => "pad",
        };
        match kind {
            4 | 5 => {
                let (x0, y0, x1, y1) = (number(0), number(1), number(2), number(3));
                let (px, py) = (number(4) - x0, number(5) - y0);
                // The line is at right angles to that from the first point to the third.
                let across = px * px + py * py;
                if across == 0.0 {
                    return Ok(false);
                }
                let t = ((x1 - x0) * px + (y1 - y0) * py) / across;
                let (x1, y1) = (x1 - t * px, y1 - t * py);
                let end = low + long;
                self.write(format_args!(
                    "<linearGradient id='g{name}' x1='{}' y1='{}' x2='{}' y2='{}'",
                    along(x0, x1, low),
                    along(y0, y1, low),
                    along(x0, x1, end),
                    along(y0, y1, end),
                ))?;
            }
            6 | 7 => {
                let (x0, y0, x1, y1) = (number(0), number(1), number(3), number(4));
                let radius = |i: usize| word(paint, nth(4, i, 2)).map_or(0.0, f64::from);
                let (r0, r1, end) = (radius(2), radius(5), low + long);
                self.write(format_args!(
                    "<radialGradient id='g{name}' fx='{}' fy='{}' fr='{}' cx='{}' cy='{}' r='{}'",
                    along(x0, x1, low),
                    along(y0, y1, low),
                    along(r0, r1, low).max(0.0),
                    along(x0, x1, end),
                    along(y0, y1, end),
                    along(r0, r1, end).max(0.0),
                ))?;
            }
            _ => {
                // Round a point, from one angle to another, in whole turns: an element of our own, which
                // paranoid-svg knows and SVG does not.
                let turns = |at| fraction(paint, at).map(|v| f64::midpoint(v, 1.0));
                let (Some(from), Some(to)) = (turns(8), turns(10)) else { return Ok(false) };
                self.write(format_args!(
                    "<sweepGradient id='g{name}' cx='{}' cy='{}' x1='{}' x2='{}'",
                    number(0),
                    number(1),
                    along(from, to, low),
                    along(from, to, low + long),
                ))?;
            }
        }
        self.write(format_args!(" gradientUnits='userSpaceOnUse' spreadMethod='{spread}'"))?;
        self.transform(" gradientTransform", own)?;
        self.write(format_args!(">"))?;
        for (offset, _, entry, alpha) in stops {
            self.write(format_args!("<stop offset='{}'", (offset - low) / long))?;
            self.colour("stop-color", entry, alpha)?;
            self.write(format_args!("/>"))?;
        }
        let end = match kind {
            4 | 5 => "linearGradient",
            6 | 7 => "radialGradient",
            _ => "sweepGradient",
        };
        self.write(format_args!("</{end}>"))?;
        Ok(true)
    }

    /// Writes two paints put together.
    fn compose(
        &mut self,
        colr: &[u8],
        (source, under): (&[u8], &[u8]),
        mode: u8,
        within: Option<(u16, Matrix)>,
        at: Matrix,
        depth: u8,
    ) -> Result<(), Error> {
        // CSS's names for `COLR`'s modes from 12 on, in its order.
        const BLENDS: [&str; 16] = [
            "plus-lighter",
            "screen",
            "overlay",
            "darken",
            "lighten",
            "color-dodge",
            "color-burn",
            "hard-light",
            "soft-light",
            "difference",
            "exclusion",
            "multiply",
            "hue",
            "saturation",
            "color",
            "luminosity",
        ];
        let blend = mode.checked_sub(12).and_then(|i| BLENDS.get(usize::from(i)));
        // Each part: what is painted, through what, and whether where that is or where it is not.
        let parts: &[(bool, Option<(bool, bool)>)] = match mode {
            1 => &[(true, None)],
            2 => &[(false, None)],
            4 => &[(true, None), (false, None)],
            5 => &[(true, Some((false, true)))],
            6 => &[(false, Some((true, true)))],
            7 => &[(true, Some((false, false)))],
            8 => &[(false, Some((true, false)))],
            9 => &[(false, None), (true, Some((false, true)))],
            10 => &[(true, None), (false, Some((true, true)))],
            11 => &[(true, Some((false, false))), (false, Some((true, false)))],
            3 | 12..=27 => &[(false, None), (true, None)],
            _ => return Ok(()),
        };
        self.write(format_args!("<g style='isolation:isolate'>"))?;
        for (i, &(top, through)) in (0..usize::MAX).zip(parts) {
            let pick = |top: bool| if top { source } else { under };
            if let Some((other, inside)) = through {
                let name = self.name();
                self.write(format_args!(
                    "<mask id='m{name}' maskUnits='userSpaceOnUse' x='-99999' y='-99999' width='199998' height='199998' mask-type='{}'>",
                    if inside { "alpha" } else { "luminance" },
                ))?;
                if !inside {
                    // White, and black where the other is.
                    self.write(format_args!(
                        "<rect x='-99999' y='-99999' width='199998' height='199998' fill='#fff'/><g filter='brightness(0)'>"
                    ))?;
                }
                self.paint(colr, pick(other), within, at, depth)?;
                self.write(format_args!(
                    "{}</mask><g mask='url(#m{name})'>",
                    if inside { "" } else { "</g>" }
                ))?;
            } else if let Some(blend) = blend.filter(|_| i == 1) {
                self.write(format_args!("<g style='mix-blend-mode:{blend}'>"))?;
            } else {
                self.write(format_args!("<g>"))?;
            }
            self.paint(colr, pick(top), within, at, depth)?;
            self.write(format_args!("</g>"))?;
        }
        self.write(format_args!("</g>"))
    }
}

/// The transform of a paint that moves another: kinds 12 to 31, each even one followed by the same with
/// variation, which is not looked at.
fn moved(paint: &[u8], kind: u8) -> Option<Matrix> {
    let whole = |i: usize| signed(paint, nth(4, i, 2));
    let part = |i: usize| fraction(paint, nth(4, i, 2));
    let turn = |v: f64| (v * 180.0).to_radians();
    let turned = |v: f64| {
        let (sin, cos) = turn(v).sin_cos();
        [cos, sin, -sin, cos, 0.0, 0.0]
    };
    let slanted = |x: f64, y: f64| [1.0, turn(y).tan(), -turn(x).tan(), 1.0, 0.0, 0.0];
    let scaled = |x: f64, y: f64| [x, 0.0, 0.0, y, 0.0, 0.0];
    Some(match kind {
        12 | 13 => {
            let table = near(paint, 4)?;
            let of = |i: usize| {
                let v = Reader::at(table, nth(0, i, 4)).ok()?.u32_be().ok()?;
                Some(f64::from(v.cast_signed()) / 65536.0)
            };
            [of(0)?, of(1)?, of(2)?, of(3)?, of(4)?, of(5)?]
        }
        14 | 15 => [1.0, 0.0, 0.0, 1.0, whole(0)?, whole(1)?],
        16 | 17 => scaled(part(0)?, part(1)?),
        18 | 19 => around((whole(2)?, whole(3)?), scaled(part(0)?, part(1)?)),
        20 | 21 => scaled(part(0)?, part(0)?),
        22 | 23 => around((whole(1)?, whole(2)?), scaled(part(0)?, part(0)?)),
        24 | 25 => turned(part(0)?),
        26 | 27 => around((whole(1)?, whole(2)?), turned(part(0)?)),
        28 | 29 => slanted(part(0)?, part(1)?),
        30 | 31 => around((whole(2)?, whole(3)?), slanted(part(0)?, part(1)?)),
        _ => return None,
    })
}

#[expect(clippy::many_single_char_names, reason = "the names of a transform's parts")]
fn inverse([a, b, c, d, e, f]: Matrix) -> Option<Matrix> {
    let area = a * d - b * c;
    let own =
        [d / area, -b / area, -c / area, a / area, (c * f - d * e) / area, (b * e - a * f) / area];
    own.iter().all(|v| v.is_finite()).then_some(own)
}

impl<'a> Face<'a> {
    /// A glyph in colours, if it has any; `own` is the letters' colour, which parts of it may take.
    ///
    /// # Errors
    /// [`Error::Exhausted`], [`Error::OutOfMemory`].
    pub fn picture(
        &self,
        glyph: u16,
        own: [u8; 4],
        fuel: &mut Fuel,
    ) -> Result<Option<Picture<'a>>, Error> {
        let tables = self.pictures();
        fuel.spend(16)?;
        let em = f64::from(self.units_per_em());
        if let Some(drawing) = self.colours(tables.colr, glyph, own, fuel)? {
            return Ok(Some(drawing));
        }
        let found = tables.document(glyph).or_else(|| tables.strike(glyph, em));
        Ok(found.or_else(|| tables.bitmap(glyph, em)))
    }

    /// The drawing of a glyph of `COLR`.
    fn colours(
        &self,
        colr: &[u8],
        glyph: u16,
        own: [u8; 4],
        fuel: &mut Fuel,
    ) -> Result<Option<Picture<'a>>, Error> {
        let mut writer = Writer {
            face: self,
            fuel,
            own,
            text: String::new(),
            names: 0,
            frame: None,
            complete: true,
        };
        let new = word(colr, 0).is_some_and(|version| version >= 1);
        let paint = if new { writer.base(colr, glyph)? } else { None };
        if let Some(paint) = paint {
            // (Fonts go up, drawings down.)
            writer.paint(colr, paint, None, after([1.0, 0.0, 0.0, -1.0, 0.0, 0.0], SAME), 0)?;
        } else {
            let find = || {
                let (count, all) = (usize::from(word(colr, 2)?), far(colr, 4)?);
                let i = search(count, |i| Some(word(all, nth(0, i, 6))?.cmp(&glyph)))?;
                let at = nth(0, i, 6);
                let of = |by| word(all, at.saturating_add(by)).map(usize::from);
                Some((of(2)?, of(4)?))
            };
            let Some((first, count)) = find() else { return Ok(None) };
            // (`transform`s turn them the same way, one path at a time.)
            writer.write(format_args!("<g transform='matrix(1 0 0 -1 0 0)'>"))?;
            if writer.layers(colr, first, count)?.is_none() {
                return Ok(None);
            }
            writer.write(format_args!("</g>"))?;
        }
        let Writer { text: inside, frame, complete, .. } = writer;
        let Some([left, top, right, bottom]) = frame else {
            // Nothing in it is seen.
            let text = String::new();
            return Ok(Some(Picture::Drawing { text, frame: [0.0; 4], complete }));
        };
        let (width, height) = (right - left, bottom - top);
        let mut text = String::new();
        text.try_reserve(inside.len().saturating_add(4096)).map_err(|_e| Error::OutOfMemory)?;
        let _written = write!(
            text,
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='{left} {top} {width} {height}'>",
        );
        text.push_str(&inside);
        text.push_str("</svg>");
        Ok(Some(Picture::Drawing { text, frame: [left, -bottom, right, -top], complete }))
    }
}
