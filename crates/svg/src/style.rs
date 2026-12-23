//! What an element looks like: its properties, and those it has from the elements around it.

use crate::colour::{Colour, byte, colour};
use crate::css::has_name;
use crate::keys::{ByKey, Key};
use crate::text::{Anchor, Baseline};
use crate::values::{Measure, Of, Values, transform};
use paranoid_vector::{Cap, Join, Rule};

/// What an area is painted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paint<'s> {
    None,
    Colour(Colour),
    /// Whatever `color` is where it is used.
    Current,
    /// What the shape a marker is on, or the `use` that brings this in, is filled or stroked with.
    AroundFill,
    AroundStroke,
    /// An element by its name, and what to paint with if it is not there or not fit.
    Server(&'s str, Option<Fallback>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fallback {
    None,
    Colour(Colour),
    Current,
}

/// Every property that is used. Those not inherited are set anew for each element.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "properties, each of two values")]
pub(crate) struct Style<'s> {
    pub(crate) colour: Colour,
    pub(crate) fill: Paint<'s>,
    pub(crate) fill_opacity: f64,
    pub(crate) fill_rule: Rule,
    /// That of a shape in a clip path.
    pub(crate) clip_rule: Rule,
    pub(crate) stroke: Paint<'s>,
    pub(crate) stroke_opacity: f64,
    pub(crate) stroke_width: f64,
    pub(crate) cap: Cap,
    pub(crate) join: Join,
    pub(crate) miter_limit: f64,
    pub(crate) dashes: Option<&'s str>,
    pub(crate) dash_offset: f64,
    /// What of a shape is painted first, next and last.
    pub(crate) order: [Stage; 3],
    /// The markers on the first corner, those between and the last.
    pub(crate) markers: [Option<&'s str>; 3],
    pub(crate) font_size: f64,
    /// That of the outermost element.
    pub(crate) root_font_size: f64,
    pub(crate) visible: bool,
    pub(crate) crisp: bool,
    pub(crate) crisp_text: bool,
    /// Pictures keep their pixels' edges.
    pub(crate) sharp: bool,
    pub(crate) families: Option<&'s str>,
    pub(crate) weight: u16,
    /// 1 to 9; 5 is normal.
    pub(crate) width: u16,
    pub(crate) italic: bool,
    pub(crate) small_caps: bool,
    /// Where a font of many forms is to stand on axes named.
    pub(crate) axes: Option<&'s str>,
    pub(crate) anchor: Anchor,
    pub(crate) baseline: Baseline,
    pub(crate) letter_spacing: f64,
    pub(crate) word_spacing: f64,
    pub(crate) kerning: bool,
    pub(crate) vertical: bool,
    /// Text goes from right to left, where its letters do not say.
    pub(crate) backward: bool,
    /// Lines under, over and through text: asked for here or around.
    pub(crate) lines: [bool; 3],
    // Not inherited.
    pub(crate) opacity: f64,
    pub(crate) shown: bool,
}

impl Default for Style<'_> {
    fn default() -> Self {
        Self {
            colour: Colour::BLACK,
            fill: Paint::Colour(Colour::BLACK),
            fill_opacity: 1.0,
            fill_rule: Rule::NonZero,
            clip_rule: Rule::NonZero,
            stroke: Paint::None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.0,
            dashes: None,
            dash_offset: 0.0,
            order: [Stage::Fill, Stage::Stroke, Stage::Markers],
            markers: [None; 3],
            font_size: 12.0,
            root_font_size: 12.0,
            visible: true,
            crisp: false,
            crisp_text: false,
            sharp: false,
            families: None,
            weight: 400,
            width: 5,
            italic: false,
            small_caps: false,
            axes: None,
            anchor: Anchor::Start,
            baseline: Baseline::Alphabetic,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            kerning: true,
            vertical: false,
            backward: false,
            lines: [false; 3],
            opacity: 1.0,
            shown: true,
        }
    }
}

/// `#name` within `url(...)`, quoted or not; `values` is moved past it.
pub(crate) fn url<'s>(values: &mut Values<'s>) -> Option<&'s str> {
    values.space();
    if !values.take("url(") {
        return None;
    }
    let (inside, rest) = values.rest().split_once(')')?;
    *values = Values::new(rest);
    let inside = inside.trim().trim_matches(['"', '\'']).trim();
    Some(inside.strip_prefix('#').unwrap_or_default())
}

fn paint(text: &str) -> Option<Paint<'_>> {
    let mut values = Values::new(text.trim());
    if let Some(id) = url(&mut values) {
        values.space();
        let fallback = match values.rest() {
            "" => None,
            "none" => Some(Fallback::None),
            text if text.eq_ignore_ascii_case("currentColor") => Some(Fallback::Current),
            // (What is wrong here makes all of it wrong.)
            _ => Some(Fallback::Colour(colour(&mut values).filter(|_| values.is_done())?)),
        };
        return Some(Paint::Server(id, fallback));
    }
    match values.rest() {
        "none" => Some(Paint::None),
        "context-fill" => Some(Paint::AroundFill),
        "context-stroke" => Some(Paint::AroundStroke),
        text if text.eq_ignore_ascii_case("currentColor") => Some(Paint::Current),
        // (With a colour profile after it, it is no colour, as in every browser.)
        _ => colour(&mut values).filter(|_| values.is_done()).map(Paint::Colour),
    }
}

/// A part of a shape's painting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Fill,
    Stroke,
    Markers,
}

/// The order `paint-order` says: what it leaves out comes after, as it always does.
fn paint_order(text: &str) -> Option<[Stage; 3]> {
    let all = [Stage::Fill, Stage::Stroke, Stage::Markers];
    let mut said = [None; 3];
    let mut values = Values::new(text);
    for slot in &mut said {
        *slot = match values.word() {
            "fill" => Some(Stage::Fill),
            "stroke" => Some(Stage::Stroke),
            "markers" => Some(Stage::Markers),
            "normal" => return Some(all),
            _ => break,
        };
        values.space();
    }
    let twice =
        |i: usize, j: usize| said.get(i).is_some_and(|a| a.is_some() && said.get(j) == Some(a));
    if !values.is_done() || twice(0, 1) || twice(0, 2) || twice(1, 2) {
        return None;
    }
    let mut left = all.into_iter().filter(|stage| !said.contains(&Some(*stage)));
    Some(said.map(|stage| stage.or_else(|| left.next()).unwrap_or(Stage::Fill)))
}

/// Whether a list of languages has English in it, which is the one taken to be the reader's.
pub(crate) fn is_spoken(languages: &str) -> bool {
    languages.split(',').any(|l| l.trim() == "en" || l.trim().starts_with("en-"))
}

/// An opacity: a number or a percentage.
pub(crate) fn opacity(text: &str) -> Option<f64> {
    let mut values = Values::new(text);
    values.space();
    let v = values.number()?;
    let v = if values.take("%") { v / 100.0 } else { v };
    values.is_done().then_some(v.clamp(0.0, 1.0))
}

/// Whether a value is one its property may have, as far as it matters: one that is not is passed over in
/// a style, for any said before it. (What this does not know it lets be.)
#[expect(clippy::wildcard_enum_match_arm, reason = "the properties that are often said twice")]
pub(crate) fn is_valid(key: Key, value: &str) -> bool {
    let value = value.trim();
    if has_name(value) || matches!(value, "inherit" | "initial" | "unset" | "revert") {
        return true;
    }
    let one_of = |all: &[&str]| all.contains(&value);
    match key {
        Key::Fill | Key::Stroke => paint(value).is_some(),
        Key::Color
        | Key::StopColor
        | Key::FloodColor
        | Key::LightingColor
        | Key::BackgroundColor => {
            let mut values = Values::new(value);
            value.eq_ignore_ascii_case("currentColor")
                || (colour(&mut values).is_some() && values.is_done())
        }
        Key::Opacity
        | Key::FillOpacity
        | Key::StrokeOpacity
        | Key::StopOpacity
        | Key::FloodOpacity => opacity(value).is_some(),
        Key::StrokeWidth | Key::StrokeDashoffset => {
            let any = Measure { width: 1.0, height: 1.0, font_size: 1.0, root_font_size: 1.0 };
            any.length(value, Of::Both).is_some()
        }
        Key::FontSize => font_size(value, 1.0, 1.0).is_some(),
        Key::FillRule | Key::ClipRule => one_of(&["nonzero", "evenodd"]),
        Key::StrokeLinecap => one_of(&["butt", "round", "square"]),
        Key::StrokeLinejoin => one_of(&["miter", "miter-clip", "round", "bevel", "arcs"]),
        Key::Visibility => one_of(&["visible", "hidden", "collapse"]),
        Key::Transform => transform(value).is_some(),
        _ => true,
    }
}

fn font_size(text: &str, parent: f64, root: f64) -> Option<f64> {
    let named = |power: f64| Some(12.0 * 1.2f64.powf(power));
    match text {
        "xx-small" => named(-3.0),
        "x-small" => named(-2.0),
        "small" => named(-1.0),
        "medium" => named(0.0),
        "large" => named(1.0),
        "x-large" => named(2.0),
        "xx-large" => named(3.0),
        "smaller" => Some(parent / 1.2),
        "larger" => Some(parent * 1.2),
        _ => {
            // Percentages and `em` are of the size around.
            let around =
                Measure { width: parent, height: parent, font_size: parent, root_font_size: root };
            around.length(text, Of::Width).filter(|&size| size >= 0.0)
        }
    }
}

fn weight(text: &str, around: u16) -> Option<u16> {
    Some(match text {
        "normal" => 400,
        "bold" => 700,
        // (CSS Fonts 4, 2.2.1.)
        "bolder" => match around {
            0..350 => 400,
            350..550 => 700,
            _ => around.max(900),
        },
        "lighter" => match around {
            0..100 => around,
            100..550 => 100,
            550..750 => 400,
            _ => 700,
        },
        _ => text.parse().ok().filter(|weight| (1..=1000).contains(weight))?,
    })
}

fn width(text: &str, around: u16) -> Option<u16> {
    Some(match text {
        "ultra-condensed" => 1,
        "extra-condensed" => 2,
        "condensed" => 3,
        "semi-condensed" => 4,
        "normal" => 5,
        "semi-expanded" => 6,
        "expanded" => 7,
        "extra-expanded" => 8,
        "ultra-expanded" => 9,
        "narrower" => around.saturating_sub(1).max(1),
        "wider" => around.saturating_add(1).min(9),
        _ => return None,
    })
}

impl<'s> Style<'s> {
    /// Sets what `font` says all at once: slant, weight and width in any order, a size, and families.
    fn font(&mut self, text: &'s str, around: &Self) {
        let mut rest = text.trim();
        let mut style = Self {
            weight: 400,
            width: 5,
            italic: false,
            small_caps: false,
            kerning: true,
            families: None,
            ..*self
        };
        for _ in 0..5 {
            let end = rest.bytes().position(|b| b.is_ascii_whitespace()).unwrap_or(rest.len());
            let (word, after) = rest.split_at_checked(end).unwrap_or_default();
            rest = after.trim_start();
            match word {
                "normal" => {}
                "italic" | "oblique" => style.italic = true,
                "small-caps" => style.small_caps = true,
                _ => {
                    if let Some(v) = weight(word, around.weight) {
                        style.weight = v;
                    } else if let Some(v) = width(word, around.width) {
                        style.width = v;
                    } else {
                        // The size, and the height of a line, which is nothing here.
                        let size = word.split('/').next().unwrap_or_default();
                        let size = font_size(size, around.font_size, around.root_font_size);
                        if let Some(size) = size.filter(|_| !rest.is_empty()) {
                            style.font_size = size;
                            style.families = Some(rest);
                            *self = style;
                        }
                        return;
                    }
                }
            }
        }
    }

    /// The style of an element with `given` within one of this style.
    pub(crate) fn within(&self, given: &ByKey<&'s str>, view: (f64, f64)) -> Self {
        let mut style = Self { opacity: 1.0, shown: true, ..*self };
        // `inherit` is what happens by itself, but to what is not inherited.
        let own = |key| given.get(key).map(str::trim).filter(|&value| value != "inherit");
        let inherits = |key| given.get(key).map(str::trim) == Some("inherit");
        let mut measure = Measure {
            width: view.0,
            height: view.1,
            font_size: self.font_size,
            root_font_size: self.root_font_size,
        };
        if let Some(font) = own(Key::Font) {
            style.font(font, self);
            measure.font_size = style.font_size;
        }
        if let Some(size) =
            own(Key::FontSize).and_then(|v| font_size(v, self.font_size, self.root_font_size))
        {
            style.font_size = size;
            measure.font_size = size;
        }
        if let Some(v) = own(Key::Color).and_then(|v| colour(&mut Values::new(v))) {
            style.colour = v;
        }
        let fraction = |key, slot: &mut f64| {
            if let Some(v) = own(key).and_then(opacity) {
                *slot = v;
            }
        };
        fraction(Key::FillOpacity, &mut style.fill_opacity);
        fraction(Key::StrokeOpacity, &mut style.stroke_opacity);
        fraction(Key::Opacity, &mut style.opacity);
        if inherits(Key::Opacity) {
            style.opacity = self.opacity;
        }
        if let Some(v) = own(Key::Fill).and_then(paint) {
            style.fill = v;
        }
        if let Some(v) = own(Key::Stroke).and_then(paint) {
            style.stroke = v;
        }
        match own(Key::FillRule) {
            Some("nonzero") => style.fill_rule = Rule::NonZero,
            Some("evenodd") => style.fill_rule = Rule::EvenOdd,
            _ => {}
        }
        match own(Key::ClipRule) {
            Some("nonzero") => style.clip_rule = Rule::NonZero,
            Some("evenodd") => style.clip_rule = Rule::EvenOdd,
            _ => {}
        }
        let length = |key, of| own(key).and_then(|v| measure.length(v, of));
        if let Some(v) = length(Key::StrokeWidth, Of::Both) {
            style.stroke_width = v;
        }
        if let Some(v) = length(Key::StrokeDashoffset, Of::Both) {
            style.dash_offset = v;
        }
        match own(Key::StrokeLinecap) {
            Some("butt") => style.cap = Cap::Butt,
            Some("round") => style.cap = Cap::Round,
            Some("square") => style.cap = Cap::Square,
            _ => {}
        }
        match own(Key::StrokeLinejoin) {
            Some("miter" | "arcs") => style.join = Join::Miter,
            Some("miter-clip") => style.join = Join::MiterClip,
            Some("round") => style.join = Join::Round,
            Some("bevel") => style.join = Join::Bevel,
            _ => {}
        }
        if let Some(v) = own(Key::StrokeMiterlimit) {
            let mut v = Values::new(v);
            if let Some(limit) = v.number().filter(|&limit| limit >= 1.0 && v.is_done()) {
                style.miter_limit = limit;
            }
        }
        match own(Key::StrokeDasharray) {
            Some("none") => style.dashes = None,
            Some(list) => style.dashes = Some(list),
            None => {}
        }
        if let Some(order) = own(Key::PaintOrder).and_then(paint_order) {
            style.order = order;
        }
        match own(Key::Visibility) {
            Some("visible") => style.visible = true,
            Some("hidden" | "collapse") => style.visible = false,
            _ => {}
        }
        match own(Key::ShapeRendering) {
            Some("crispEdges" | "optimizeSpeed") => style.crisp = true,
            Some("auto" | "geometricPrecision") => style.crisp = false,
            _ => {}
        }
        style.marked(given);
        style.words(given, self, &measure);
        style.shown = given.get(Key::Display).map(str::trim) != Some("none")
            && given.get(Key::SystemLanguage).is_none_or(is_spoken);
        style
    }

    /// The markers, all at once and then each.
    fn marked(&mut self, given: &ByKey<&'s str>) {
        let own = |key| given.get(key).map(str::trim).filter(|&value| value != "inherit");
        for (key, slots) in [
            (Key::Marker, [true; 3]),
            (Key::MarkerStart, [true, false, false]),
            (Key::MarkerMid, [false, true, false]),
            (Key::MarkerEnd, [false, false, true]),
        ] {
            if let Some(marker) = own(key) {
                for (slot, _) in self.markers.iter_mut().zip(slots).filter(|(_, own)| *own) {
                    *slot = Some(marker).filter(|&marker| marker != "none");
                }
            }
        }
    }

    /// The properties of text.
    fn words(&mut self, given: &ByKey<&'s str>, around: &Self, measure: &Measure) {
        let own = |key| given.get(key).map(str::trim).filter(|&value| value != "inherit");
        if let Some(families) = own(Key::FontFamily).filter(|v| !v.is_empty()) {
            self.families = Some(families);
        }
        if let Some(v) = own(Key::FontWeight).and_then(|v| weight(v, around.weight)) {
            self.weight = v;
        }
        if let Some(v) = own(Key::FontStretch).and_then(|v| width(v, around.width)) {
            self.width = v;
        }
        match own(Key::FontStyle) {
            Some("normal") => self.italic = false,
            Some("italic" | "oblique") => self.italic = true,
            _ => {}
        }
        match own(Key::FontVariant) {
            Some("normal") => self.small_caps = false,
            Some("small-caps") => self.small_caps = true,
            _ => {}
        }
        if let Some(axes) = own(Key::FontVariationSettings) {
            self.axes = Some(axes).filter(|&axes| axes != "normal");
        }
        match own(Key::TextAnchor) {
            Some("start") => self.anchor = Anchor::Start,
            Some("middle") => self.anchor = Anchor::Middle,
            Some("end") => self.anchor = Anchor::End,
            _ => {}
        }
        if let Some(v) = own(Key::DominantBaseline).and_then(Baseline::named) {
            self.baseline = v;
        }
        let spacing = |key, slot: &mut f64| match own(key) {
            Some("normal") => *slot = 0.0,
            Some(v) => *slot = measure.length(v, Of::Width).unwrap_or(*slot),
            None => {}
        };
        spacing(Key::LetterSpacing, &mut self.letter_spacing);
        spacing(Key::WordSpacing, &mut self.word_spacing);
        match own(Key::FontKerning) {
            Some("none") => self.kerning = false,
            Some("auto" | "normal") => self.kerning = true,
            _ => {}
        }
        if let Some(v) = own(Key::Kerning) {
            self.kerning = v == "auto" || measure.length(v, Of::Width) != Some(0.0);
        }
        match own(Key::ImageRendering) {
            Some("optimizeSpeed" | "pixelated" | "crisp-edges") => self.sharp = true,
            Some("auto" | "optimizeQuality" | "smooth" | "high-quality") => self.sharp = false,
            _ => {}
        }
        match own(Key::TextRendering) {
            Some("optimizeSpeed") => self.crisp_text = true,
            Some("auto" | "geometricPrecision" | "optimizeLegibility") => self.crisp_text = false,
            _ => {}
        }
        match own(Key::Direction) {
            Some("rtl") => self.backward = true,
            Some("ltr") => self.backward = false,
            _ => {}
        }
        match own(Key::WritingMode) {
            Some("tb" | "tb-rl" | "vertical-rl" | "vertical-lr") => self.vertical = true,
            Some("lr" | "lr-tb" | "rl" | "rl-tb" | "horizontal-tb") => self.vertical = false,
            _ => {}
        }
        if let Some(v) = own(Key::TextDecorationLine).or(own(Key::TextDecoration)) {
            // (With anything else in it, it says nothing.)
            let mut lines = self.lines;
            let mut words = Values::new(v);
            let mut known = true;
            while known && !words.is_done() {
                match words.word() {
                    "underline" => lines[0] = true,
                    "overline" => lines[1] = true,
                    "line-through" => lines[2] = true,
                    _ => known = false,
                }
            }
            if known {
                self.lines = lines;
            }
        }
    }

    /// `paint` as one colour, `opacity` in it; `None` for nothing, or an element's to say.
    pub(crate) fn solid(&self, paint: Paint<'_>, opacity: f64) -> Option<Colour> {
        let colour = match paint {
            Paint::None | Paint::Server(..) | Paint::AroundFill | Paint::AroundStroke => {
                return None;
            }
            Paint::Colour(colour) => colour,
            Paint::Current => self.colour,
        };
        let alpha = byte(f64::from(colour.alpha) / 255.0 * opacity);
        (alpha > 0).then_some(Colour { alpha, ..colour })
    }
}
