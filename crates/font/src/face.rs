//! A font file whatever its kind: TrueType or CFF outlines, alone or one of a collection.

use crate::layout::{Char, Glyph, Layout, Shaping};
use crate::picture;
use crate::reader::Reader;
use crate::truetype::{CmapKind, Tables};
use crate::vary::{self, Vary};
use crate::{Error, Fuel, Outline, cff, truetype};

/// The most fuel finding one glyph's width at a place on the axes may take. (More than the largest real fonts need; one that asks for more
/// has the width it has without axes.)
const ADVANCE_FUEL: u64 = 1 << 12;
/// The most names of a font that are looked at.
const MAX_NAMES: u16 = 1024;

/// Heights and lines of a font, in its units, up from the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Metrics {
    /// The highest letters reach, and the lowest (less than 0).
    pub ascent: i16,
    pub descent: i16,
    /// What the font wants left free between two lines, besides.
    pub line_gap: i16,
    /// The height of an `x`.
    pub x_height: i16,
    /// The middle of the underline, and how thick it is.
    pub underline: i16,
    pub underline_thickness: i16,
    /// The middle of a line struck through.
    pub strikeout: i16,
    /// How far down the small letters below a line go, and up those above it.
    pub subscript: i16,
    pub superscript: i16,
}

/// What a font looks like among those of its family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// 100 (thin) to 900 (black); 400 is regular.
    pub weight: u16,
    /// 1 (condensed most) to 9; 5 is normal.
    pub width: u16,
    pub italic: bool,
}

/// A font.
#[derive(Debug, Clone)]
pub struct Face<'a> {
    data: &'a [u8],
    tables: Tables,
    font: truetype::Font<&'a [u8]>,
    /// Its outlines, when they are not TrueType's.
    cff: Option<cff::Font<&'a [u8]>>,
    metrics: Metrics,
    layout: Layout<'a>,
    vary: vary::Tables<'a>,
    /// Where it stands on its axes, if it has any and has been set there.
    place: Vec<f64>,
}

/// The number of 16 bits at `at`, or 0.
fn word(table: &[u8], at: usize) -> i16 {
    Reader::at(table, at).and_then(|mut r| r.i16_be()).unwrap_or(0)
}

impl<'a> Face<'a> {
    /// Reads the font numbered `index` of the file in `data`: 0 but in a collection.
    ///
    /// # Errors
    /// [`Error`], when it is not there or lacks what every font has.
    pub fn parse(data: &'a [u8], index: u32) -> Result<Self, Error> {
        let mut r = Reader::new(data);
        let start = if r.array::<4>()? == *b"ttcf" {
            r.skip(4)?;
            if index >= r.u32_be()? {
                return Err(Error::Malformed);
            }
            r.skip(usize::try_from(index).unwrap_or(usize::MAX).saturating_mul(4))?;
            r.offset()?
        } else if index == 0 {
            0
        } else {
            return Err(Error::Malformed);
        };
        let tables = Tables::read(data, start)?;
        let cff = tables.bytes(data, *b"CFF ");
        let cff = if cff.is_empty() { None } else { Some(cff::Font::parse(cff)?) };
        let font = {
            // (A font of pictures alone has neither.)
            let drawn = cff.is_none() && tables.get(data, *b"glyf").is_some();
            truetype::Font::with(data, &tables, drawn)
        }?;
        let metrics = metrics(data, &tables, font.units_per_em());
        let layout = Layout {
            gdef: tables.bytes(data, *b"GDEF"),
            gsub: tables.bytes(data, *b"GSUB"),
            gpos: tables.bytes(data, *b"GPOS"),
            kern: tables.bytes(data, *b"kern"),
            place: &[],
        };
        let vary = vary::Tables {
            fvar: tables.bytes(data, *b"fvar"),
            avar: tables.bytes(data, *b"avar"),
            gvar: tables.bytes(data, *b"gvar"),
            hvar: tables.bytes(data, *b"HVAR"),
        };
        Ok(Self { data, tables, font, cff, metrics, layout, vary, place: Vec::new() })
    }

    /// Units a side of the square a glyph is designed in.
    #[must_use]
    pub fn units_per_em(&self) -> u16 {
        self.font.units_per_em()
    }

    #[must_use]
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    #[must_use]
    pub fn style(&self) -> Style {
        let os2 = self.tables.bytes(self.data, *b"OS/2");
        let head = self.tables.bytes(self.data, *b"head");
        let mac = word(head, 44);
        let (weight, width) = if os2.is_empty() {
            (if mac & 1 != 0 { 700 } else { 400 }, 5)
        } else {
            (word(os2, 4).unsigned_abs(), word(os2, 6).unsigned_abs())
        };
        // Italic, or oblique.
        let italic = if os2.is_empty() { mac & 2 != 0 } else { word(os2, 62) & 0x0201 != 0 };
        Style { weight: weight.clamp(1, 1000), width: width.clamp(1, 9), italic }
    }

    /// Whether it has forms between those it says ([`Style`]), and [`Self::set`] can choose one.
    #[must_use]
    pub fn varies(&self) -> bool {
        !self.vary.fvar.is_empty()
    }

    /// Takes the form at one place on the font's axes: each named, and how far along. Axes not named
    /// are where the font has them; those it has not, and what is past an end, change nothing.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn set(&mut self, axes: &[([u8; 4], f64)]) -> Result<(), Error> {
        self.place = vary::place(&self.vary, axes)?;
        if self.place.iter().all(|&at| at == 0.0) {
            self.place.clear();
        }
        Ok(())
    }

    fn at_place(&self) -> Option<Vary<'_>> {
        (!self.place.is_empty()).then_some(Vary { gvar: self.vary.gvar, place: &self.place })
    }

    /// Whether it has glyphs in colours ([`Self::picture`]).
    #[must_use]
    pub fn has_pictures(&self) -> bool {
        self.pictures().any()
    }

    pub(crate) fn pictures(&self) -> picture::Tables<'a> {
        let of = |tag| self.tables.bytes(self.data, tag);
        picture::Tables {
            colr: of(*b"COLR"),
            cpal: of(*b"CPAL"),
            svg: of(*b"SVG "),
            sbix: of(*b"sbix"),
            cblc: of(*b"CBLC"),
            cbdt: of(*b"CBDT"),
        }
    }

    /// The font's family names, each in the bytes the file has: `keep` is given them as characters, one
    /// name at a time.
    pub fn families(&self, mut keep: impl FnMut(&mut dyn Iterator<Item = char>)) {
        let name = self.tables.bytes(self.data, *b"name");
        let mut read = || -> Result<(), Error> {
            let mut r = Reader::new(name);
            r.skip(2)?;
            let (count, strings) = (r.u16_be()?, r.u16_be()?);
            for _ in 0..count.min(MAX_NAMES) {
                let (platform, encoding) = (r.u16_be()?, r.u16_be()?);
                r.skip(2)?;
                let (id, len, at) = (r.u16_be()?, r.u16_be()?, r.u16_be()?);
                // 1 is the family, 16 the same without what style it is.
                if id != 1 && id != 16 {
                    continue;
                }
                let from = usize::from(strings).saturating_add(usize::from(at));
                let Ok(bytes) = Reader::at(name, from).and_then(|mut r| r.take(len.into())) else {
                    continue;
                };
                if platform == 1 && encoding == 0 {
                    keep(&mut bytes.iter().filter(|b| b.is_ascii()).map(|&b| char::from(b)));
                } else if platform == 0 || platform == 3 {
                    let units = bytes.as_chunks::<2>().0.iter().map(|&b| u16::from_be_bytes(b));
                    keep(&mut char::decode_utf16(units).filter_map(Result::ok));
                }
            }
            Ok(())
        };
        // (Names after one that is wrong are not read.)
        let _read = read();
    }

    /// The glyph of a character, if the font has one.
    #[must_use]
    pub fn glyph(&self, c: char) -> Option<u16> {
        let code = u32::from(c);
        let symbol = code.checked_add(0xF000).filter(|_| code < 0x100);
        self.font
            .lookup(CmapKind::Unicode, code)
            .or_else(|| self.font.lookup(CmapKind::WindowsUnicode, code))
            .or_else(|| self.font.lookup(CmapKind::WindowsSymbol, symbol?))
            .or_else(|| self.font.lookup(CmapKind::MacRoman, code).filter(|_| c.is_ascii()))
    }

    /// How far a glyph moves the next, in font units. (In a font set on its axes this is some work, but never much.)
    #[must_use]
    pub fn advance(&self, glyph: u16) -> u16 {
        self.advance_with(glyph, &mut Fuel::new(ADVANCE_FUEL))
    }

    /// The same, paid for; what comes after fails if the fuel ran out.
    fn advance_paid(&self, glyph: u16, fuel: &mut Fuel) -> Result<u16, Error> {
        let most = fuel.remaining().min(ADVANCE_FUEL);
        let mut own = Fuel::new(most);
        let wide = self.advance_with(glyph, &mut own);
        fuel.spend(most.saturating_sub(own.remaining()))?;
        Ok(wide)
    }

    fn advance_with(&self, glyph: u16, fuel: &mut Fuel) -> u16 {
        let own = self.font.advance(glyph).unwrap_or(0);
        let Some(vary) = self.at_place() else { return own };
        let wide = vary::wider(self.vary.hvar, glyph, vary.place, fuel);
        let wide = wide.map(|more| f64::from(own) + more);
        let wide = wide.or_else(|| {
            // (By the glyph's own points; a font without `HVAR` is small.)
            self.font.advance_at(glyph, vary, fuel).ok()
        });
        wide.map_or(own, to_width)
    }

    /// How far a glyph moves the one under it, and how far its baseline is below its top, when they stand
    /// one under the other: as the font has it, or as high as its letters are.
    #[must_use]
    pub fn down(&self, glyph: u16) -> (i32, i32) {
        let high = i32::from(self.metrics.ascent).saturating_sub(i32::from(self.metrics.descent));
        let (vhea, vmtx) =
            (self.tables.bytes(self.data, *b"vhea"), self.tables.bytes(self.data, *b"vmtx"));
        let long = word(vhea, 34).unsigned_abs();
        let (origins, ascent) =
            (self.tables.bytes(self.data, *b"VORG"), i32::from(self.metrics.ascent));
        if vmtx.is_empty() || long == 0 {
            return (high, ascent);
        }
        let row = usize::from(glyph.min(long.saturating_sub(1))).saturating_mul(4);
        let advance = i32::from(word(vmtx, row).cast_unsigned());
        // (Where a font does not say where a glyph's top is, it is as far up as the letters go.)
        let count = usize::from(word(origins, 6).unsigned_abs());
        let at = |i: usize| 8usize.saturating_add(i.saturating_mul(4));
        let found = crate::layout::search(count, |i| {
            Some(crate::layout::word(origins, at(i))?.cmp(&glyph))
        });
        let origin = match found {
            Some(i) => i32::from(word(origins, at(i).saturating_add(2))),
            None if !origins.is_empty() => i32::from(word(origins, 4)),
            None => ascent.saturating_sub(high.saturating_sub(advance) / 2),
        };
        (advance, origin)
    }

    /// The outline of a glyph, in font units.
    ///
    /// # Errors
    /// [`Error`], when it is damaged or the fuel ran out.
    pub fn outline(&self, glyph: u16, fuel: &mut Fuel) -> Result<Outline, Error> {
        match &self.cff {
            None => self.font.outline_at(glyph, self.at_place(), fuel),
            Some(cff) => cff.outline(glyph, fuel),
        }
    }

    /// Sets a run of characters of one script and direction: which glyphs they are, and where each
    /// stands from the place the last one left.
    ///
    /// # Errors
    /// [`Error::Exhausted`]; a table that is wrong changes nothing.
    pub fn shape(&self, text: &[Char], how: Shaping, fuel: &mut Fuel) -> Result<Vec<Glyph>, Error> {
        let layout = Layout { place: &self.place, ..self.layout };
        layout.shape(
            text,
            how,
            &|c| self.nearest(c),
            &|glyph, fuel| self.advance_paid(glyph, fuel),
            fuel,
        )
    }

    /// A character's glyph; for a space or a hyphen that keeps a line together, that of the plain one if the font
    /// has no other.
    fn nearest(&self, c: char) -> Option<u16> {
        self.glyph(c).or_else(|| match c {
            '\u{A0}' => self.glyph(' '),
            '\u{2011}' => self.glyph('\u{2010}'),
            _ => None,
        })
    }
}

/// A width as fonts have them: a whole number, not less than 0.
fn to_width(v: f64) -> u16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is too large, less than 0 or no number for the nearest there is"
    )]
    let width = v.round() as u16;
    width
}

fn metrics(data: &[u8], tables: &Tables, em: u16) -> Metrics {
    let (os2, hhea, post) =
        (tables.bytes(data, *b"OS/2"), tables.bytes(data, *b"hhea"), tables.bytes(data, *b"post"));
    let em = i16::try_from(em).unwrap_or(i16::MAX);
    let part = |tenths: i16| em.saturating_div(10).saturating_mul(tenths);
    let typographic = (word(os2, 68), word(os2, 70), word(os2, 72));
    let across = (word(hhea, 4), word(hhea, 6), word(hhea, 8));
    // The first that says anything; and the typographic ones when the font asks for them.
    let asks = word(os2, 62) & 0x80 != 0;
    let known = |(up, down, _): (i16, i16, i16)| up != 0 || down != 0;
    let heights = if asks || !known(across) { typographic } else { across };
    let (ascent, descent, line_gap) =
        if known(heights) { heights } else { (part(8), part(2).saturating_neg(), 0) };
    let or = |v: i16, other: i16| if v == 0 { other } else { v };
    let underline_thickness = or(word(post, 10), em.saturating_div(12));
    let high = ascent.saturating_sub(descent);
    let x_height = if word(os2, 0) >= 2 { word(os2, 86) } else { 0 };
    let x_height = if x_height > 0 { x_height } else { high.saturating_div(20).saturating_mul(9) };
    Metrics {
        ascent,
        descent,
        line_gap: line_gap.max(0),
        x_height,
        underline: or(word(post, 8), em.saturating_div(9).saturating_neg()),
        underline_thickness,
        strikeout: or(word(os2, 28), x_height.saturating_div(2)),
        subscript: or(word(os2, 16), em.saturating_div(5)),
        superscript: or(word(os2, 24), em.saturating_div(3)),
    }
}
