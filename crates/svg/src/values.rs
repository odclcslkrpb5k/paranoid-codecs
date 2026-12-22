//! What attributes and properties hold: numbers, lengths, lists, transforms and paths.

use crate::Error;
use paranoid_vector::{Path, Point, Transform};

/// Adds a character, if there is memory for it.
pub(crate) fn push_char(text: &mut String, c: char) -> Result<(), Error> {
    text.try_reserve(c.len_utf8()).map_err(|_e| Error::OutOfMemory)?;
    text.push(c);
    Ok(())
}

/// Where `word` first is in `text`. (That of `str` has panics no compiler can rule out.) The cost is up
/// to the product of their lengths.
pub(crate) fn find(text: &str, word: &str) -> Option<usize> {
    text.char_indices()
        .map(|(i, _)| i)
        .find(|&i| text.get(i..).is_some_and(|rest| rest.starts_with(word)))
}

/// A value being read from its beginning.
#[derive(Debug, Clone)]
pub(crate) struct Values<'v> {
    rest: &'v str,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

impl<'v> Values<'v> {
    pub(crate) fn new(text: &'v str) -> Self {
        Self { rest: text }
    }

    pub(crate) fn rest(&self) -> &'v str {
        self.rest
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.rest.as_bytes().first().copied()
    }

    /// Moves past the bytes at the beginning that are as `wanted`, all of them ASCII.
    pub(crate) fn while_(&mut self, wanted: impl Fn(u8) -> bool) -> &'v str {
        let end = self.rest.bytes().position(|b| !(b.is_ascii() && wanted(b)));
        let (taken, rest) =
            self.rest.split_at_checked(end.unwrap_or(self.rest.len())).unwrap_or_default();
        self.rest = rest;
        taken
    }

    pub(crate) fn space(&mut self) {
        self.while_(is_space);
    }

    /// Moves past white space with at most one comma in it.
    pub(crate) fn comma(&mut self) {
        self.space();
        if self.take(",") {
            self.space();
        }
    }

    pub(crate) fn take(&mut self, wanted: &str) -> bool {
        let rest = self.rest.strip_prefix(wanted);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    pub(crate) fn word(&mut self) -> &'v str {
        self.while_(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }

    /// Whether nothing is left but white space.
    pub(crate) fn is_done(&mut self) -> bool {
        self.space();
        self.rest.is_empty()
    }

    /// A number, as SVG writes them; no farther than it goes, so that `1em` is 1 and `em`.
    pub(crate) fn number(&mut self) -> Option<f64> {
        let bytes = self.rest.as_bytes();
        let digits = |from: usize| {
            let rest = bytes.get(from..).unwrap_or_default();
            rest.iter().take_while(|b| b.is_ascii_digit()).count()
        };
        let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let whole = digits(end);
        end = end.saturating_add(whole);
        let mut part = 0;
        if bytes.get(end) == Some(&b'.') {
            part = digits(end.saturating_add(1));
            end = end.saturating_add(part).saturating_add(1);
        }
        if whole == 0 && part == 0 {
            return None;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let sign = bytes.get(end.saturating_add(1));
            let signed = usize::from(matches!(sign, Some(b'+' | b'-')));
            let from = end.saturating_add(1).saturating_add(signed);
            let power = digits(from);
            if power > 0 {
                end = from.saturating_add(power);
            }
        }
        let (number, rest) = self.rest.split_at_checked(end)?;
        let number: f64 = number.parse().ok()?;
        self.rest = rest;
        number.is_finite().then_some(number)
    }

    /// Numbers up to the first thing that is none, by spaces or commas.
    pub(crate) fn numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut out = [0.0; N];
        for slot in &mut out {
            self.comma();
            *slot = self.number()?;
        }
        Some(out)
    }
}

/// What a percentage is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of {
    Width,
    Height,
    /// Neither: the diagonal, over the root of 2.
    Both,
}

/// What lengths are measured by where they stand.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Measure {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) font_size: f64,
    /// That of the outermost element.
    pub(crate) root_font_size: f64,
}

impl Measure {
    fn percent(&self, of: Of) -> f64 {
        match of {
            Of::Width => self.width,
            Of::Height => self.height,
            Of::Both => {
                (self.width * self.width + self.height * self.height).sqrt()
                    / std::f64::consts::SQRT_2
            }
        }
    }

    /// The length at the beginning of `values`, in CSS pixels.
    pub(crate) fn read(&self, values: &mut Values<'_>, of: Of) -> Option<f64> {
        values.space();
        let number = values.number()?;
        if values.take("%") {
            return Some(number * self.percent(of) / 100.0);
        }
        let unit = values.while_(|b| b.is_ascii_alphabetic());
        let is = |known: &str| unit.eq_ignore_ascii_case(known);
        let by = if unit.is_empty() || is("px") {
            1.0
        } else if is("em") {
            self.font_size
        } else if is("rem") {
            self.root_font_size
        } else if is("ex") || is("ch") {
            self.font_size / 2.0
        } else if is("in") {
            96.0
        } else if is("cm") {
            96.0 / 2.54
        } else if is("mm") {
            96.0 / 25.4
        } else if is("pt") {
            4.0 / 3.0
        } else if is("pc") {
            16.0
        } else {
            return None;
        };
        Some(number * by)
    }

    /// `text` as one length and nothing more.
    pub(crate) fn length(&self, text: &str, of: Of) -> Option<f64> {
        let mut values = Values::new(text);
        let length = self.read(&mut values, of)?;
        values.is_done().then_some(length)
    }
}

/// A list of transforms, done from the last to the first; `None` if it is not one.
pub(crate) fn transform(text: &str) -> Option<Transform> {
    let mut values = Values::new(text);
    let mut all = Transform::IDENTITY;
    if values.is_done() || values.rest() == "none" {
        return Some(all);
    }
    while !values.is_done() {
        let name = values.word();
        values.space();
        if !values.take("(") {
            return None;
        }
        // (The most any takes is six.)
        let mut given = [0.0; 6];
        let mut count = 0usize;
        for slot in &mut given {
            values.space();
            let Some(number) = values.number() else { break };
            // Units that mean what no unit does.
            if !values.take("px") {
                values.take("deg");
            }
            *slot = number;
            count = count.wrapping_add(1);
            values.comma();
        }
        values.space();
        if !values.take(")") {
            return None;
        }
        let [a, b, c, ..] = given;
        let one = match (name, count) {
            ("matrix", 6) => Transform::new(given),
            ("translate", 1) => Transform::translate(a, 0.0),
            ("translate", 2) => Transform::translate(a, b),
            ("scale", 1) => Transform::scale(a, a),
            ("scale", 2) => Transform::scale(a, b),
            ("rotate", 1) => Transform::rotate(a),
            ("rotate", 3) => Transform::translate(b, c)
                .after(&Transform::rotate(a))
                .after(&Transform::translate(-b, -c)),
            ("skewX", 1) => Transform { c: a.to_radians().tan(), ..Transform::IDENTITY },
            ("skewY", 1) => Transform { b: a.to_radians().tan(), ..Transform::IDENTITY },
            _ => return None,
        };
        all = all.after(&one);
        values.comma();
    }
    Some(all)
}

/// A path's data (SVG 1.1, 8.3): as much of it as is right.
pub(crate) fn path(text: &str) -> Result<Path, Error> {
    let mut path = Path::new();
    let mut values = Values::new(text);
    let mut command = b'?';
    // The last control point, for a smooth curve after a curve of its kind.
    let (mut cubic, mut quad): (Option<Point>, Option<Point>) = (None, None);
    loop {
        values.space();
        let Some(next) = values.peek() else { break };
        let mut again = true;
        if next.is_ascii_alphabetic() {
            command = next;
            values.next_char();
            again = false;
        } else {
            // More numbers for the same command; after a move they are lines.
            values.comma();
            command = match command {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            };
        }
        let first = path.is_empty();
        if (first && !matches!(command, b'M' | b'm')) || (again && matches!(command, b'Z' | b'z')) {
            break;
        }
        let at = path.last();
        let relative = command.is_ascii_lowercase() && !first;
        let place = |x: f64, y: f64| {
            if relative { Point::new(at.x + x, at.y + y) } else { Point::new(x, y) }
        };
        let mirrored = |control: Option<Point>| {
            control.map_or(at, |c| Point::new(2.0 * at.x - c.x, 2.0 * at.y - c.y))
        };
        let (was_cubic, was_quad) = (cubic.take(), quad.take());
        match command.to_ascii_uppercase() {
            b'M' => {
                let Some([x, y]) = values.numbers() else { break };
                path.move_to(place(x, y))?;
            }
            b'L' => {
                let Some([x, y]) = values.numbers() else { break };
                path.line_to(place(x, y))?;
            }
            b'H' => {
                let Some([x]) = values.numbers() else { break };
                path.line_to(Point::new(place(x, 0.0).x, at.y))?;
            }
            b'V' => {
                let Some([y]) = values.numbers() else { break };
                path.line_to(Point::new(at.x, place(0.0, y).y))?;
            }
            b'C' => {
                let Some([x1, y1, x2, y2, x, y]) = values.numbers() else { break };
                cubic = Some(place(x2, y2));
                path.cubic_to(place(x1, y1), place(x2, y2), place(x, y))?;
            }
            b'S' => {
                let Some([x2, y2, x, y]) = values.numbers() else { break };
                cubic = Some(place(x2, y2));
                path.cubic_to(mirrored(was_cubic), place(x2, y2), place(x, y))?;
            }
            b'Q' => {
                let Some([x1, y1, x, y]) = values.numbers() else { break };
                quad = Some(place(x1, y1));
                path.quad_to(place(x1, y1), place(x, y))?;
            }
            b'T' => {
                let Some([x, y]) = values.numbers() else { break };
                let control = mirrored(was_quad);
                quad = Some(control);
                path.quad_to(control, place(x, y))?;
            }
            b'A' => {
                let Some([rx, ry, turned]) = values.numbers() else { break };
                let (Some(large), Some(sweep)) = (values.flag(), values.flag()) else { break };
                let Some([x, y]) = values.numbers() else { break };
                path.arc_to((rx, ry), turned, large, sweep, place(x, y))?;
            }
            b'Z' => path.close()?,
            _ => break,
        }
    }
    Ok(path)
}

impl Values<'_> {
    pub(crate) fn next_char(&mut self) {
        let mut chars = self.rest.chars();
        chars.next();
        self.rest = chars.as_str();
    }

    /// An arc's flag: 0 or 1, which need not be apart from what follows.
    fn flag(&mut self) -> Option<bool> {
        self.comma();
        if self.take("0") {
            Some(false)
        } else if self.take("1") {
            Some(true)
        } else {
            None
        }
    }
}

/// How a drawing's own space fills the place it is given (SVG 2, 8.6).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewBox {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl ViewBox {
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mut values = Values::new(text);
        let [x, y, width, height] = values.numbers()?;
        (values.is_done() && width > 0.0 && height > 0.0).then_some(Self { x, y, width, height })
    }

    /// From this box to one of `width` by `height` at the origin, as `aspect` (the attribute
    /// `preserveAspectRatio`) has it.
    pub(crate) fn fit(&self, width: f64, height: f64, aspect: Option<&str>) -> Transform {
        let mut values = Values::new(aspect.unwrap_or_default().trim_start());
        if values.take("defer") {
            values.space();
        }
        let align = values.word();
        values.space();
        let slice = values.take("slice");
        let (sx, sy) = (width / self.width, height / self.height);
        let (sx, sy) = if align == "none" {
            (sx, sy)
        } else {
            let both = if slice { sx.max(sy) } else { sx.min(sy) };
            (both, both)
        };
        // How much of the room left over goes before.
        let share = |low: &str, high: &str| {
            if find(align, low).is_some() || align == "none" {
                0.0
            } else if find(align, high).is_some() {
                1.0
            } else {
                0.5
            }
        };
        let (px, py) = (share("xMin", "xMax"), share("YMin", "YMax"));
        Transform::translate((width - self.width * sx) * px, (height - self.height * sy) * py)
            .after(&Transform::scale(sx, sy))
            .after(&Transform::translate(-self.x, -self.y))
    }
}
