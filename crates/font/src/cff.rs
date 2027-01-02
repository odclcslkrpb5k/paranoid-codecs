//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce/crates/font/src/cff.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md).
//!
//! CFF fonts (Adobe Technical Notes #5176 and #5177): bare CFF (`Type1C`, `CIDFontType0C` in a
//! PDF) and OpenType with CFF outlines, read from hostile data.
//!
//! Every INDEX is checked once, when the font is parsed: its offsets rise and lie inside the
//! data. Glyphs are interpreted on demand under the caller's [`Fuel`], with the Type 2 limits:
//! an argument stack of [`MAX_STACK`], subroutines nested at most [`MAX_SUBR_DEPTH`] deep. Hints
//! are counted (a hint mask's length depends on them) and otherwise skipped.

use crate::reader::Reader;
use crate::{Error, Fuel, Op, Outline, Point, push, reserved};

/// Type 2 charstrings may hold at most 48 arguments (#5177, Appendix B).
pub const MAX_STACK: usize = 48;

/// Subroutine nesting allowed (#5177 says 10).
pub const MAX_SUBR_DEPTH: u32 = 10;

/// The most operators a DICT may have.
const MAX_OPERATORS: usize = 256;

/// The most bytes the Private DICTs of a font's up to 256 font DICTs may have together, which may be one and the same: real ones have
/// some hundred each.
const MAX_PRIVATE: usize = 1 << 20;

/// The most subroutines they may have together: four times as many as a font has glyphs.
const MAX_SUBRS: usize = 1 << 18;

/// The farthest a point may be from the origin, in glyph units: as far as the numbers of a font go, and some.
const FARTHEST: f64 = 4_294_967_296.0;

/// The transient array's size (#5177: 32 elements).
const TRANSIENT: usize = 32;

/// The string number of the character `code` has in the Standard encoding (#5176, appendix B), which
/// accented glyphs name their parts by.
fn standard(code: u8) -> Option<u16> {
    // Runs of codes, and the number of the first.
    const RUNS: [(u8, u8, u16); 14] = [
        (32, 126, 1),
        (161, 175, 96),
        (177, 180, 111),
        (182, 189, 115),
        (191, 191, 123),
        (193, 200, 124),
        (202, 203, 132),
        (205, 208, 134),
        (225, 225, 138),
        (227, 227, 139),
        (232, 235, 140),
        (241, 241, 144),
        (245, 245, 145),
        (248, 251, 146),
    ];
    let run = RUNS.iter().find(|(from, to, _)| (*from..=*to).contains(&code))?;
    Some(run.2.saturating_add(u16::from(code.saturating_sub(run.0))))
}

/// A charstring's arguments: at most [`MAX_STACK`], in the order they came.
#[derive(Clone, Copy)]
struct Stack {
    values: [f64; MAX_STACK],
    len: usize,
}

impl Default for Stack {
    fn default() -> Self {
        Self { values: [0.0; MAX_STACK], len: 0 }
    }
}

impl Stack {
    fn slice(&self) -> &[f64] {
        self.values.get(..self.len).unwrap_or_default()
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    /// All of them, leaving none.
    fn take(&mut self) -> Self {
        let all = *self;
        self.len = 0;
        all
    }

    fn push(&mut self, v: f64) -> Result<(), Error> {
        *self.values.get_mut(self.len).ok_or(Error::Malformed)? = v;
        self.len = self.len.saturating_add(1);
        Ok(())
    }

    fn pop(&mut self) -> Result<f64, Error> {
        self.len = self.len.checked_sub(1).ok_or(Error::Malformed)?;
        self.values.get(self.len).copied().ok_or(Error::Malformed)
    }

    /// Drops the first.
    fn drop_first(&mut self) {
        let mut later = self.values;
        later.rotate_left(1);
        self.values = later;
        self.len = self.len.saturating_sub(1);
    }

    /// The last `N`, taken off.
    fn last<const N: usize>(&mut self) -> Result<[f64; N], Error> {
        let args = self.slice().last_chunk::<N>().copied().ok_or(Error::Malformed)?;
        self.len = self.len.saturating_sub(N);
        Ok(args)
    }
}

/// An INDEX: where each object starts and ends, as absolute positions in the font data.
#[derive(Debug, Clone, Default)]
struct Index {
    bounds: Vec<usize>,
}

impl Index {
    /// Reads an INDEX at `at` (absolute); returns it and the position after it.
    fn read(data: &[u8], at: usize) -> Result<(Self, usize), Error> {
        let mut r = Reader::at(data, at)?;
        let count = usize::from(r.u16_be()?);
        if count == 0 {
            return Ok((Self::default(), r.position()));
        }
        let size = r.u8()?;
        if !(1..=4).contains(&size) {
            return Err(Error::Malformed);
        }
        let entries = count.checked_add(1).ok_or(Error::Malformed)?;
        let table = entries.checked_mul(usize::from(size)).ok_or(Error::Malformed)?;
        // The offsets must fit in what remains before anything is allocated for them.
        if table > r.remaining() {
            return Err(Error::Truncated);
        }
        // Offsets count from the byte before the data.
        let base = r.position().checked_add(table).and_then(|end| end.checked_sub(1));
        let base = base.ok_or(Error::Malformed)?;
        let mut bounds = reserved(entries)?;
        let mut last = 0usize;
        for _ in 0..entries {
            let bytes = r.take(usize::from(size))?;
            let offset = bytes.iter().fold(0usize, |v, b| v.wrapping_shl(8) | usize::from(*b));
            if offset < 1 || offset < last {
                return Err(Error::Malformed);
            }
            last = offset;
            bounds.push(base.checked_add(offset).ok_or(Error::Malformed)?);
        }
        let end = *bounds.last().ok_or(Error::Malformed)?;
        if end > data.len() {
            return Err(Error::Truncated);
        }
        Ok((Self { bounds }, end))
    }

    fn len(&self) -> usize {
        self.bounds.len().saturating_sub(1)
    }

    fn get<'d>(&self, data: &'d [u8], i: usize) -> Option<&'d [u8]> {
        let start = *self.bounds.get(i)?;
        let end = *self.bounds.get(i.checked_add(1)?)?;
        data.get(start..end)
    }

    /// The bias added to a subroutine number (#5177 §4.7).
    fn bias(&self) -> i64 {
        match self.len() {
            0..1240 => 107,
            1240..33900 => 1131,
            _ => 32768,
        }
    }
}

/// A DICT: its operators, each with its operands; two-byte operators are 1200 + their second byte.
struct Dict(Vec<(u16, Stack)>);

impl Dict {
    /// (Of an operator given twice the last counts.)
    fn get(&self, op: u16) -> Option<&[f64]> {
        self.0.iter().rev().find(|(known, _)| *known == op).map(|(_, operands)| operands.slice())
    }

    fn first(&self, op: u16) -> Option<f64> {
        self.get(op)?.first().copied()
    }

    /// `FontMatrix` (operator 12 7), if it has six finite numbers.
    fn font_matrix(&self) -> Option<[f64; 6]> {
        let m: &[f64; 6] = self.get(1207)?.as_array()?;
        m.iter().all(|v| v.is_finite()).then_some(*m)
    }

    fn read(data: &[u8]) -> Result<Self, Error> {
        let mut out = Vec::new();
        let mut operands = Stack::default();
        let mut r = Reader::new(data);
        while !r.is_at_end() {
            let b0 = r.u8()?;
            match b0 {
                0..=21 => {
                    let op = if b0 == 12 {
                        1200u16.saturating_add(u16::from(r.u8()?))
                    } else {
                        u16::from(b0)
                    };
                    // (A DICT has some twenty operators; one with thousands is no font's.)
                    if out.len() >= MAX_OPERATORS {
                        return Err(Error::Malformed);
                    }
                    push(&mut out, (op, operands.take()))?;
                }
                28 => operands.push(f64::from(r.i16_be()?))?,
                29 => operands.push(f64::from(i32::from_be_bytes(r.array::<4>()?)))?,
                30 => operands.push(real(&mut r)?)?,
                32..=246 => operands.push(f64::from(b0) - 139.0)?,
                247..=250 => {
                    operands.push((f64::from(b0) - 247.0) * 256.0 + f64::from(r.u8()?) + 108.0)?;
                }
                251..=254 => {
                    operands.push(-(f64::from(b0) - 251.0) * 256.0 - f64::from(r.u8()?) - 108.0)?;
                }
                _ => return Err(Error::Malformed),
            }
        }
        Ok(Self(out))
    }
}

/// A DICT real: nibbles of digits, point, exponent and sign, ending in 0xf.
fn real(r: &mut Reader<'_>) -> Result<f64, Error> {
    let mut text = [0u8; 65];
    let mut len = 0usize;
    let mut add = |c: u8| -> Result<(), Error> {
        *text.get_mut(len).ok_or(Error::Malformed)? = c;
        len = len.saturating_add(1);
        if len > 64 { Err(Error::Malformed) } else { Ok(()) }
    };
    'number: loop {
        let byte = r.u8()?;
        for nibble in [byte >> 4, byte & 0x0f] {
            match nibble {
                0..=9 => add(b'0'.saturating_add(nibble))?,
                0xa => add(b'.')?,
                0xb => add(b'E')?,
                0xc => {
                    add(b'E')?;
                    add(b'-')?;
                }
                0xe => add(b'-')?,
                0xf => break 'number,
                // (Nothing stands for it; passed over, a number could go on for ever.)
                _ => return Err(Error::Malformed),
            }
        }
    }
    let text = text.get(..len).and_then(|text| str::from_utf8(text).ok());
    Ok(text.and_then(|text| text.parse().ok()).unwrap_or(0.0))
}

/// `v` truncated to an integer, saturating; NaN is 0.
fn int(v: f64) -> i64 {
    if v.is_nan() {
        0
    } else {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "float to int casts saturate, as wanted"
        )]
        let i = v as i64;
        i
    }
}

/// A non-negative offset or size from a DICT, in range.
fn offset(v: f64) -> Option<usize> {
    if (0.0..2_147_483_648.0).contains(&v) {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked above to be a non-negative i32"
        )]
        let o = v as usize;
        Some(o)
    } else {
        None
    }
}

/// A Private DICT: local subroutines and the widths widths are counted from.
#[derive(Debug, Clone, Default)]
struct Private {
    subrs: Index,
}

/// What the Private DICTs still to be read may have together.
struct Left {
    bytes: usize,
    subrs: usize,
}

/// The Private DICT a DICT names, or an empty one if there is none that can be read.
fn private(data: &[u8], base: usize, top: &Dict, left: &mut Left) -> Result<Private, Error> {
    let find = || -> Option<(usize, &[u8])> {
        let p = top.get(18)?;
        let (size, at) = (offset(*p.first()?)?, offset(*p.get(1)?)?);
        let start = base.checked_add(at)?;
        Some((start, data.get(start..start.checked_add(size)?)?))
    };
    let Some((start, own)) = find() else { return Ok(Private::default()) };
    left.bytes = left.bytes.checked_sub(own.len()).ok_or(Error::Malformed)?;
    let Ok(own) = Dict::read(own) else { return Ok(Private::default()) };
    let at = own.first(19).and_then(offset).and_then(|o| start.checked_add(o));
    let Some(at) = at else { return Ok(Private::default()) };
    let count = Reader::at(data, at).and_then(|mut r| r.u16_be()).unwrap_or(0);
    left.subrs = left.subrs.checked_sub(count.into()).ok_or(Error::Malformed)?;
    Ok(Private { subrs: Index::read(data, at).map_or_else(|_e| Index::default(), |(own, _)| own) })
}

/// A parsed CFF font over its bytes `D`.
#[derive(Debug, Clone)]
pub struct Font<D> {
    data: D,
    charstrings: Index,
    global_subrs: Index,
    /// Simple fonts: the one Private DICT. CID fonts: one per font DICT of the `FDArray`.
    privates: Vec<Private>,
    /// CID fonts: each glyph's font DICT.
    fd_select: Option<Vec<u8>>,
    /// CID fonts: each font DICT's own `FontMatrix`, relative to [`Font::matrix`] (applied to
    /// its glyphs' outlines); `None` where it has none.
    fd_matrices: Vec<Option<[f64; 6]>>,
    /// Simple fonts: each glyph's name as a string number (SID), which accented glyphs find their
    /// parts by.
    charset: Vec<u16>,
    matrix: [f64; 6],
}

/// The CFF data inside `data`: itself, or an OpenType font's `CFF ` table. Returns its start.
fn locate(data: &[u8]) -> Result<usize, Error> {
    let mut r = Reader::new(data);
    if r.array::<4>()? != *b"OTTO" {
        return Ok(0);
    }
    let tables = r.u16_be()?;
    r.skip(6)?;
    for _ in 0..tables {
        let tag = r.array::<4>()?;
        r.skip(4)?;
        let at = r.offset()?;
        r.skip(4)?;
        if tag == *b"CFF " {
            return Ok(at);
        }
    }
    Err(Error::Malformed)
}

impl<D: AsRef<[u8]>> Font<D> {
    /// Parses a CFF font (or the CFF table of an OpenType font).
    ///
    /// # Errors
    /// [`Error::Truncated`] or [`Error::Malformed`] when its structure cannot be read.
    pub fn parse(data: D) -> Result<Self, Error> {
        let bytes = data.as_ref();
        let base = locate(bytes)?;
        let mut r = Reader::at(bytes, base)?;
        let [major, _minor, header, _offsize] = r.array::<4>()?;
        if major != 1 {
            return Err(Error::Unsupported);
        }
        let (_names, at) =
            Index::read(bytes, base.checked_add(usize::from(header)).ok_or(Error::Malformed)?)?;
        let (tops, at) = Index::read(bytes, at)?;
        let (_strings, at) = Index::read(bytes, at)?;
        let (global_subrs, _) = Index::read(bytes, at)?;
        let top = Dict::read(tops.get(bytes, 0).ok_or(Error::Malformed)?)?;
        let at = |op: u16| top.first(op).and_then(offset).and_then(|o| base.checked_add(o));
        let charstrings = Index::read(bytes, at(17).ok_or(Error::Malformed)?)?.0;
        let glyphs = charstrings.len();
        if glyphs == 0 || glyphs > usize::from(u16::MAX) {
            return Err(Error::Malformed);
        }
        let cid = top.get(1230).is_some();
        let mut privates = Vec::new();
        let mut left = Left { bytes: MAX_PRIVATE, subrs: MAX_SUBRS };
        let mut fd_select = None;
        let mut fd_matrices = Vec::new();
        let top_matrix = top.font_matrix();
        if cid {
            let fds = at(1236)
                .map(|o| Index::read(bytes, o))
                .transpose()?
                .map_or_else(Index::default, |(i, _)| i);
            for i in 0..fds.len().min(256) {
                let fd = Dict::read(fds.get(bytes, i).ok_or(Error::Malformed)?)?;
                push(&mut privates, private(bytes, base, &fd, &mut left)?)?;
                // A font DICT's matrix comes before the top one's (TN 5176 §18, as FreeType):
                // with a top matrix, relative to it the FD's is its own; without one, the font
                // reports the default 0.001 scale, which the FD's matrix replaces (× 1000).
                let relative = fd.font_matrix().map(|m| match top_matrix {
                    Some(_) => m,
                    None => m.map(|v| v * 1000.0),
                });
                push(&mut fd_matrices, relative)?;
            }
            fd_select = at(1237).map(|o| read_fd_select(bytes, o, glyphs)).transpose()?;
        } else {
            push(&mut privates, private(bytes, base, &top, &mut left)?)?;
        }
        let charset = match top.first(15).and_then(offset) {
            _ if cid => Vec::new(),
            // ISOAdobe: each glyph's number is its name's.
            None | Some(0) => {
                let mut all = reserved(glyphs)?;
                all.extend((0..=u16::MAX).take(glyphs));
                all
            }
            // The predefined Expert and ExpertSubset charsets (TN 5176, Appendix C) hold no letters
            // that accents are put on.
            Some(1 | 2) => Vec::new(),
            Some(o) => read_charset(bytes, base.checked_add(o).ok_or(Error::Malformed)?, glyphs)?,
        };
        let matrix = top_matrix.unwrap_or([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
        Ok(Self {
            data,
            charstrings,
            global_subrs,
            privates,
            fd_select,
            fd_matrices,
            charset,
            matrix,
        })
    }

    #[must_use]
    pub fn glyph_count(&self) -> u16 {
        u16::try_from(self.charstrings.len()).unwrap_or(u16::MAX)
    }

    /// The font matrix: glyph units to text space (usually 1/1000).
    #[must_use]
    pub fn matrix(&self) -> [f64; 6] {
        self.matrix
    }

    /// The glyph of the character `code` of the Standard encoding.
    fn standard_glyph(&self, code: u8) -> Option<u16> {
        let sid = standard(code)?;
        let found = (0..=u16::MAX).zip(&self.charset).find(|&(_, &known)| known == sid)?;
        Some(found.0).filter(|&gid| gid != 0)
    }

    /// The outline of glyph `gid`, in glyph units (before the font matrix).
    ///
    /// # Errors
    /// [`Error::TooDeep`] for subroutines nested past the limit, [`Error::Exhausted`] when the
    /// fuel runs out, [`Error::Malformed`] for a charstring that breaks the rules.
    pub fn outline(&self, gid: u16, fuel: &mut Fuel) -> Result<Outline, Error> {
        let mut machine = Machine::default();
        self.glyph(gid, fuel, &mut machine, true)?;
        machine.close()?;
        let mut ops = machine.ops;
        if let Some(Some([a, b, c, d, e, f])) = self.fd_matrices.get(self.fd_of(gid)?) {
            let t = |p: Point| Point::new(a * p.x + c * p.y + e, b * p.x + d * p.y + f);
            for op in &mut ops {
                *op = match *op {
                    Op::MoveTo(p) => Op::MoveTo(t(p)),
                    Op::LineTo(p) => Op::LineTo(t(p)),
                    Op::QuadTo(q, p) => Op::QuadTo(t(q), t(p)),
                    Op::CurveTo(q, r, p) => Op::CurveTo(t(q), t(r), t(p)),
                    Op::Close => Op::Close,
                };
            }
        }
        // (A font can multiply until a number is none.)
        let near = |p: &Point| p.x.abs() <= FARTHEST && p.y.abs() <= FARTHEST;
        let is_near = |op: &Op| match op {
            Op::MoveTo(p) | Op::LineTo(p) => near(p),
            Op::QuadTo(q, p) => near(q) && near(p),
            Op::CurveTo(q, r, p) => near(q) && near(r) && near(p),
            Op::Close => true,
        };
        if !ops.iter().all(is_near) {
            return Err(Error::Malformed);
        }
        Ok(Outline { ops })
    }

    /// The font DICT glyph `gid` uses (0 for simple fonts).
    fn fd_of(&self, gid: u16) -> Result<usize, Error> {
        Ok(match &self.fd_select {
            Some(select) => usize::from(*select.get(usize::from(gid)).ok_or(Error::Malformed)?),
            None => 0,
        })
    }

    fn glyph(
        &self,
        gid: u16,
        fuel: &mut Fuel,
        m: &mut Machine,
        accents: bool,
    ) -> Result<(), Error> {
        let data = self.data.as_ref();
        let code = self.charstrings.get(data, usize::from(gid)).ok_or(Error::Malformed)?;
        let fd = self.fd_of(gid)?;
        let local = self.privates.get(fd).map(|p| &p.subrs);
        let context = Context { data, global: &self.global_subrs, local };
        match m.run(&context, code, 0, fuel)? {
            End::Done => Ok(()),
            End::Seac { dx, dy, base, accent } if accents => {
                // An accented glyph from two Standard-encoded glyphs (#5177, endchar).
                fuel.spend_usize(self.charset.len())?;
                let parts = (self.standard_glyph(base), self.standard_glyph(accent));
                let (Some(b), Some(a)) = parts else { return Ok(()) };
                let mut base_m = Machine::default();
                self.glyph(b, fuel, &mut base_m, false)?;
                base_m.close()?;
                let mut accent_m = Machine { offset: Point::new(dx, dy), ..Machine::default() };
                self.glyph(a, fuel, &mut accent_m, false)?;
                accent_m.close()?;
                for op in base_m.ops.into_iter().chain(accent_m.ops) {
                    push(&mut m.ops, op)?;
                }
                Ok(())
            }
            End::Seac { .. } => Err(Error::TooDeep),
        }
    }
}

fn read_charset(data: &[u8], at: usize, glyphs: usize) -> Result<Vec<u16>, Error> {
    let mut r = Reader::at(data, at)?;
    let mut out = reserved(glyphs)?;
    out.push(0u16);
    match r.u8()? {
        0 => {
            while out.len() < glyphs {
                out.push(r.u16_be()?);
            }
        }
        format @ (1 | 2) => {
            while out.len() < glyphs {
                let start = r.u16_be()?;
                let left = if format == 1 { u16::from(r.u8()?) } else { r.u16_be()? };
                for i in 0..=left {
                    if out.len() >= glyphs {
                        break;
                    }
                    out.push(start.saturating_add(i));
                }
            }
        }
        _ => return Err(Error::Malformed),
    }
    Ok(out)
}

fn read_fd_select(data: &[u8], at: usize, glyphs: usize) -> Result<Vec<u8>, Error> {
    let mut r = Reader::at(data, at)?;
    match r.u8()? {
        0 => {
            let mut out = reserved(glyphs)?;
            out.extend_from_slice(r.take(glyphs)?);
            Ok(out)
        }
        3 => {
            let ranges = usize::from(r.u16_be()?);
            let mut out = reserved(glyphs)?;
            out.resize(glyphs, 0u8);
            let mut bounds = Vec::new();
            for _ in 0..ranges {
                push(&mut bounds, (usize::from(r.u16_be()?), r.u8()?))?;
            }
            let sentinel = usize::from(r.u16_be()?).min(glyphs);
            // The first range starts at glyph 0 and each starts after the last (TN 5176,
            // §19): so the ranges are disjoint and filling them is linear in the glyphs.
            let increasing = bounds.windows(2).all(|w| matches!(w, [a, b] if a.0 < b.0));
            if bounds.first().is_some_and(|b| b.0 != 0) || !increasing {
                return Err(Error::Malformed);
            }
            for (i, &(start, fd)) in bounds.iter().enumerate() {
                let end = bounds.get(i.saturating_add(1)).map_or(sentinel, |b| b.0).min(glyphs);
                for slot in out.get_mut(start.min(end)..end).unwrap_or_default() {
                    *slot = fd;
                }
            }
            Ok(out)
        }
        _ => Err(Error::Malformed),
    }
}

/// What a charstring interpreter needs to call subroutines.
struct Context<'a> {
    data: &'a [u8],
    global: &'a Index,
    local: Option<&'a Index>,
}

/// How a charstring ended.
enum End {
    Done,
    /// `endchar` with four arguments: an accent over a base, by Standard codes.
    Seac {
        dx: f64,
        dy: f64,
        base: u8,
        accent: u8,
    },
}

/// The Type 2 interpreter's state.
#[derive(Default)]
struct Machine {
    stack: Stack,
    x: f64,
    y: f64,
    open: bool,
    stems: usize,
    /// Whether the width (an optional first argument) has been taken off.
    width_seen: bool,
    transient: [f64; TRANSIENT],
    ops: Vec<Op>,
    /// Added to every point: an accent's offset.
    offset: Point,
    ended: bool,
}

impl Machine {
    fn point(&self) -> Point {
        Point::new(self.x + self.offset.x, self.y + self.offset.y)
    }

    fn close(&mut self) -> Result<(), Error> {
        if std::mem::take(&mut self.open) { push(&mut self.ops, Op::Close) } else { Ok(()) }
    }

    fn move_to(&mut self, dx: f64, dy: f64) -> Result<(), Error> {
        self.close()?;
        self.x += dx;
        self.y += dy;
        self.open = true;
        let p = self.point();
        push(&mut self.ops, Op::MoveTo(p))
    }

    fn line_to(&mut self, dx: f64, dy: f64) -> Result<(), Error> {
        if !self.open {
            self.move_to(0.0, 0.0)?;
        }
        self.x += dx;
        self.y += dy;
        let p = self.point();
        push(&mut self.ops, Op::LineTo(p))
    }

    fn curve_to(&mut self, d: [f64; 6]) -> Result<(), Error> {
        if !self.open {
            self.move_to(0.0, 0.0)?;
        }
        let [dx1, dy1, dx2, dy2, dx3, dy3] = d;
        self.x += dx1;
        self.y += dy1;
        let c1 = self.point();
        self.x += dx2;
        self.y += dy2;
        let c2 = self.point();
        self.x += dx3;
        self.y += dy3;
        let p = self.point();
        push(&mut self.ops, Op::CurveTo(c1, c2, p))
    }

    /// Drops the width: the first stack-clearing operator may carry one argument more than it
    /// takes (`expected` is what it takes; `even` means any even count).
    fn take_width(&mut self, expected: Option<usize>) {
        if self.width_seen {
            return;
        }
        self.width_seen = true;
        let extra = match expected {
            Some(n) => self.stack.len > n,
            None => self.stack.len % 2 == 1,
        };
        if extra {
            self.stack.drop_first();
        }
    }

    fn push(&mut self, v: f64) -> Result<(), Error> {
        self.stack.push(v)
    }

    fn pop(&mut self) -> Result<f64, Error> {
        self.stack.pop()
    }

    #[expect(clippy::too_many_lines, reason = "one interpreter: the operators side by side")]
    fn run(
        &mut self,
        ctx: &Context<'_>,
        code: &[u8],
        depth: u32,
        fuel: &mut Fuel,
    ) -> Result<End, Error> {
        if depth > MAX_SUBR_DEPTH {
            return Err(Error::TooDeep);
        }
        let mut r = Reader::new(code);
        while !r.is_at_end() && !self.ended {
            fuel.spend(1)?;
            let b0 = r.u8()?;
            match b0 {
                28 => self.push(f64::from(i16::from_be_bytes(r.array::<2>()?)))?,
                32..=246 => self.push(f64::from(b0) - 139.0)?,
                247..=250 => {
                    self.push((f64::from(b0) - 247.0) * 256.0 + f64::from(r.u8()?) + 108.0)?;
                }
                251..=254 => {
                    self.push(-(f64::from(b0) - 251.0) * 256.0 - f64::from(r.u8()?) - 108.0)?;
                }
                255 => self.push(f64::from(i32::from_be_bytes(r.array::<4>()?)) / 65536.0)?,
                // Stems: counted for hint masks, otherwise ignored.
                1 | 3 | 18 | 23 => {
                    self.take_width(None);
                    self.stems = self.stems.saturating_add(self.stack.len / 2);
                    self.stack.clear();
                }
                19 | 20 => {
                    // A mask may follow implicit vstems on the stack.
                    self.take_width(None);
                    self.stems = self.stems.saturating_add(self.stack.len / 2);
                    self.stack.clear();
                    r.skip(self.stems.div_ceil(8))?;
                }
                21 => {
                    self.take_width(Some(2));
                    let dy = self.pop()?;
                    let dx = self.pop()?;
                    self.move_to(dx, dy)?;
                    self.stack.clear();
                }
                22 => {
                    self.take_width(Some(1));
                    let dx = self.pop()?;
                    self.move_to(dx, 0.0)?;
                    self.stack.clear();
                }
                4 => {
                    self.take_width(Some(1));
                    let dy = self.pop()?;
                    self.move_to(0.0, dy)?;
                    self.stack.clear();
                }
                5 => {
                    let args = self.stack.take();
                    for &[dx, dy] in args.slice().as_chunks::<2>().0 {
                        self.line_to(dx, dy)?;
                    }
                }
                6 | 7 => {
                    let mut horizontal = b0 == 6;
                    for &d in self.stack.take().slice() {
                        if horizontal {
                            self.line_to(d, 0.0)?;
                        } else {
                            self.line_to(0.0, d)?;
                        }
                        horizontal = !horizontal;
                    }
                }
                8 => {
                    let args = self.stack.take();
                    for &six in args.slice().as_chunks::<6>().0 {
                        self.curve_to(six)?;
                    }
                }
                24 => {
                    // rcurveline: curves, then a line.
                    let args = self.stack.take();
                    let (curves, line) = args
                        .slice()
                        .split_at_checked(args.len.saturating_sub(2))
                        .unwrap_or_default();
                    for &six in curves.as_chunks::<6>().0 {
                        self.curve_to(six)?;
                    }
                    if let [dx, dy] = line {
                        self.line_to(*dx, *dy)?;
                    }
                }
                25 => {
                    // rlinecurve: lines, then a curve.
                    let args = self.stack.take();
                    let (lines, curve) = args
                        .slice()
                        .split_at_checked(args.len.saturating_sub(6))
                        .unwrap_or_default();
                    for &[dx, dy] in lines.as_chunks::<2>().0 {
                        self.line_to(dx, dy)?;
                    }
                    if let Some(six) = curve.as_array() {
                        self.curve_to(*six)?;
                    }
                }
                26 | 27 => {
                    // vvcurveto / hhcurveto: an optional leading offset, then curves of four.
                    let mut args = self.stack.take();
                    let mut lead = 0.0;
                    if args.len % 4 == 1 {
                        lead = args.slice().first().copied().unwrap_or(0.0);
                        args.drop_first();
                    }
                    for &[a, b, c, d] in args.slice().as_chunks::<4>().0 {
                        if b0 == 26 {
                            self.curve_to([lead, a, b, c, 0.0, d])?;
                        } else {
                            self.curve_to([a, lead, b, c, d, 0.0])?;
                        }
                        lead = 0.0;
                    }
                }
                30 | 31 => {
                    // vhcurveto / hvcurveto: alternating tangents, a last argument maybe.
                    let args = self.stack.take();
                    let mut horizontal = b0 == 31;
                    let fours = args.slice().as_chunks::<4>().0;
                    let extra = if args.len % 4 == 1 { args.slice().last().copied() } else { None };
                    for (i, &[a, b, c, d]) in (1usize..).zip(fours) {
                        let last = if i == fours.len() { extra.unwrap_or(0.0) } else { 0.0 };
                        if horizontal {
                            self.curve_to([a, 0.0, b, c, last, d])?;
                        } else {
                            self.curve_to([0.0, a, b, c, d, last])?;
                        }
                        horizontal = !horizontal;
                    }
                }
                10 | 29 => {
                    let index =
                        if b0 == 10 { ctx.local.ok_or(Error::Malformed)? } else { ctx.global };
                    let n = self.pop()?;
                    let i = int(n).checked_add(index.bias()).ok_or(Error::Malformed)?;
                    let sub = usize::try_from(i)
                        .ok()
                        .and_then(|i| index.get(ctx.data, i))
                        .ok_or(Error::Malformed)?;
                    if let End::Seac { dx, dy, base, accent } =
                        self.run(ctx, sub, depth.saturating_add(1), fuel)?
                    {
                        return Ok(End::Seac { dx, dy, base, accent });
                    }
                }
                11 => return Ok(End::Done),
                14 => {
                    // endchar: an optional width, and four arguments for an accented glyph.
                    if !self.width_seen && (self.stack.len == 1 || self.stack.len == 5) {
                        self.stack.drop_first();
                    }
                    self.width_seen = true;
                    self.close()?;
                    self.ended = true;
                    if let [dx, dy, base, accent] = self.stack.slice() {
                        let code = |v: f64| u8::try_from(int(v)).ok();
                        if let (Some(base), Some(accent)) = (code(*base), code(*accent)) {
                            return Ok(End::Seac { dx: *dx, dy: *dy, base, accent });
                        }
                    }
                    return Ok(End::Done);
                }
                12 => self.escape(r.u8()?)?,
                _ => return Err(Error::Malformed),
            }
        }
        Ok(End::Done)
    }

    /// The two-byte operators: flex, and the arithmetic and storage ones.
    #[expect(clippy::too_many_lines, reason = "one operator table: the escapes side by side")]
    fn escape(&mut self, b1: u8) -> Result<(), Error> {
        match b1 {
            35 => {
                // flex: two curves; the depth argument is for hinting.
                let a: [f64; 13] = self.stack.last()?;
                let [a1, a2, a3, a4, a5, a6, b1, b2, b3, b4, b5, b6, _depth] = a;
                self.curve_to([a1, a2, a3, a4, a5, a6])?;
                self.curve_to([b1, b2, b3, b4, b5, b6])?;
                self.stack.clear();
            }
            34 => {
                let a: [f64; 7] = self.stack.last()?;
                let [dx1, dx2, dy2, dx3, dx4, dx5, dx6] = a;
                self.curve_to([dx1, 0.0, dx2, dy2, dx3, 0.0])?;
                self.curve_to([dx4, 0.0, dx5, -dy2, dx6, 0.0])?;
                self.stack.clear();
            }
            36 => {
                let a: [f64; 9] = self.stack.last()?;
                let [dx1, dy1, dx2, dy2, dx3, dx4, dx5, dy5, dx6] = a;
                self.curve_to([dx1, dy1, dx2, dy2, dx3, 0.0])?;
                self.curve_to([dx4, 0.0, dx5, dy5, dx6, -(dy1 + dy2 + dy5)])?;
                self.stack.clear();
            }
            37 => {
                let a: [f64; 11] = self.stack.last()?;
                let [d1, d2, d3, d4, d5, d6, d7, d8, d9, d10, d11] = a;
                let dx = d1 + d3 + d5 + d7 + d9;
                let dy = d2 + d4 + d6 + d8 + d10;
                let (last_x, last_y) = if dx.abs() > dy.abs() { (d11, -dy) } else { (-dx, d11) };
                self.curve_to([d1, d2, d3, d4, d5, d6])?;
                self.curve_to([d7, d8, d9, d10, last_x, last_y])?;
                self.stack.clear();
            }
            // Arithmetic, as #5177 §4.4 defines it.
            3 | 4 | 10 | 11 | 12 | 15 | 24 => {
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(match b1 {
                    3 => f64::from(u8::from(a != 0.0 && b != 0.0)),
                    4 => f64::from(u8::from(a != 0.0 || b != 0.0)),
                    10 => a + b,
                    11 => a - b,
                    12 => {
                        if b == 0.0 {
                            0.0
                        } else {
                            a / b
                        }
                    }
                    15 => f64::from(u8::from(a.total_cmp(&b).is_eq())),
                    _ => a * b,
                })?;
            }
            5 | 9 | 14 | 26 => {
                let a = self.pop()?;
                self.push(match b1 {
                    5 => f64::from(u8::from(a == 0.0)),
                    9 => a.abs(),
                    14 => -a,
                    _ => a.abs().sqrt(),
                })?;
            }
            18 => {
                self.pop()?;
            }
            27 => {
                let a = self.pop()?;
                self.push(a)?;
                self.push(a)?;
            }
            28 => {
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(b)?;
                self.push(a)?;
            }
            23 => self.push(0.5)?,
            20 | 21 => {
                let i = self.pop()?;
                let slot = usize::try_from(int(i))
                    .ok()
                    .filter(|&i| i < TRANSIENT)
                    .ok_or(Error::Malformed)?;
                if b1 == 20 {
                    let v = self.pop()?;
                    *self.transient.get_mut(slot).ok_or(Error::Malformed)? = v;
                } else {
                    let v = *self.transient.get(slot).ok_or(Error::Malformed)?;
                    self.push(v)?;
                }
            }
            22 => {
                let v2 = self.pop()?;
                let v1 = self.pop()?;
                let s2 = self.pop()?;
                let s1 = self.pop()?;
                self.push(if v1 <= v2 { s1 } else { s2 })?;
            }
            29 => {
                let i = self.pop()?;
                let len = self.stack.len;
                let from = usize::try_from(int(i).max(0))
                    .ok()
                    .and_then(|i| len.checked_sub(i.checked_add(1)?));
                let v = from
                    .and_then(|f| self.stack.slice().get(f))
                    .copied()
                    .ok_or(Error::Malformed)?;
                self.push(v)?;
            }
            30 => {
                let j = int(self.pop()?);
                let n = usize::try_from(int(self.pop()?)).map_err(|_e| Error::Malformed)?;
                let end = self.stack.len;
                let start = end.checked_sub(n).ok_or(Error::Malformed)?;
                let count = i64::try_from(n).map_err(|_e| Error::Malformed)?;
                // (Of none there is nothing to roll.)
                if let Some(shift) = j.checked_rem_euclid(count) {
                    let shift = usize::try_from(shift).map_err(|_e| Error::Malformed)?;
                    let old = self.stack.values;
                    // Each goes `shift` places up, and from the top to the bottom.
                    let from = end.saturating_sub(shift);
                    let rolled = old.get(from..end).into_iter().chain(old.get(start..from));
                    let part = self.stack.values.get_mut(start..end).ok_or(Error::Malformed)?;
                    for (to, from) in part.iter_mut().zip(rolled.flatten()) {
                        *to = *from;
                    }
                }
            }
            // Deprecated or reserved: dotsection does nothing; others are errors.
            0 => self.stack.clear(),
            _ => return Err(Error::Malformed),
        }
        Ok(())
    }
}
