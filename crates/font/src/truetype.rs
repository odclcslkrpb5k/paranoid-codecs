//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce/crates/font/src/truetype.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md).
//!
//! TrueType fonts (`glyf` outlines): the tables a renderer needs, read from hostile data.
//!
//! A font is checked once, when it is parsed: the tables it needs must exist and lie inside the
//! data. Glyphs are read on demand, each under the caller's [`Fuel`]; a composite glyph's
//! components nest at most [`MAX_COMPOSITE_DEPTH`] deep, so a glyph that includes itself ends
//! there. Hinting instructions are skipped, never run.

use crate::reader::Reader;
use crate::vary::Vary;
use crate::{Error, Fuel, Op, Outline, Point, push, reserved};

/// Units of work to look for a glyph and make room for it, beside its points.
const GLYPH_FUEL: u64 = 8;

/// How deep composite glyphs may nest. Real fonts use one or two levels (an accented letter is a
/// base and an accent); a cycle is caught here.
pub const MAX_COMPOSITE_DEPTH: u32 = 8;

/// Points in one glyph, composites included: the most `maxp` allows any glyph (16 bits).
const MAX_POINTS: usize = 65_535;

// `glyf` simple-glyph flags (OpenType spec, "glyf" table).
const ON_CURVE: u8 = 0x01;
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const REPEAT: u8 = 0x08;
const X_SAME_OR_POSITIVE: u8 = 0x10;
const Y_SAME_OR_POSITIVE: u8 = 0x20;

// Composite-glyph flags.
const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
const ARGS_ARE_XY_VALUES: u16 = 0x0002;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;

/// The sfnt versions of a TrueType font: 1.0 and Apple's `true`.
const VERSION_1: u32 = 0x0001_0000;
const VERSION_TRUE: u32 = u32::from_be_bytes(*b"true");

/// A table's place in the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Span {
    pub(crate) offset: usize,
    pub(crate) len: usize,
}

/// A font's tables by their tags.
#[derive(Debug, Clone)]
pub(crate) struct Tables(Vec<([u8; 4], Span)>);

impl Tables {
    /// Reads the directory at `start`.
    pub(crate) fn read(data: &[u8], start: usize) -> Result<Self, Error> {
        let mut r = Reader::at(data, start)?;
        r.skip(4)?;
        let count = r.u16_be()?;
        r.skip(6)?;
        let mut tables = Vec::new();
        for _ in 0..count {
            let tag = r.array::<4>()?;
            r.skip(4)?;
            let (offset, len) = (r.offset()?, r.offset()?);
            push(&mut tables, (tag, Span { offset, len }))?;
        }
        Ok(Self(tables))
    }

    /// Where the table `tag` is, if it is there and within the data.
    pub(crate) fn get(&self, data: &[u8], tag: [u8; 4]) -> Option<Span> {
        let span = self.0.iter().find(|(known, _)| *known == tag)?.1;
        slice(data, span).ok().map(|_| span)
    }

    /// The bytes of the table `tag`; none if it is not there.
    pub(crate) fn bytes<'d>(&self, data: &'d [u8], tag: [u8; 4]) -> &'d [u8] {
        self.get(data, tag).and_then(|span| slice(data, span).ok()).unwrap_or_default()
    }
}

/// A character map the font has, by platform and encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmapKind {
    /// Platform 3, encoding 1: Unicode BMP.
    WindowsUnicode,
    /// Platform 3, encoding 0: symbol fonts, codes 0xF000–0xF0FF (or 0x00–0xFF).
    WindowsSymbol,
    /// Platform 1, encoding 0: Mac Roman codes.
    MacRoman,
    /// Platform 0 (any encoding), or platform 3 encoding 10: Unicode.
    Unicode,
}

/// A parsed TrueType font over its bytes `D` (a slice, or owned bytes).
#[derive(Debug, Clone)]
pub struct Font<D> {
    data: D,
    glyf: Span,
    loca: Span,
    long_offsets: bool,
    glyphs: u16,
    units_per_em: u16,
    hmtx: Span,
    long_metrics: u16,
    cmaps: Vec<(CmapKind, Span)>,
}

/// The `len` bytes at `offset` of `data`, or [`Error::Truncated`].
fn slice(data: &[u8], span: Span) -> Result<&[u8], Error> {
    let end = span.offset.checked_add(span.len).ok_or(Error::Truncated)?;
    data.get(span.offset..end).ok_or(Error::Truncated)
}

/// A 2.14 fixed-point number.
fn f2dot14(r: &mut Reader<'_>) -> Result<f64, Error> {
    Ok(f64::from(r.i16_be()?) / 16384.0)
}

impl<D: AsRef<[u8]>> Font<D> {
    /// Parses the table directory and the tables a renderer needs.
    ///
    /// # Errors
    /// [`Error::Unsupported`] for a CFF-flavoured or collection font; [`Error::Malformed`] or
    /// [`Error::Truncated`] when a needed table is missing or lies outside the data.
    pub fn parse(data: D) -> Result<Self, Error> {
        let version = Reader::new(data.as_ref()).u32_be()?;
        if version != VERSION_1 && version != VERSION_TRUE {
            return Err(Error::Unsupported);
        }
        let tables = Tables::read(data.as_ref(), 0)?;
        Self::with(data, &tables, true)
    }

    /// Reads a font whose tables are found; its outlines may be elsewhere than in `glyf`.
    pub(crate) fn with(data: D, tables: &Tables, needs_glyf: bool) -> Result<Self, Error> {
        let bytes = data.as_ref();
        let table = |tag: &[u8; 4]| tables.get(bytes, *tag).ok_or(Error::Malformed);
        let head = table(b"head")?;
        let mut h = Reader::new(slice(bytes, head)?);
        h.skip(18)?;
        let units_per_em = h.u16_be()?;
        h.skip(30)?;
        let long_offsets = h.i16_be()? != 0;
        let maxp = table(b"maxp")?;
        let mut m = Reader::new(slice(bytes, maxp)?);
        m.skip(4)?;
        let glyphs = m.u16_be()?;
        let hhea = table(b"hhea")?;
        let mut hh = Reader::new(slice(bytes, hhea)?);
        hh.skip(34)?;
        let long_metrics = hh.u16_be()?;
        let (glyf, loca) =
            if needs_glyf { (table(b"glyf")?, table(b"loca")?) } else { Default::default() };
        let hmtx = table(b"hmtx").unwrap_or_default();
        let cmaps =
            table(b"cmap").ok().and_then(|cmap| read_cmaps(bytes, cmap).ok()).unwrap_or_default();
        Ok(Self {
            data,
            glyf,
            loca,
            long_offsets,
            glyphs,
            units_per_em: if (16..=16384).contains(&units_per_em) { units_per_em } else { 1000 },
            hmtx,
            long_metrics,
            cmaps,
        })
    }

    /// Font units per em: what a glyph's coordinates are divided by to make text space.
    #[must_use]
    pub fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    #[must_use]
    pub fn glyph_count(&self) -> u16 {
        self.glyphs
    }

    /// The character maps the font has, in the order it lists them.
    pub fn cmaps(&self) -> impl Iterator<Item = CmapKind> + '_ {
        self.cmaps.iter().map(|(k, _)| *k)
    }

    /// The glyph `code` maps to in the font's `kind` character map, if it has one and maps it.
    #[must_use]
    pub fn lookup(&self, kind: CmapKind, code: u32) -> Option<u16> {
        let span = self.cmaps.iter().find(|(k, _)| *k == kind)?.1;
        let gid = cmap_lookup(slice(self.data.as_ref(), span).ok()?, code)?;
        (gid != 0 && gid < self.glyphs).then_some(gid)
    }

    /// The advance width of glyph `gid`, in font units.
    #[must_use]
    pub fn advance(&self, gid: u16) -> Option<u16> {
        let last = self.long_metrics.checked_sub(1)?;
        let index = usize::from(gid.min(last)).checked_mul(4)?;
        let table = slice(self.data.as_ref(), self.hmtx).ok()?;
        Reader::at(table, index).ok()?.u16_be().ok()
    }

    /// The byte range of glyph `gid` in `glyf`; empty for a glyph with no outline.
    fn glyph_data(&self, gid: u16) -> Result<&[u8], Error> {
        if gid >= self.glyphs {
            return Err(Error::Malformed);
        }
        let loca = slice(self.data.as_ref(), self.loca)?;
        let each = if self.long_offsets { 4 } else { 2 };
        let mut r = Reader::at(loca, usize::from(gid).saturating_mul(each))?;
        let (start, end) = if self.long_offsets {
            (r.u32_be()?, r.u32_be()?)
        } else {
            let (a, b) = (r.u16_be()?, r.u16_be()?);
            (u32::from(a).saturating_mul(2), u32::from(b).saturating_mul(2))
        };
        if end <= start {
            return Ok(&[]);
        }
        let glyf = slice(self.data.as_ref(), self.glyf)?;
        let (start, end) = (
            usize::try_from(start).map_err(|_e| Error::Truncated)?,
            usize::try_from(end).map_err(|_e| Error::Truncated)?,
        );
        glyf.get(start..end).ok_or(Error::Truncated)
    }

    /// The outline of glyph `gid`, in font units.
    ///
    /// # Errors
    /// [`Error::TooDeep`] for composites nested past the limit, [`Error::Exhausted`] when the
    /// fuel runs out, [`Error::Truncated`] or [`Error::Malformed`] for bad data.
    pub fn outline(&self, gid: u16, fuel: &mut Fuel) -> Result<Outline, Error> {
        self.outline_at(gid, None, fuel)
    }

    /// As [`Self::outline`], at one place on the font's axes.
    pub(crate) fn outline_at(
        &self,
        gid: u16,
        vary: Option<Vary<'_>>,
        fuel: &mut Fuel,
    ) -> Result<Outline, Error> {
        let mut making = Making { vary, fuel, out: Outline::default(), points: 0 };
        self.add_glyph(gid, Affine::IDENTITY, 0, &mut making)?;
        Ok(making.out)
    }

    /// How wide a glyph is at one place on the font's axes, as its own points say.
    pub(crate) fn advance_at(
        &self,
        gid: u16,
        vary: Vary<'_>,
        fuel: &mut Fuel,
    ) -> Result<f64, Error> {
        let own = f64::from(self.advance(gid).unwrap_or(0));
        let data = self.glyph_data(gid)?;
        let mut r = Reader::new(data);
        let contours = if data.is_empty() { 0 } else { r.i16_be()? };
        let count = if data.is_empty() {
            0
        } else if contours >= 0 {
            r.skip(8)?;
            let ends = usize::from(contours.unsigned_abs());
            r.skip(ends.saturating_sub(1).saturating_mul(2))?;
            if ends == 0 { 0 } else { usize::from(r.u16_be()?).saturating_add(1) }
        } else {
            r.skip(8)?;
            let mut count = 0usize;
            loop {
                fuel.spend(1)?;
                let part = Component::read(&mut r)?;
                count = count.saturating_add(1);
                if !part.more {
                    break count;
                }
            }
        };
        if !vary.moves(gid) {
            return Ok(own);
        }
        // (Where they are does not matter to those named, and the last four stand by themselves.)
        fuel.spend_usize(count.saturating_add(4))?;
        let mut points = reserved(count.saturating_add(4))?;
        points.resize(count.saturating_add(4), (0.0, 0.0));
        vary.move_points(gid, &mut points, &[], fuel)?;
        let x = |i: usize| points.get(i).map_or(0.0, |point| point.0);
        Ok(own + x(count.saturating_add(1)) - x(count))
    }

    fn add_glyph(
        &self,
        gid: u16,
        at: Affine,
        depth: u32,
        making: &mut Making<'_>,
    ) -> Result<(), Error> {
        if depth > MAX_COMPOSITE_DEPTH {
            return Err(Error::TooDeep);
        }
        // (Each has lists of its own, however few its points.)
        making.fuel.spend(GLYPH_FUEL)?;
        let data = self.glyph_data(gid)?;
        if data.is_empty() {
            return Ok(());
        }
        let mut r = Reader::new(data);
        let contours = r.i16_be()?;
        r.skip(8)?;
        if contours >= 0 {
            simple(&mut r, gid, contours.unsigned_abs(), at, making)
        } else {
            self.composite(&mut r, gid, at, depth, making)
        }
    }

    fn composite(
        &self,
        r: &mut Reader<'_>,
        gid: u16,
        at: Affine,
        depth: u32,
        making: &mut Making<'_>,
    ) -> Result<(), Error> {
        let Some(vary) = making.vary else {
            loop {
                making.fuel.spend(1)?;
                let part = Component::read(r)?;
                self.add_glyph(part.glyph, part.at.then(at), depth.saturating_add(1), making)?;
                if !part.more {
                    return Ok(());
                }
            }
        };
        // Each component's place is a point, which forms move as any other; and four more.
        let mut parts: Vec<Component> = Vec::new();
        let mut points: Vec<(f64, f64)> = Vec::new();
        loop {
            making.fuel.spend(1)?;
            let part = Component::read(r)?;
            push(&mut points, (part.at.e, part.at.f))?;
            push(&mut parts, part)?;
            if !part.more {
                break;
            }
        }
        for _ in 0..4 {
            push(&mut points, (0.0, 0.0))?;
        }
        vary.move_points(gid, &mut points, &[], making.fuel)?;
        for (part, (x, y)) in parts.into_iter().zip(points) {
            let own = Affine { e: x, f: y, ..part.at };
            self.add_glyph(part.glyph, own.then(at), depth.saturating_add(1), making)?;
        }
        Ok(())
    }
}

/// An outline being made.
struct Making<'m> {
    vary: Option<Vary<'m>>,
    fuel: &'m mut Fuel,
    out: Outline,
    points: usize,
}

/// A glyph that is part of another.
#[derive(Debug, Clone, Copy)]
struct Component {
    glyph: u16,
    at: Affine,
    more: bool,
}

impl Component {
    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let flags = r.u16_be()?;
        let glyph = r.u16_be()?;
        let (dx, dy) = if flags & ARG_1_AND_2_ARE_WORDS != 0 {
            (f64::from(r.i16_be()?), f64::from(r.i16_be()?))
        } else {
            let [a, b] = r.array::<2>()?;
            (f64::from(i8::from_be_bytes([a])), f64::from(i8::from_be_bytes([b])))
        };
        // Point-matching placement (args are point numbers) is rare; it is placed at the
        // origin rather than misread as an offset.
        let (dx, dy) = if flags & ARGS_ARE_XY_VALUES != 0 { (dx, dy) } else { (0.0, 0.0) };
        let (xx, xy, yx, yy) = if flags & WE_HAVE_A_SCALE != 0 {
            let s = f2dot14(r)?;
            (s, 0.0, 0.0, s)
        } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
            (f2dot14(r)?, 0.0, 0.0, f2dot14(r)?)
        } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
            (f2dot14(r)?, f2dot14(r)?, f2dot14(r)?, f2dot14(r)?)
        } else {
            (1.0, 0.0, 0.0, 1.0)
        };
        let at = Affine { a: xx, b: xy, c: yx, d: yy, e: dx, f: dy };
        Ok(Self { glyph, at, more: flags & MORE_COMPONENTS != 0 })
    }
}

/// A 2×3 affine transform.
#[derive(Debug, Clone, Copy)]
struct Affine {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Affine {
    const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    fn apply(&self, x: f64, y: f64) -> Point {
        Point::new(self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// `self` then `then`.
    fn then(&self, then: Self) -> Self {
        Self {
            a: self.a * then.a + self.b * then.c,
            b: self.a * then.b + self.b * then.d,
            c: self.c * then.a + self.d * then.c,
            d: self.c * then.b + self.d * then.d,
            e: self.e * then.a + self.f * then.c + then.e,
            f: self.e * then.b + self.f * then.d + then.f,
        }
    }
}

/// A simple glyph's contours, appended to `out` under `at`.
fn simple(
    r: &mut Reader<'_>,
    gid: u16,
    contours: u16,
    at: Affine,
    making: &mut Making<'_>,
) -> Result<(), Error> {
    let mut ends = reserved(usize::from(contours))?;
    for _ in 0..contours {
        ends.push(r.u16_be()?);
    }
    let count = match ends.last() {
        Some(&last) => usize::from(last).checked_add(1).ok_or(Error::Malformed)?,
        None => return Ok(()),
    };
    if ends.windows(2).any(|w| matches!(w, [a, b] if b <= a)) {
        return Err(Error::Malformed);
    }
    let points = making.points.checked_add(count).filter(|&p| p <= MAX_POINTS);
    making.points = points.ok_or(Error::Malformed)?;
    making.fuel.spend_usize(count)?;
    let instructions = usize::from(r.u16_be()?);
    r.skip(instructions)?;
    // Flags, with runs.
    let mut flags = reserved(count)?;
    while flags.len() < count {
        let flag = r.u8()?;
        flags.push(flag);
        if flag & REPEAT != 0 {
            let run = usize::from(r.u8()?);
            for _ in 0..run.min(count.saturating_sub(flags.len())) {
                flags.push(flag);
            }
        }
    }
    let coords = |r: &mut Reader<'_>, short: u8, same: u8| -> Result<Vec<i32>, Error> {
        let mut v = reserved(count)?;
        let mut at = 0i32;
        for &flag in &flags {
            if flag & short != 0 {
                let delta = i32::from(r.u8()?);
                at = if flag & same != 0 {
                    at.saturating_add(delta)
                } else {
                    at.saturating_sub(delta)
                };
            } else if flag & same == 0 {
                at = at.saturating_add(i32::from(r.i16_be()?));
            }
            v.push(at);
        }
        Ok(v)
    };
    let xs = coords(r, X_SHORT, X_SAME_OR_POSITIVE)?;
    let ys = coords(r, Y_SHORT, Y_SAME_OR_POSITIVE)?;
    let mut places: Vec<(f64, f64)> = reserved(count.saturating_add(4))?;
    places.extend(xs.iter().zip(&ys).map(|(&x, &y)| (f64::from(x), f64::from(y))));
    if let Some(vary) = making.vary {
        // (And four points that say how wide it is, which are not drawn.)
        places.resize(count.saturating_add(4), (0.0, 0.0));
        let mut lasts = reserved(ends.len())?;
        lasts.extend(ends.iter().map(|&end| usize::from(end)));
        vary.move_points(gid, &mut places, &lasts, making.fuel)?;
    }
    // (No contour has more points than all of them.)
    let mut contour: Vec<(Point, bool)> = reserved(count)?;
    let mut start = 0usize;
    for &end in &ends {
        let end = usize::from(end);
        contour.clear();
        for i in start..=end {
            if let (Some(&(x, y)), Some(&flag)) = (places.get(i), flags.get(i)) {
                contour.push((at.apply(x, y), flag & ON_CURVE != 0));
            }
        }
        contour_ops(&contour, &mut making.out)?;
        start = end.saturating_add(1);
    }
    Ok(())
}

fn midpoint(a: Point, b: Point) -> Point {
    Point::new(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y))
}

/// One contour of on- and off-curve points as outline operations. Two off-curve points in a
/// row imply an on-curve point midway; a contour may start off the curve.
fn contour_ops(points: &[(Point, bool)], out: &mut Outline) -> Result<(), Error> {
    let (Some(&(first, first_on)), Some(&(last, last_on))) = (points.first(), points.last()) else {
        return Ok(());
    };
    // The start: the first on-curve point, or the last one, or between the first and last.
    let (start, rest): (Point, &[(Point, bool)]) = if first_on {
        (first, points.split_first().map_or(&[], |(_, rest)| rest))
    } else if last_on {
        (last, points.split_last().map_or(&[], |(_, rest)| rest))
    } else {
        (midpoint(first, last), points)
    };
    // (One step a point at most, and three to begin and end: room for all at once. To grow by doubling took 43 of
    // the 60 nanoseconds a point, in a glyph of 60,000: 2026-12-24.)
    let most = points.len().saturating_add(3);
    out.ops.try_reserve(most).map_err(|_e| Error::OutOfMemory)?;
    out.push(Op::MoveTo(start))?;
    let mut control: Option<Point> = None;
    for &(p, on) in rest {
        match (control, on) {
            (None, true) => out.push(Op::LineTo(p))?,
            (None, false) => control = Some(p),
            (Some(c), true) => {
                out.push(Op::QuadTo(c, p))?;
                control = None;
            }
            (Some(c), false) => {
                out.push(Op::QuadTo(c, midpoint(c, p)))?;
                control = Some(p);
            }
        }
    }
    // Back to the start: a curve if a control point is pending; a straight line is the close.
    if let Some(c) = control {
        out.push(Op::QuadTo(c, start))?;
    }
    out.push(Op::Close)
}

/// The character maps listed in `cmap`, of the kinds a renderer uses, first of each kind.
fn read_cmaps(data: &[u8], cmap: Span) -> Result<Vec<(CmapKind, Span)>, Error> {
    let table = slice(data, cmap)?;
    let mut r = Reader::new(table);
    r.skip(2)?;
    let count = r.u16_be()?;
    let mut found: Vec<(CmapKind, Span)> = Vec::new();
    for _ in 0..count {
        let (platform, encoding) = (r.u16_be()?, r.u16_be()?);
        let offset = r.offset()?;
        let kind = match (platform, encoding) {
            (3, 1) => CmapKind::WindowsUnicode,
            (3, 0) => CmapKind::WindowsSymbol,
            (1, 0) => CmapKind::MacRoman,
            (0, _) | (3, 10) => CmapKind::Unicode,
            _ => continue,
        };
        // A map of all of Unicode goes before one of its first 65 536 characters; one of variants (0, 5) is
        // no map by itself.
        let whole = matches!((platform, encoding), (0, 4 | 6) | (3, 10));
        if (platform, encoding) == (0, 5) {
            continue;
        }
        let known = found.iter().position(|(k, _)| *k == kind);
        if known.is_some() && !whole {
            continue;
        }
        let at = cmap.offset.checked_add(offset).ok_or(Error::Truncated)?;
        let len = cmap.len.checked_sub(offset).ok_or(Error::Truncated)?;
        let own = (kind, Span { offset: at, len });
        match known.and_then(|i| found.get_mut(i)) {
            Some(slot) => *slot = own,
            None => push(&mut found, own)?,
        }
    }
    Ok(found)
}

/// The glyph a subtable maps `code` to (formats 0, 4, 6 and 12); `None` if it maps nothing.
fn cmap_lookup(table: &[u8], code: u32) -> Option<u16> {
    let mut r = Reader::new(table);
    match r.u16_be().ok()? {
        0 => {
            r.skip(4).ok()?;
            let glyphs = r.take(256).ok()?;
            glyphs.get(usize::try_from(code).ok()?).map(|&g| u16::from(g))
        }
        4 => format4(table, u16::try_from(code).ok()?),
        6 => {
            r.skip(4).ok()?;
            let (first, count) = (r.u16_be().ok()?, r.u16_be().ok()?);
            let index = u16::try_from(code).ok()?.checked_sub(first).filter(|&i| i < count)?;
            r.skip(usize::from(index).checked_mul(2)?).ok()?;
            r.u16_be().ok()
        }
        12 => {
            r.skip(10).ok()?;
            let groups = usize::try_from(r.u32_be().ok()?).ok()?;
            let body = r.take(groups.checked_mul(12)?).ok()?;
            let group = |i: usize| -> Option<(u32, u32, u32)> {
                let mut g = Reader::at(body, i.checked_mul(12)?).ok()?;
                Some((g.u32_be().ok()?, g.u32_be().ok()?, g.u32_be().ok()?))
            };
            // Groups are sorted by start code: a binary search finds the one holding `code`.
            let (mut low, mut high) = (0usize, groups);
            while low < high {
                let mid = low.midpoint(high);
                let (start, end, glyph) = group(mid)?;
                if code < start {
                    high = mid;
                } else if code > end {
                    low = mid.checked_add(1)?;
                } else {
                    return u16::try_from(glyph.checked_add(code.checked_sub(start)?)?).ok();
                }
            }
            None
        }
        _ => None,
    }
}

/// Format 4: segments of codes, each mapped by a delta or through an array of glyphs.
fn format4(table: &[u8], code: u16) -> Option<u16> {
    let mut r = Reader::new(table);
    r.skip(6).ok()?;
    let segments = usize::from(r.u16_be().ok()? / 2);
    r.skip(6).ok()?;
    let ends_at = r.position();
    let starts_at = ends_at.checked_add(segments.checked_mul(2)?)?.checked_add(2)?;
    let deltas_at = starts_at.checked_add(segments.checked_mul(2)?)?;
    let ranges_at = deltas_at.checked_add(segments.checked_mul(2)?)?;
    let word = |at: usize| -> Option<u16> { Reader::at(table, at).ok()?.u16_be().ok() };
    // The first segment whose end is at or past `code` (ends are sorted).
    let (mut low, mut high) = (0usize, segments);
    while low < high {
        let mid = low.midpoint(high);
        if word(ends_at.checked_add(mid.checked_mul(2)?)?)? < code {
            low = mid.checked_add(1)?;
        } else {
            high = mid;
        }
    }
    let i2 = low.checked_mul(2)?;
    let start = word(starts_at.checked_add(i2)?)?;
    if low >= segments || code < start {
        return None;
    }
    let delta = word(deltas_at.checked_add(i2)?)?;
    let offset_at = ranges_at.checked_add(i2)?;
    let range = word(offset_at)?;
    if range == 0 {
        return Some(code.wrapping_add(delta));
    }
    // idRangeOffset counts bytes from its own position to the glyph array entry.
    let at = offset_at
        .checked_add(usize::from(range))?
        .checked_add(usize::from(code.checked_sub(start)?).checked_mul(2)?)?;
    let glyph = word(at)?;
    (glyph != 0).then(|| glyph.wrapping_add(delta))
}
