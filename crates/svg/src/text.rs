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
use paranoid_font::{Char as Letter, Face, Fuel, Glyph, Op, Shaping};
use paranoid_unicode::{Levels, compose, is_ignorable, is_mark, script, sort};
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
/// The most fuel a character may take to set, beside that.
const CHAR_FUEL: u64 = 1 << 13;
/// How many characters are set in one go, if there is a space to part them at.
const MAX_RUN: usize = 500;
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
    /// What sets the direction of its text apart, as the character that says so.
    order: Option<char>,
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

/// A letter with the marks on it, or several letters that are one glyph; sized.
#[derive(Debug, Clone, Copy)]
struct Set {
    font: usize,
    /// Its glyphs, among all.
    glyphs: (usize, usize),
    /// The first of its characters.
    char: usize,
    span: usize,
    /// How far its characters and all those written before it say it is moved.
    moved: (f64, f64),
    /// How wide it is, and how far it moves the next.
    width: f64,
    advance: f64,
    /// How much wider than its own it is drawn.
    stretch: f64,
    hidden: bool,
}

/// Characters set in one go: of one font, size, script and direction.
#[derive(Clone, Copy, PartialEq)]
struct Run {
    font: usize,
    size: f64,
    level: u8,
    script: [u8; 4],
    ligatures: bool,
    kerning: bool,
    small_capitals: bool,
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

/// Whether a character is of a script whose letters are put together in ways that are not known here
/// (Indic ones and those near them), or one of several that are one picture.
fn needs_more(c: char) -> bool {
    matches!(u32::from(c),
        0x0900..=0x109F | 0x1780..=0x17FF | 0x1A20..=0x1AAF | 0xA800..=0xABFF | 0x1F3FB..=0x1F3FF)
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
        let own = self.given.of(element, &mut self.meter)?;
        let first = Span {
            style: place.style,
            lines: outside.map(|line| line.then_some(0)),
            steps: (0.0, 0.0),
            raised: 0.0,
            baseline: self.baseline(element, &place.style)?,
            length: Self::wanted(&own, &place.measure()),
            order: Self::order(&own, &place.style),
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

    /// What an element says of the direction of its text, whatever its letters are or beside them.
    fn order(given: &ByKey<&'s str>, style: &Style<'s>) -> Option<char> {
        let said = given.get(Key::UnicodeBidi).map(str::trim)?;
        Some(match (said, style.backward) {
            ("bidi-override" | "isolate-override", false) => '\u{202D}',
            ("bidi-override" | "isolate-override", true) => '\u{202E}',
            ("embed" | "isolate", false) => '\u{202A}',
            ("embed" | "isolate", true) => '\u{202B}',
            _ => return None,
        })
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
            let order = Self::order(&given, &style).or(span.order);
            let mut inner = Span { style, baseline, order, length, ..span };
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
            // The form asked for is not drawn yet.
            self.complete &= !open.face.varies();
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
        most: u64,
        run: impl FnOnce(&mut Fuel) -> Result<T, paranoid_font::Error>,
    ) -> Result<Option<T>, Error> {
        let left = meter.max.saturating_sub(meter.spent) / FUEL_WORK;
        let most = most.min(left.saturating_add(1));
        let mut fuel = Fuel::new(most);
        let result = run(&mut fuel);
        let used = most.saturating_sub(fuel.remaining());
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
            let (mut sets, glyphs) = self.shaped(all, from, to)?;
            self.space(all, &mut sets)?;
            // From the least place a letter begins at to the greatest one ends at.
            let (mut low, mut high, mut at) = (f64::INFINITY, f64::NEG_INFINITY, 0.0);
            for set in &sets {
                // (The first character's own move is the whole chunk's.)
                let left = at + set.moved.0 - first.dx;
                at += set.advance;
                low = low.min(left);
                high = high.max(left + set.advance);
            }
            if sets.is_empty() {
                (low, high) = (0.0, 0.0);
            }
            let all_moved = all.chars.get(from..to).unwrap_or_default().iter();
            let all_moved = all_moved.fold((0.0, 0.0), |(x, y), char| (x + char.dx, y + char.dy));
            let anchor = all.spans.get(first.span).map_or(Anchor::Start, |s| s.style.anchor);
            // (Text from right to left starts at the right.)
            let backward = all.spans.get(first.span).is_some_and(|span| span.style.backward);
            let back = match anchor {
                Anchor::Middle => low.midpoint(high),
                Anchor::Start if !backward => low,
                Anchor::End if backward => low,
                Anchor::Start | Anchor::End => high,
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
            let end = self.put(all, (&sets, &glyphs), pen, line.as_ref(), laid)?;
            pen = if line.is_some() {
                end
            } else {
                Point::new(end.x + all_moved.0, end.y + all_moved.1)
            };
            from = to;
        }
        Ok(())
    }

    /// How deep in directions within directions each of some characters is: 0 is from left to right.
    fn levels(&mut self, all: &Gathered<'s>, from: usize, to: usize) -> Result<Vec<u8>, Error> {
        let chars = all.chars.get(from..to).unwrap_or_default();
        let base = chars.first().and_then(|char| all.spans.get(char.span));
        let base = base.is_some_and(|span| span.style.backward);
        // (Their number twice: what elements say goes among them as characters that show nothing.)
        self.meter.spend(count(chars.len()).saturating_mul(CHAR_WORK.saturating_mul(4)))?;
        let mut text: Vec<char> = Vec::new();
        let mut places: Vec<usize> = Vec::new();
        let mut said: Option<char> = None;
        for char in chars {
            let own = all.spans.get(char.span).and_then(|span| span.order);
            if own != said {
                if said.is_some() {
                    push(&mut text, '\u{202C}')?;
                }
                if let Some(own) = own {
                    push(&mut text, own)?;
                }
                said = own;
            }
            push(&mut places, text.len())?;
            push(&mut text, char.c)?;
        }
        let known = Levels::new(&text, Some(u8::from(base))).map_err(|_e| Error::OutOfMemory)?;
        let mut out = Vec::new();
        out.try_reserve_exact(places.len()).map_err(|_e| Error::OutOfMemory)?;
        // (Those that show nothing go with the one before them.)
        let mut last = u8::from(base);
        for place in places {
            let own =
                known.of.get(place).copied().filter(|&level| level != paranoid_unicode::REMOVED);
            last = own.unwrap_or(last);
            out.push(last);
        }
        Ok(out)
    }

    /// The letters of some characters, in the order they are seen, and all their glyphs.
    fn shaped(
        &mut self,
        all: &Gathered<'s>,
        from: usize,
        to: usize,
    ) -> Result<(Vec<Set>, Vec<Glyph>), Error> {
        let levels = self.levels(all, from, to)?;
        // The runs, in the order they are written: each with where it begins.
        let mut runs: Vec<(Run, usize)> = Vec::new();
        let mut last: Option<(char, usize)> = None;
        let mut known = *b"zyyy";
        for (i, &level) in (from..to).zip(&levels) {
            let Some(char) = all.chars.get(i) else { break };
            let Some(style) = all.spans.get(char.span).map(|span| span.style) else { break };
            let Some(font) = self.font_with(char.c, &style, last)? else {
                self.complete = false;
                continue;
            };
            let before = last.replace((char.c, font)).map(|(c, _)| c);
            let own = script(char.c);
            if own != *b"zyyy" && own != *b"zinh" {
                if known == *b"zyyy"
                    && let Some((run, _)) = runs.last_mut().filter(|(run, _)| run.script == known)
                {
                    // What is of no script goes with what comes after, if nothing is before.
                    run.script = own;
                }
                known = own;
            }
            let run = Run {
                font,
                size: style.font_size,
                level,
                script: known,
                ligatures: style.letter_spacing == 0.0,
                kerning: style.kerning,
                small_capitals: style.small_caps,
            };
            // (A long one is set in parts, from word to word: each word costs what the rest is long.)
            let long = |begin: usize| i.saturating_sub(begin) > MAX_RUN && before == Some(' ');
            if runs.last().is_none_or(|&(last, begin)| last != run || long(begin)) {
                push(&mut runs, (run, i))?;
            }
        }
        let mut depths = Vec::new();
        for (run, _) in &runs {
            push(&mut depths, run.level)?;
        }
        self.meter.spend(count(runs.len()).saturating_mul(CHAR_WORK.saturating_mul(4)))?;
        let order = Levels { base: 0, of: depths }.order().map_err(|_e| Error::OutOfMemory)?;
        let (mut sets, mut glyphs) = (Vec::new(), Vec::new());
        for i in order {
            let Some(&(run, begin)) = runs.get(i) else { continue };
            let end = runs.get(i.saturating_add(1)).map_or(to, |next| next.1);
            self.shape_run(all, run, (begin, end), &mut sets, &mut glyphs)?;
        }
        self.move_sets(all, (from, to), &mut sets)?;
        Ok((sets, glyphs))
    }

    /// Finds how far each letter is moved: what its characters say, and all written before them.
    fn move_sets(
        &mut self,
        all: &Gathered<'s>,
        (from, to): (usize, usize),
        sets: &mut [Set],
    ) -> Result<(), Error> {
        self.meter.spend(count(sets.len()).saturating_mul(CHAR_WORK))?;
        let mut written: Vec<usize> = Vec::new();
        written.try_reserve_exact(sets.len()).map_err(|_e| Error::OutOfMemory)?;
        written.extend(0..sets.len());
        let key = |i: usize| (sets.get(i).map_or(0, |set| set.char), i);
        sort(&mut written, |&a, &b| key(a) <= key(b));
        let mut moved = (0.0, 0.0);
        let mut begin = from;
        for (k, &i) in (1..usize::MAX).zip(&written) {
            // Up to where the next begins, those that have no glyph included.
            let next = written.get(k).and_then(|&next| sets.get(next)).map_or(to, |set| set.char);
            let own = all.chars.get(begin..next.max(begin)).unwrap_or_default();
            moved = own.iter().fold(moved, |(x, y), char| (x + char.dx, y + char.dy));
            begin = begin.max(next);
            if let Some(set) = sets.get_mut(i) {
                set.moved = moved;
            }
        }
        Ok(())
    }

    /// The font a character is set in, `last` being the one before it and its font: marks, and what shows
    /// nothing, are set in the font of what they are on, if it has them.
    fn font_with(
        &mut self,
        c: char,
        style: &Style<'s>,
        last: Option<(char, usize)>,
    ) -> Result<Option<usize>, Error> {
        if let Some((before, font)) = last
            && (is_mark(c) || is_ignorable(c))
        {
            let face = self.faces.open.get(font).map(|open| &open.face);
            let has = |c: char| face.is_some_and(|face| face.glyph(c).is_some());
            if is_ignorable(c) || has(c) || compose(before, c).is_some_and(has) {
                return Ok(Some(font));
            }
        }
        Ok(self.font_of(c, style)?.map(|(font, _)| font))
    }

    /// Sets one run, its letters as they are seen from left to right.
    fn shape_run(
        &mut self,
        all: &Gathered<'s>,
        run: Run,
        (begin, end): (usize, usize),
        sets: &mut Vec<Set>,
        glyphs: &mut Vec<Glyph>,
    ) -> Result<(), Error> {
        let chars = all.chars.get(begin..end).unwrap_or_default();
        let mut text: Vec<Letter> = Vec::new();
        text.try_reserve_exact(chars.len()).map_err(|_e| Error::OutOfMemory)?;
        text.extend((begin..end).zip(chars).map(|(cluster, char)| Letter {
            c: char.c,
            cluster,
            apart: char.dx != 0.0 || char.dy != 0.0 || char.x.is_some() || char.y.is_some(),
        }));
        let backward = run.level % 2 == 1;
        let how = Shaping {
            script: run.script,
            backward,
            ligatures: run.ligatures,
            kerning: run.kerning,
            small_capitals: run.small_capitals,
        };
        let Some(open) = self.faces.open.get(run.font) else { return Ok(()) };
        let face = &open.face;
        let most = count(chars.len()).saturating_mul(CHAR_FUEL).saturating_add(MAX_FUEL);
        let shaped = Self::with_fuel(&mut self.meter, most, |fuel| face.shape(&text, how, fuel))?;
        let Some(shaped) = shaped else {
            self.complete = false;
            return Ok(());
        };
        let scale = run.size / f64::from(face.units_per_em());
        // A letter with its marks: they are seen after it, or before it when it is seen backward.
        let mut rest = shaped.as_slice();
        while !rest.is_empty() {
            let len = if backward {
                rest.iter().position(|glyph| !glyph.mark).map(|i| i.saturating_add(1))
            } else {
                rest.iter().skip(1).position(|glyph| !glyph.mark).map(|i| i.saturating_add(1))
            };
            let (own, after) = rest.split_at_checked(len.unwrap_or(rest.len())).unwrap_or_default();
            rest = after;
            let from = glyphs.len();
            glyphs.try_reserve(own.len()).map_err(|_e| Error::OutOfMemory)?;
            glyphs.extend_from_slice(own);
            let char = own.iter().map(|glyph| glyph.cluster).min().unwrap_or(begin);
            let width = own.iter().map(|glyph| f64::from(glyph.advance)).sum::<f64>() * scale;
            push(
                sets,
                Set {
                    font: run.font,
                    glyphs: (from, glyphs.len()),
                    char,
                    span: all.chars.get(char).map_or(0, |char| char.span),
                    moved: (0.0, 0.0),
                    width,
                    advance: width,
                    stretch: 1.0,
                    hidden: false,
                },
            )?;
        }
        Ok(())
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
        (sets, glyphs): (&[Set], &[Glyph]),
        mut pen: Point,
        line: Option<&Line>,
        laid: &mut Laid<'s>,
    ) -> Result<Point, Error> {
        // Where what comes after begins: on a line, past the last letter there.
        let mut end = pen;
        let mut part = Part { span: usize::MAX, ..Part::default() };
        for set in sets {
            let (Some(char), Some(span), Some(open)) =
                (all.chars.get(set.char), all.spans.get(set.span), self.faces.open.get(set.font))
            else {
                continue;
            };
            let own = Point::new(pen.x + set.moved.0, pen.y + set.moved.1);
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
                let Some((at, way)) = line.at(own.x + half) else {
                    pen.x += set.advance;
                    part.end_row(&span.lines)?;
                    continue;
                };
                let along = Transform::new([way.x, way.y, -way.y, way.x, at.x, at.y]);
                along.after(&Transform::translate(-half, own.y - up)).after(&turn)
            } else {
                Transform::translate(own.x, own.y - up).after(&turn)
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
                row.long = own.x + set.advance - row.to.e;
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
            let seen = !char.c.is_whitespace() && !char.c.is_control();
            let mut across = 0.0;
            for glyph in glyphs.get(set.glyphs.0..set.glyphs.1).unwrap_or_default() {
                let run = |fuel: &mut Fuel| face.outline(glyph.id, fuel);
                let Some(outline) = Self::with_fuel(&mut self.meter, MAX_FUEL, run)? else {
                    self.complete = false;
                    continue;
                };
                if seen && (outline.ops.is_empty() || face.has_pictures()) {
                    // One that is to be a picture, or in colours.
                    self.complete = false;
                }
                self.meter.spend(count(outline.ops.len()).saturating_mul(16))?;
                let (x, y) = (f64::from(glyph.offset.0), f64::from(glyph.offset.1));
                let to = to_place
                    .after(&Transform::scale(scale * set.stretch, -scale))
                    .after(&Transform::translate(across + x, y));
                add_glyph(&mut part.shape, &outline.ops, &to)?;
                across += f64::from(glyph.advance);
            }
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
