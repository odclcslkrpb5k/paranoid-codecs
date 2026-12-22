//! Text (SVG 1.1, chapter 10, with SVG 2's words): characters gathered, given their places, set in
//! fonts the caller has, and drawn as shapes.
//!
//! From left to right only. What needs more is drawn as well as that allows, and the picture says it is
//! not whole.

use crate::canvas::Mask;
use crate::document::Tag;
use crate::draw::{Drawing, Place, TOLERANCE};
use crate::fonts::{Family, Query};
use crate::keys::{ByKey, Key};
use crate::shapes::shape;
use crate::style::{Stage, Style};
use crate::values::{Measure, Of, Values, path, transform};
use crate::{Error, push};
use paranoid_font::{Face, Fuel, Glyph, Op};
use paranoid_vector::{Path, Point, Transform};

/// Units of work a character, for each time all are gone through.
const CHAR_WORK: u64 = 64;
/// Units a question for a font by name, and for one that has a character: the caller looks through all
/// it has, the second time within them.
const FIND_WORK: u64 = 1 << 14;
const WITH_WORK: u64 = 1 << 18;
/// Units of work one of a font's fuel comes to, and the most fuel one glyph or line may take.
const FUEL_WORK: u64 = 16;
const MAX_FUEL: u64 = 1 << 18;
/// The most families asked for at a time.
const MAX_FAMILIES: usize = 16;
/// Units a font opened: its tables and names are read.
const OPEN_WORK: u64 = 1 << 14;

/// Where on a letter the line it stands on is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Baseline {
    Alphabetic,
    Before,
    Middle,
    Central,
    After,
    Hanging,
    Mathematical,
}

impl Baseline {
    pub(crate) fn named(text: &str) -> Option<Self> {
        Some(match text {
            "auto" | "alphabetic" | "baseline" => Self::Alphabetic,
            "before-edge" | "text-before-edge" => Self::Before,
            "middle" => Self::Middle,
            "central" => Self::Central,
            "after-edge" | "text-after-edge" | "ideographic" => Self::After,
            "hanging" => Self::Hanging,
            "mathematical" => Self::Mathematical,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    Start,
    Middle,
    End,
}

/// The fonts of one drawing.
#[derive(Debug, Default)]
pub(crate) struct Faces<'s> {
    open: Vec<Open<'s>>,
    asked: Vec<Asked<'s>>,
    /// The fonts for characters those asked for do not have: which was asked for, and which has it.
    others: Vec<(char, usize, Option<usize>)>,
}

#[derive(Debug)]
struct Open<'s> {
    data: &'s [u8],
    index: u32,
    face: Face<'s>,
}

#[derive(Debug, Clone, Copy)]
struct Asked<'s> {
    families: Option<&'s str>,
    weight: u16,
    width: u16,
    italic: bool,
    found: Option<usize>,
}

/// An element's part of a text.
#[derive(Clone, Copy)]
struct Span<'s> {
    style: Style<'s>,
    /// The spans whose lines it is under, over and through with.
    lines: [Option<usize>; 3],
    /// How far up it is moved: by so many of its font's steps up and down, and by a length.
    steps: (f64, f64),
    raised: f64,
    baseline: Baseline,
    /// How long it is to be, and whether its letters are stretched to be so.
    length: Option<(f64, bool)>,
    /// The `textPath` it is on.
    path: Option<usize>,
    /// Its element, and its characters.
    element: usize,
    from: usize,
    to: usize,
}

#[derive(Debug, Clone, Copy)]
struct Char {
    c: char,
    span: usize,
    x: Option<f64>,
    y: Option<f64>,
    dx: f64,
    dy: f64,
    rotate: f64,
}

/// A glyph, sized.
#[derive(Debug, Clone, Copy)]
struct Set {
    font: usize,
    id: u16,
    /// The first of its characters.
    char: usize,
    span: usize,
    /// How wide it is, and how far it moves the next.
    width: f64,
    advance: f64,
    /// How much wider than its own it is drawn.
    stretch: f64,
    hidden: bool,
}

/// A text put in its place: parts of one look, in the order they are painted.
pub(crate) struct Laid<'s> {
    pub(crate) parts: Vec<(Style<'s>, Path)>,
    /// The cells of its letters, which its box is around.
    pub(crate) cells: Path,
}

struct Gathered<'s> {
    chars: Vec<Char>,
    spans: Vec<Span<'s>>,
    /// The last character is a space; and one that may go when nothing follows.
    space: bool,
    loose: bool,
}

/// A line that text goes along: the corners, and how far along each is.
struct Line {
    corners: Vec<(f64, Point)>,
    length: f64,
}

impl Line {
    /// The place `at` along it, and the direction there.
    fn at(&self, at: f64) -> Option<(Point, Point)> {
        if !(0.0..=self.length).contains(&at) {
            return None;
        }
        let next = self.corners.partition_point(|corner| corner.0 < at).max(1);
        let (a, b) = (self.corners.get(next.checked_sub(1)?)?, self.corners.get(next)?);
        let long = b.0 - a.0;
        if long <= 0.0 {
            return None;
        }
        let way = Point::new((b.1.x - a.1.x) / long, (b.1.y - a.1.y) / long);
        let on = at - a.0;
        Some((Point::new(a.1.x + way.x * on, a.1.y + way.y * on), way))
    }
}

/// Whether a character is of a script that is written from right to left, or whose letters change by
/// those beside them.
fn needs_more(c: char) -> bool {
    matches!(u32::from(c),
        0x0300..=0x036F | 0x0590..=0x08FF | 0x0900..=0x109F | 0x1780..=0x17FF
        | 0x200D | 0x202A..=0x202E | 0x2066..=0x2069 | 0xFB1D..=0xFDFF | 0xFE00..=0xFE0F | 0xFE70..=0xFEFE)
}

/// Letters of a script whose words are written in one go are not set apart.
fn is_joined(c: char) -> bool {
    matches!(u32::from(c), 0x0600..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE)
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The families a list names, as many as there is room for.
fn families(text: &str) -> ([Family<'_>; MAX_FAMILIES], usize) {
    let mut out = [Family::Serif; MAX_FAMILIES];
    let mut len = 0usize;
    for (name, slot) in text.split(',').zip(&mut out) {
        let name = name.trim();
        *slot = match name {
            "serif" => Family::Serif,
            "sans-serif" => Family::SansSerif,
            "cursive" => Family::Cursive,
            "fantasy" => Family::Fantasy,
            "monospace" => Family::Monospace,
            _ => Family::Name(name.trim_matches(['"', '\''])),
        };
        len = len.saturating_add(1);
    }
    (out, len)
}

/// Adds a box, from its corner at the top left, as `to` turns it.
fn add_box(path: &mut Path, to: &Transform, at: Point, size: (f64, f64)) -> Result<(), Error> {
    let corner = |x: f64, y: f64| to.apply(Point::new(at.x + x, at.y + y));
    path.move_to(corner(0.0, 0.0))?;
    path.line_to(corner(size.0, 0.0))?;
    path.line_to(corner(size.0, size.1))?;
    path.line_to(corner(0.0, size.1))?;
    path.close()?;
    Ok(())
}

impl<'s> Drawing<'s> {
    pub(crate) fn text(
        &mut self,
        element: usize,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        let laid = self.lay(element, place)?;
        if laid.cells.is_empty() {
            return Ok(());
        }
        self.apart(given, place, false, &|this, place| {
            if this.measured.is_some() {
                return this.measure(&laid.cells, place);
            }
            for (style, path) in &laid.parts {
                let style = Style { crisp: place.style.crisp_text, ..*style };
                let place = Place { style, ..*place };
                for stage in style.order {
                    match stage {
                        Stage::Fill => this.fill(path, &laid.cells, &place)?,
                        Stage::Stroke => this.stroke(path, &laid.cells, None, &place)?,
                        Stage::Markers => {}
                    }
                }
            }
            Ok(())
        })
    }

    /// What a text leaves open as part of a clip path.
    pub(crate) fn text_open(
        &mut self,
        element: usize,
        place: &Place<'s, '_>,
    ) -> Result<Option<Mask>, Error> {
        let laid = self.lay(element, place)?;
        let mut open = None;
        for (style, path) in &laid.parts {
            let outline = path.flatten(&place.to_pixels, TOLERANCE, &mut self.meter)?;
            let part = self.open(&outline, style.clip_rule)?;
            open = self.both(open, part)?;
        }
        Ok(open)
    }

    fn lay(&mut self, element: usize, place: &Place<'s, '_>) -> Result<Laid<'s>, Error> {
        let mut laid = Laid { parts: Vec::new(), cells: Path::new() };
        let mut all = Gathered { chars: Vec::new(), spans: Vec::new(), space: true, loose: false };
        let mut preserve = false;
        let mut at = Some(element);
        while let Some(i) = at {
            self.meter.spend(CHAR_WORK)?;
            if let Some(space) = self.given.one(i, Key::Space, &mut self.meter)? {
                preserve = space == "preserve";
                break;
            }
            at = self.document.elements.get(i).and_then(|e| e.parent);
        }
        if place.style.vertical {
            self.complete = false;
        }
        let outside = place.style.lines;
        let first = Span {
            style: place.style,
            lines: outside.map(|line| line.then_some(0)),
            steps: (0.0, 0.0),
            raised: 0.0,
            baseline: self.baseline(element, &place.style)?,
            length: Self::wanted(&self.given.of(element, &mut self.meter)?, &place.measure()),
            path: None,
            element,
            from: 0,
            to: 0,
        };
        self.gather(&mut all, element, first, preserve, place, place.depth)?;
        if all.loose {
            all.chars.pop();
            let len = all.chars.len();
            for span in &mut all.spans {
                span.from = span.from.min(len);
                span.to = span.to.min(len);
            }
        }
        self.position(&mut all, place)?;
        self.set(&all, place, &mut laid)?;
        Ok(laid)
    }

    /// Where the letters of an element stand: its own to say, or what goes for the text.
    fn baseline(&mut self, element: usize, style: &Style<'s>) -> Result<Baseline, Error> {
        let mut at = Some(element);
        while let Some(i) = at {
            self.meter.spend(CHAR_WORK)?;
            match self.given.one(i, Key::AlignmentBaseline, &mut self.meter)?.map(str::trim) {
                Some("inherit") => at = self.document.elements.get(i).and_then(|e| e.parent),
                None | Some("auto" | "baseline") => break,
                Some(own) => return Ok(Baseline::named(own).unwrap_or(style.baseline)),
            }
        }
        Ok(style.baseline)
    }

    /// How long an element says its text is to be.
    fn wanted(given: &ByKey<&'s str>, measure: &Measure) -> Option<(f64, bool)> {
        let length = measure.length(given.get(Key::TextLength)?.trim(), Of::Width)?;
        let stretched = given.get(Key::LengthAdjust).map(str::trim) == Some("spacingAndGlyphs");
        (length >= 0.0).then_some((length, stretched))
    }

    /// Adds an element as a span, with what is in it.
    fn gather(
        &mut self,
        all: &mut Gathered<'s>,
        element: usize,
        mut span: Span<'s>,
        preserve: bool,
        place: &Place<'s, '_>,
        depth: usize,
    ) -> Result<(), Error> {
        if depth >= self.limits.max_depth {
            self.complete = false;
            return Ok(());
        }
        let number = all.spans.len();
        span.element = element;
        span.from = all.chars.len();
        push(&mut all.spans, span)?;
        let mut child = self.document.elements.get(element).and_then(|e| e.first_child);
        while let Some(i) = child {
            self.meter.spend(CHAR_WORK)?;
            let Some(found) = self.document.elements.get(i) else { break };
            child = found.next;
            let tag = found.tag;
            if tag == Tag::Characters {
                self.characters(all, i, number, preserve)?;
                continue;
            }
            // (A path within a path is none.)
            let may = matches!(tag, Tag::Tspan | Tag::A | Tag::Tref)
                || (tag == Tag::TextPath && span.path.is_none());
            if !may {
                continue;
            }
            let given = self.given.of(i, &mut self.meter)?;
            let around = Style { lines: [false; 3], ..span.style };
            let style = around.within(&given, place.view);
            if !style.shown {
                continue;
            }
            let measure = Measure { font_size: style.font_size, ..place.measure() };
            let baseline = self.baseline(i, &style)?;
            let length = Self::wanted(&given, &measure);
            let mut inner = Span { style, baseline, length, ..span };
            let next = all.spans.len();
            for (line, own) in inner.lines.iter_mut().zip(style.lines) {
                if own {
                    *line = Some(next);
                }
            }
            match given.get(Key::BaselineShift).map(str::trim) {
                None | Some("baseline" | "inherit") => {}
                Some("sub") => inner.steps.1 += style.font_size,
                Some("super") => inner.steps.0 += style.font_size,
                Some(length) => {
                    let size = style.font_size;
                    let of = Measure { height: size, ..measure };
                    inner.raised += of.length(length, Of::Height).unwrap_or(0.0);
                }
            }
            if tag == Tag::TextPath {
                inner.path = Some(i);
            }
            let preserve = given.get(Key::Space).map_or(preserve, |space| space == "preserve");
            if tag == Tag::Tref {
                self.referred(all, i, inner, &given, preserve, depth)?;
            } else {
                let before = (all.chars.len(), all.spans.len());
                self.gather(all, i, inner, preserve, place, depth.saturating_add(1))?;
                if tag == Tag::TextPath {
                    // Space on a path and beside it is not one. On no path nothing is there.
                    (all.space, all.loose) = (false, false);
                    if self.line(i, place)?.is_none() {
                        all.chars.truncate(before.0);
                        all.spans.truncate(before.1);
                    }
                }
            }
        }
        if let Some(span) = all.spans.get_mut(number) {
            span.to = all.chars.len();
        }
        Ok(())
    }

    /// The characters of the element a `tref` names, without how they look there.
    fn referred(
        &mut self,
        all: &mut Gathered<'s>,
        element: usize,
        mut span: Span<'s>,
        given: &ByKey<&'s str>,
        preserve: bool,
        depth: usize,
    ) -> Result<(), Error> {
        let id = given.get(Key::Href).and_then(|href| href.trim().strip_prefix('#'));
        let Some(target) = id.and_then(|id| self.document.find(id)) else { return Ok(()) };
        let number = all.spans.len();
        span.element = element;
        span.from = all.chars.len();
        push(&mut all.spans, span)?;
        // Down and along, back up to where it began.
        let mut at = target;
        let mut down = depth;
        'all: loop {
            self.meter.spend(CHAR_WORK)?;
            let Some(found) = self.document.elements.get(at) else { break };
            if found.tag == Tag::Characters {
                self.characters(all, at, number, preserve)?;
            }
            if let Some(first) = found.first_child {
                at = first;
                down = down.saturating_add(1);
                continue;
            }
            loop {
                if at == target {
                    break 'all;
                }
                self.meter.spend(1)?;
                let Some(found) = self.document.elements.get(at) else { break 'all };
                if let Some(next) = found.next {
                    at = next;
                    break;
                }
                let Some(parent) = found.parent else { break 'all };
                at = parent;
            }
        }
        if let Some(span) = all.spans.get_mut(number) {
            span.to = all.chars.len();
        }
        Ok(())
    }

    fn characters(
        &mut self,
        all: &mut Gathered<'s>,
        element: usize,
        span: usize,
        preserve: bool,
    ) -> Result<(), Error> {
        let document = self.document;
        let text = document.elements.get(element).and_then(|e| document.texts.get(e.text?));
        let text = text.map(AsRef::as_ref).unwrap_or_default();
        self.meter.spend(count(text.len()).saturating_mul(CHAR_WORK))?;
        for c in text.chars() {
            let c = if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c };
            let space = c == ' ';
            if space && all.space && !preserve {
                continue;
            }
            all.space = space;
            all.loose = space && !preserve;
            let none = Char { c, span, x: None, y: None, dx: 0.0, dy: 0.0, rotate: 0.0 };
            push(&mut all.chars, none)?;
            self.complete &= !needs_more(c);
        }
        Ok(())
    }

    /// Gives characters the places their elements say, those within before those around.
    fn position(&mut self, all: &mut Gathered<'s>, place: &Place<'s, '_>) -> Result<(), Error> {
        for span in &all.spans {
            let given = self.given.of(span.element, &mut self.meter)?;
            let measure = Measure { font_size: span.style.font_size, ..place.measure() };
            let on_path = span.path == Some(span.element);
            for key in [Key::X, Key::Y, Key::Dx, Key::Dy, Key::Rotate] {
                let Some(list) = given.get(key) else { continue };
                if on_path && key != Key::Rotate {
                    continue;
                }
                let of = if matches!(key, Key::X | Key::Dx) { Of::Width } else { Of::Height };
                self.meter.spend(count(list.len()).saturating_mul(16))?;
                let read = |values: &mut Values<'_>| {
                    let value = if key == Key::Rotate {
                        values.space();
                        values.number()
                    } else {
                        measure.read(values, of)
                    };
                    values.comma();
                    value
                };
                // One that is wrong anywhere is none.
                let mut values = Values::new(list);
                while !values.is_done() {
                    if read(&mut values).is_none() {
                        break;
                    }
                }
                if !values.is_done() {
                    continue;
                }
                let mut values = Values::new(list);
                let mut turned = None;
                for char in all.chars.get_mut(span.from..span.to).unwrap_or_default() {
                    self.meter.spend(CHAR_WORK)?;
                    let mut value = if values.is_done() { None } else { read(&mut values) };
                    if key == Key::Rotate {
                        // The last is for all that follow.
                        turned = value.or(turned);
                        value = turned;
                    }
                    let Some(v) = value else { break };
                    #[expect(clippy::wildcard_enum_match_arm, reason = "one of five keys")]
                    match key {
                        Key::X => char.x = Some(v),
                        Key::Y => char.y = Some(v),
                        Key::Dx => char.dx = v,
                        Key::Dy => char.dy = v,
                        _ => char.rotate = v,
                    }
                }
            }
        }
        Ok(())
    }

    // Fonts.

    /// The font for `style`, as a number of those open.
    fn font(&mut self, style: &Style<'s>) -> Result<Option<(usize, Option<usize>)>, Error> {
        let alike = |a: &Asked<'s>| {
            (a.families, a.weight, a.width, a.italic)
                == (style.families, style.weight, style.width, style.italic)
        };
        self.meter.spend(count(self.faces.asked.len()).saturating_mul(4))?;
        if let Some(i) = self.faces.asked.iter().position(alike) {
            return Ok(self.faces.asked.get(i).map(|asked| (i, asked.found)));
        }
        self.meter.spend(FIND_WORK)?;
        let (names, len) = families(style.families.unwrap_or_default());
        let query = Self::query(style, names.get(..len).unwrap_or_default());
        let found = self.fonts.find(&query);
        let found = self.opened(found)?;
        if let Some(open) = found.and_then(|i| self.faces.open.get(i)) {
            // The form asked for is not drawn yet, nor are small capitals.
            self.complete &= !open.face.varies() && !style.small_caps;
        }
        let i = self.faces.asked.len();
        let (families, weight, width, italic) =
            (style.families, style.weight, style.width, style.italic);
        push(&mut self.faces.asked, Asked { families, weight, width, italic, found })?;
        Ok(Some((i, found)))
    }

    fn query<'q>(style: &Style<'_>, families: &'q [Family<'q>]) -> Query<'q> {
        Query { families, weight: style.weight, width: style.width, italic: style.italic }
    }

    fn opened(&mut self, font: Option<crate::Font<'s>>) -> Result<Option<usize>, Error> {
        let Some(font) = font else { return Ok(None) };
        let same = |open: &Open<'_>| std::ptr::eq(open.data, font.data) && open.index == font.index;
        self.meter.spend(count(self.faces.open.len()).saturating_mul(4))?;
        if let Some(i) = self.faces.open.iter().position(same) {
            return Ok(Some(i));
        }
        self.meter.spend(OPEN_WORK)?;
        let face = match Face::parse(font.data, font.index) {
            Ok(face) => face,
            Err(paranoid_font::Error::OutOfMemory) => return Err(Error::OutOfMemory),
            Err(_) => return Ok(None),
        };
        push(&mut self.faces.open, Open { data: font.data, index: font.index, face })?;
        Ok(self.faces.open.len().checked_sub(1))
    }

    /// The font a character is set in, and its glyph there; the glyph for what is missing when none
    /// has it.
    fn font_of(&mut self, c: char, style: &Style<'s>) -> Result<Option<(usize, u16)>, Error> {
        let Some((asked, own)) = self.font(style)? else { return Ok(None) };
        let glyph = |this: &Self, font: Option<usize>| {
            let glyph = this.faces.open.get(font?)?.face.glyph(c)?;
            Some((font?, glyph))
        };
        self.meter.spend(CHAR_WORK)?;
        if let Some(found) = glyph(self, own) {
            return Ok(Some(found));
        }
        self.meter.spend(count(self.faces.others.len()).saturating_mul(2))?;
        let known = self.faces.others.iter().find(|other| (other.0, other.1) == (c, asked));
        let other = if let Some(known) = known {
            known.2
        } else {
            self.meter.spend(WITH_WORK)?;
            let (names, len) = families(style.families.unwrap_or_default());
            let query = Self::query(style, names.get(..len).unwrap_or_default());
            let found = self.fonts.with(c, &query);
            let found = self.opened(found)?;
            push(&mut self.faces.others, (c, asked, found))?;
            found
        };
        if let Some(found) = glyph(self, other) {
            return Ok(Some(found));
        }
        self.complete = false;
        Ok(own.map(|own| (own, 0)))
    }

    /// Does something with fuel, and takes what it used from the drawing's work.
    fn with_fuel<T>(
        meter: &mut paranoid_vector::Meter,
        run: impl FnOnce(&mut Fuel) -> Result<T, paranoid_font::Error>,
    ) -> Result<Option<T>, Error> {
        let mut fuel = Fuel::new(MAX_FUEL);
        let result = run(&mut fuel);
        let used = MAX_FUEL.saturating_sub(fuel.remaining());
        meter.spend(used.saturating_mul(FUEL_WORK))?;
        match result {
            Ok(done) => Ok(Some(done)),
            Err(paranoid_font::Error::OutOfMemory) => Err(Error::OutOfMemory),
            Err(_) => Ok(None),
        }
    }

    // Setting.

    /// Sets every chunk: the characters from one with a place of its own to the next.
    fn set(
        &mut self,
        all: &Gathered<'s>,
        place: &Place<'s, '_>,
        laid: &mut Laid<'s>,
    ) -> Result<(), Error> {
        let mut pen = Point::default();
        let mut from = 0usize;
        while let Some(first) = all.chars.get(from) {
            let path_of = |char: &Char| all.spans.get(char.span).and_then(|span| span.path);
            let path = path_of(first);
            let rest = all.chars.get(from.saturating_add(1)..).unwrap_or_default();
            self.meter.spend(CHAR_WORK)?;
            let more = rest.iter().position(|char| {
                path_of(char) != path || char.x.is_some() || (path.is_none() && char.y.is_some())
            });
            let to = from.saturating_add(1).saturating_add(more.unwrap_or(rest.len()));
            self.meter.spend(count(to.saturating_sub(from)).saturating_mul(CHAR_WORK))?;
            let mut glyphs = self.shaped(all, from, to)?;
            self.space(all, &mut glyphs)?;
            // From the least place a letter begins at to the greatest one ends at.
            let (mut low, mut high, mut at) = (0.0f64, 0.0f64, 0.0);
            for (n, glyph) in glyphs.iter().enumerate() {
                if n > 0 {
                    at += all.chars.get(glyph.char).map_or(0.0, |char| char.dx);
                }
                low = low.min(at);
                at += glyph.advance;
                high = high.max(at);
            }
            let anchor = all.spans.get(first.span).map_or(Anchor::Start, |s| s.style.anchor);
            let back = match anchor {
                Anchor::Start => low,
                Anchor::Middle => low.midpoint(high),
                Anchor::End => high,
            };
            pen.x = first.x.unwrap_or(pen.x) - back;
            pen.y = first.y.unwrap_or(pen.y);
            let mut line = None;
            if let Some(path) = path {
                let Some((found, start)) = self.line(path, place)? else {
                    from = to;
                    continue;
                };
                pen = Point::new(start + first.x.unwrap_or(0.0) - back, 0.0);
                line = Some(found);
            }
            let end = self.put(all, &glyphs, (from, to), pen, line.as_ref(), laid)?;
            pen = end;
            from = to;
        }
        Ok(())
    }

    /// The glyphs of some characters, by runs of one font.
    fn shaped(&mut self, all: &Gathered<'s>, from: usize, to: usize) -> Result<Vec<Set>, Error> {
        let mut out: Vec<Set> = Vec::new();
        let mut run: Vec<Glyph> = Vec::new();
        // What the run is set in: the font, its size, and whether letters join and move together.
        let mut of: Option<(usize, f64, bool, bool)> = None;
        for i in from..=to {
            let char = all.chars.get(i).filter(|_| i < to);
            let mut next = None;
            if let Some(char) = char
                && let Some(span) = all.spans.get(char.span)
            {
                let style = &span.style;
                let Some((font, id)) = self.font_of(char.c, style)? else {
                    self.complete = false;
                    continue;
                };
                let key = (font, style.font_size, style.letter_spacing == 0.0, style.kerning);
                let advance =
                    self.faces.open.get(font).map_or(0, |open| i32::from(open.face.advance(id)));
                let apart =
                    char.dx != 0.0 || char.dy != 0.0 || char.x.is_some() || char.y.is_some();
                next = Some((key, Glyph { id, cluster: i, advance, apart }));
            }
            if next.map(|(key, _)| key) != of
                && let Some((font, size, ligatures, kerning)) = of
            {
                if let Some(open) = self.faces.open.get(font) {
                    let shaped = Self::with_fuel(&mut self.meter, |fuel| {
                        open.face.shape(&mut run, ligatures, kerning, fuel)
                    })?;
                    self.complete &= shaped.is_some();
                    let scale = size / f64::from(open.face.units_per_em());
                    for glyph in &run {
                        let span = all.chars.get(glyph.cluster).map_or(0, |char| char.span);
                        let width = f64::from(glyph.advance) * scale;
                        push(
                            &mut out,
                            Set {
                                font,
                                id: glyph.id,
                                char: glyph.cluster,
                                span,
                                width,
                                advance: width,
                                stretch: 1.0,
                                hidden: false,
                            },
                        )?;
                    }
                }
                run.clear();
            }
            if let Some((key, glyph)) = next {
                of = Some(key);
                push(&mut run, glyph)?;
            }
        }
        Ok(out)
    }

    /// Sets glyphs apart by `letter-spacing`, `word-spacing` and `textLength`.
    fn space(&mut self, all: &Gathered<'s>, glyphs: &mut [Set]) -> Result<(), Error> {
        let last = glyphs.len().saturating_sub(1);
        for (i, glyph) in glyphs.iter_mut().enumerate() {
            let (Some(char), Some(span)) = (all.chars.get(glyph.char), all.spans.get(glyph.span))
            else {
                continue;
            };
            // Past the last there is nothing to keep away from.
            if i < last && !is_joined(char.c) {
                glyph.advance += span.style.letter_spacing;
            }
            if matches!(char.c, ' ' | '\u{A0}') {
                glyph.advance += span.style.word_spacing;
            }
            if glyph.advance < 0.0 && span.style.letter_spacing < 0.0 {
                glyph.advance = 0.0;
                glyph.hidden = true;
            }
        }
        // The outermost that says how long it is to be is made so.
        for span in &all.spans {
            self.meter.spend(CHAR_WORK)?;
            let Some((length, stretched)) = span.length else { continue };
            self.meter.spend(count(glyphs.len()).saturating_mul(8))?;
            let within = |glyph: &&mut Set| (span.from..span.to).contains(&glyph.char);
            let mut number = 0.0f64;
            let mut width = 0.0;
            for glyph in glyphs.iter_mut().filter(within) {
                number += 1.0;
                width += glyph.width;
            }
            if number < 2.0 {
                continue;
            }
            for glyph in glyphs.iter_mut().filter(within) {
                if !stretched {
                    glyph.advance = glyph.width + (length - width) / (number - 1.0);
                } else if width > 0.0 && length > 0.0 {
                    glyph.stretch = length / width;
                    glyph.width *= glyph.stretch;
                    glyph.advance = glyph.width;
                }
            }
        }
        Ok(())
    }

    /// The path a `textPath` names, its own transform, and how long it says it is.
    fn named_line(
        &mut self,
        given: &ByKey<&'s str>,
        measure: &Measure,
    ) -> Result<Option<(Path, Transform, Option<f64>)>, Error> {
        let id = given.get(Key::Href).and_then(|href| href.trim().strip_prefix('#'));
        let Some(target) = id.and_then(|id| self.document.find(id)) else { return Ok(None) };
        let Some(tag) = self.document.elements.get(target).map(|e| e.tag) else { return Ok(None) };
        let of = self.given.of(target, &mut self.meter)?;
        self.spend_shape(&of)?;
        let Some(path) = shape(tag, &of, measure)? else { return Ok(None) };
        let own = of.get(Key::Transform).and_then(transform).unwrap_or_default();
        let own = Self::about(of.get(Key::TransformOrigin), &own, measure);
        let said = of.get(Key::PathLength).and_then(|v| Values::new(v.trim()).number());
        Ok(Some((path, own, said)))
    }

    /// The line a `textPath` goes along, and how far along it text begins.
    fn line(
        &mut self,
        element: usize,
        place: &Place<'s, '_>,
    ) -> Result<Option<(Line, f64)>, Error> {
        let given = self.given.of(element, &mut self.meter)?;
        let measure = place.measure();
        // Its own path goes before one it names.
        let mut own = None;
        if let Some(data) = given.get(Key::Path) {
            self.meter.spend(count(data.len()).saturating_mul(16))?;
            own = Some(path(data)?).filter(|path| !path.is_empty());
        }
        let (path, own, said) = if let Some(path) = own {
            (path, Transform::IDENTITY, None)
        } else {
            let Some(named) = self.named_line(&given, &measure)? else { return Ok(None) };
            named
        };
        let tolerance = TOLERANCE / place.to_pixels.stretch();
        let outline = path.flatten(&own, tolerance, &mut self.meter)?;
        let mut line = Line { corners: Vec::new(), length: 0.0 };
        for (points, closed) in outline.contours() {
            self.meter.spend(count(points.len()).saturating_mul(8))?;
            let end = points.first().filter(|_| closed);
            let mut last: Option<Point> = None;
            for &p in points.iter().chain(end) {
                line.length += last.map_or(0.0, |last| (p.x - last.x).hypot(p.y - last.y));
                last = Some(p);
                push(&mut line.corners, (line.length, p))?;
            }
        }
        let mut start = 0.0;
        if let Some(offset) = given.get(Key::StartOffset) {
            let of_line = Measure { width: line.length, ..measure };
            start = of_line.length(offset.trim(), Of::Width).unwrap_or(0.0);
            // `pathLength` says how long the line is to be taken for.
            if let Some(said) = said.filter(|&said| said >= 0.0)
                && offset.bytes().all(|b| b != b'%')
            {
                // (Taken for nothing, it begins beyond it.)
                start = if said > 0.0 { start * line.length / said } else { f64::INFINITY };
            }
        }
        Ok((line.length > 0.0).then_some((line, start)))
    }

    /// Puts glyphs down one after the other, as shapes.
    fn put(
        &mut self,
        all: &Gathered<'s>,
        glyphs: &[Set],
        (from, to): (usize, usize),
        mut pen: Point,
        line: Option<&Line>,
        laid: &mut Laid<'s>,
    ) -> Result<Point, Error> {
        // Where what comes after begins: on a line, past the last letter there.
        let mut end = pen;
        let mut part = Part { span: usize::MAX, ..Part::default() };
        // The first character a letter stands for: that of the chunk, for the first.
        let mut first = from;
        let mut left = glyphs;
        while let Some((set, rest)) = left.split_first() {
            left = rest;
            let (Some(char), Some(span), Some(open)) =
                (all.chars.get(set.char), all.spans.get(set.span), self.faces.open.get(set.font))
            else {
                continue;
            };
            // Characters of a ligature move it too.
            let next = rest.first().map_or(to, |next| next.char).max(first);
            let begin = std::mem::replace(&mut first, next);
            for char in all.chars.get(begin..next).unwrap_or_default() {
                pen.x += char.dx;
                pen.y += char.dy;
            }
            let face = &open.face;
            let metrics = face.metrics();
            let size = span.style.font_size;
            let scale = size / f64::from(face.units_per_em());
            let units = |v: i16| f64::from(v) * scale;
            let whole = size.max(f64::MIN_POSITIVE);
            let up = span.raised + units(metrics.superscript) * (span.steps.0 / whole)
                - units(metrics.subscript) * (span.steps.1 / whole)
                - match span.baseline {
                    Baseline::Alphabetic => 0.0,
                    Baseline::Before => units(metrics.ascent),
                    Baseline::Middle => units(metrics.x_height) / 2.0,
                    Baseline::Central => units(metrics.ascent).midpoint(units(metrics.descent)),
                    Baseline::After => units(metrics.descent),
                    Baseline::Hanging => units(metrics.ascent) * 0.8,
                    Baseline::Mathematical => units(metrics.ascent) / 2.0,
                };
            let turn = Transform::rotate(char.rotate);
            let to_place = if let Some(line) = line {
                let half = set.width / 2.0;
                let Some((at, way)) = line.at(pen.x + half) else {
                    pen.x += set.advance;
                    part.end_row(&span.lines)?;
                    continue;
                };
                let along = Transform::new([way.x, way.y, -way.y, way.x, at.x, at.y]);
                along.after(&Transform::translate(-half, pen.y - up)).after(&turn)
            } else {
                Transform::translate(pen.x, pen.y - up).after(&turn)
            };
            pen.x += set.advance;
            end = if line.is_some() { to_place.apply(Point::new(set.width, 0.0)) } else { pen };
            if set.span != part.span {
                Self::finish(&mut part, all, laid)?;
                part.span = set.span;
            }
            let height = units(metrics.ascent) - units(metrics.descent);
            let top = Point::new(0.0, -units(metrics.ascent));
            add_box(&mut laid.cells, &to_place, top, (set.width, height))?;
            // Lines go on from letter to letter where the letters stay in a row.
            let straight = line.is_none() && char.rotate == 0.0;
            let goes_on = part.row.as_mut().filter(|row| {
                straight
                    && row.straight
                    && row.font == set.font
                    && (row.to.f - to_place.f).abs() < f64::EPSILON
            });
            if let Some(row) = goes_on {
                row.long = pen.x - row.to.e;
            } else {
                part.end_row(&span.lines)?;
                let heights = [metrics.underline, metrics.ascent, metrics.strikeout];
                part.row = Some(Row {
                    to: to_place,
                    long: if straight { set.advance } else { set.width },
                    font: set.font,
                    straight,
                    heights: heights.map(units),
                    thick: units(metrics.underline_thickness),
                });
            }
            if set.hidden || !span.style.visible {
                continue;
            }
            let outline = Self::with_fuel(&mut self.meter, |fuel| face.outline(set.id, fuel))?;
            let Some(outline) = outline else {
                self.complete = false;
                continue;
            };
            let seen = !char.c.is_whitespace() && !char.c.is_control();
            if seen && (outline.ops.is_empty() || face.has_pictures()) {
                // One that is to be a picture, or in colours.
                self.complete = false;
            }
            self.meter.spend(count(outline.ops.len()).saturating_mul(16))?;
            let to = to_place.after(&Transform::scale(scale * set.stretch, -scale));
            add_glyph(&mut part.shape, &outline.ops, &to)?;
        }
        Self::finish(&mut part, all, laid)?;
        Ok(end)
    }

    /// Adds a part that is done to what is painted: lines under and over it, itself, and the line
    /// through it.
    fn finish(part: &mut Part, all: &Gathered<'s>, laid: &mut Laid<'s>) -> Result<(), Error> {
        let Some(span) = all.spans.get(part.span) else { return Ok(()) };
        part.end_row(&span.lines)?;
        let [under, over, through] = std::mem::take(&mut part.lines);
        let shape = std::mem::take(&mut part.shape);
        // A line looks as the element that asked for it does.
        let style = |line: Option<usize>| line.and_then(|i| all.spans.get(i)).map(|s| s.style);
        let [a, b, c] = span.lines.map(style);
        let parts = [(a, under), (b, over), (Some(span.style), shape), (c, through)];
        for (style, path) in parts {
            if let Some(style) = style.filter(|_| !path.is_empty() && span.style.visible) {
                push(&mut laid.parts, (style, path))?;
            }
        }
        Ok(())
    }
}

/// Letters of one look being put down, and the lines with them.
#[derive(Default)]
struct Part {
    span: usize,
    lines: [Path; 3],
    shape: Path,
    row: Option<Row>,
}

/// Letters in a row, which lines go along.
struct Row {
    /// The first letter's place.
    to: Transform,
    long: f64,
    font: usize,
    /// It may go on.
    straight: bool,
    heights: [f64; 3],
    thick: f64,
}

impl Part {
    /// Adds the lines there are along the row that ends.
    fn end_row(&mut self, lines: &[Option<usize>; 3]) -> Result<(), Error> {
        let Some(row) = self.row.take() else { return Ok(()) };
        for ((line, height), path) in lines.iter().zip(row.heights).zip(&mut self.lines) {
            if line.is_some() {
                let corner = Point::new(0.0, -height - row.thick / 2.0);
                add_box(path, &row.to, corner, (row.long, row.thick))?;
            }
        }
        Ok(())
    }
}

fn add_glyph(path: &mut Path, ops: &[Op], to: &Transform) -> Result<(), Error> {
    let at = |p: paranoid_font::Point| to.apply(Point::new(p.x, p.y));
    for &op in ops {
        match op {
            Op::MoveTo(p) => path.move_to(at(p))?,
            Op::LineTo(p) => path.line_to(at(p))?,
            Op::QuadTo(a, p) => path.quad_to(at(a), at(p))?,
            Op::CurveTo(a, b, p) => path.cubic_to(at(a), at(b), at(p))?,
            Op::Close => path.close()?,
        }
    }
    Ok(())
}
