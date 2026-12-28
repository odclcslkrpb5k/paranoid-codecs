//! ASS and SSA: styles by name, and events with a style and codes in braces.

use crate::cut::{after, cut, lines, number, time};
use crate::pen::Pen;
use crate::{Error, Place, Style, Text, reserve};

/// Styles at the most.
const STYLES: usize = 1 << 12;
/// Fields of a line at the most.
const FIELDS: usize = 64;
/// Bytes of a style's name that are kept.
const NAME: usize = 256;

/// How something looks, by name.
#[derive(Debug)]
struct Named {
    name: String,
    style: Style,
    place: Place,
}

/// Which field of an event is which.
#[derive(Debug, Clone, Copy)]
struct Fields {
    from: usize,
    until: usize,
    style: usize,
    text: usize,
}

#[derive(Debug)]
pub(crate) struct Script {
    styles: Vec<Named>,
    fields: Fields,
}

/// `&HAABBGGRR`, `&HBBGGRR&`, or the same number in tens.
fn colour(own: &str) -> Option<[u8; 3]> {
    let own = own.trim().trim_matches('&');
    let all = match own.strip_prefix(['H', 'h']) {
        Some(own) => u32::from_str_radix(own, 16).ok()?,
        // (It may be below 0.)
        None => own.parse::<i64>().ok().and_then(|own| u32::try_from(own & 0xFFFF_FFFF).ok())?,
    };
    let [_, blue, green, red] = all.to_be_bytes();
    Some([red, green, blue])
}

/// White is what a player shows anyway.
fn unless_white(own: Option<[u8; 3]>) -> Option<[u8; 3]> {
    own.filter(|own| *own != [255; 3])
}

/// Whether a field says yes: -1, 1, or how bold it is.
fn is_on(own: &str) -> bool {
    let own = own.trim();
    number(own.strip_prefix('-').unwrap_or(own), 4).is_some_and(|own| own.0 == 1 || own.0 > 500)
}

/// Where `name` is among the fields of a line of formats.
fn place_of(own: &str, name: &str) -> Option<usize> {
    let mut rest = Some(own);
    for at in 0..FIELDS {
        let (field, more) = cut(rest?, b',');
        if field.trim().eq_ignore_ascii_case(name) {
            return Some(at);
        }
        rest = more;
    }
    None
}

/// The field with this number; or that and all after it.
fn field(own: &str, number: usize, is_rest: bool) -> Option<&str> {
    let mut rest = own;
    for _ in 0..number.min(FIELDS) {
        rest = cut(rest, b',').1?;
    }
    Some(if is_rest { rest } else { cut(rest, b',').0 })
}

/// What a line of a file is.
pub(crate) enum Line<'a> {
    Event(u64, u64, &'a str, &'a str),
    /// An event that makes no sense.
    Broken,
    Other,
}

impl Script {
    pub(crate) const fn new() -> Self {
        Self { styles: Vec::new(), fields: Fields { from: 1, until: 2, style: 3, text: 9 } }
    }

    /// Reads the styles.
    pub(crate) fn styles(&mut self, own: &str) -> Result<(), Error> {
        let mut is_old = false;
        let mut is_here = false;
        // (As v4+ has them; the older one has the same first, and other numbers.)
        let mut format = "Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,OutlineColour,BackColour,Bold,Italic,\
                          Underline,StrikeOut,ScaleX,ScaleY,Spacing,Angle,BorderStyle,Outline,Shadow,Alignment";
        for line in lines(own) {
            let line = line.trim_start();
            if line.starts_with('[') {
                is_here = after(line, "[v4").is_some();
                is_old = after(line, "[v4 styles]").is_some();
            } else if let Some(own) = after(line, "format:").filter(|_| is_here) {
                format = own;
            } else if let Some(own) = after(line, "style:").filter(|_| is_here) {
                if self.styles.len() >= STYLES {
                    return Ok(());
                }
                let of = |name| field(own, place_of(format, name)?, false);
                let place =
                    of("Alignment").and_then(|own| number(own.trim(), 2)).map_or(2, |own| own.0);
                let name = bare(of("Name").unwrap_or(""));
                let name = name.get(..NAME.min(name.len())).unwrap_or("");
                let mut kept = String::new();
                kept.try_reserve_exact(name.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                kept.push_str(name);
                reserve(&mut self.styles)?;
                self.styles.push(Named {
                    name: kept,
                    style: Style {
                        is_bold: of("Bold").is_some_and(is_on),
                        is_italic: of("Italic").is_some_and(is_on),
                        colour: unless_white(of("PrimaryColour").and_then(colour)),
                    },
                    place: if is_old { Place::old(place) } else { Place::keys(place) },
                });
            }
        }
        Ok(())
    }

    /// A line of a file.
    pub(crate) fn line<'a>(&mut self, own: &'a str) -> Line<'a> {
        let own = own.trim_start();
        if let Some(own) = after(own, "format:") {
            // (Only an event's has these.)
            let of = |name| place_of(own, name);
            if let (Some(from), Some(until), Some(text)) = (of("Start"), of("End"), of("Text")) {
                self.fields = Fields { from, until, text, style: of("Style").unwrap_or(FIELDS) };
            }
            return Line::Other;
        }
        let Some(own) = after(own, "dialogue:") else { return Line::Other };
        let of = |at| field(own, at, false);
        let from = of(self.fields.from).and_then(time);
        let until = of(self.fields.until).and_then(time);
        let text = field(own, self.fields.text, true);
        let (Some(from), Some(until), Some(text)) = (from, until, text) else {
            return Line::Broken;
        };
        Line::Event(from.0, until.0, of(self.fields.style).unwrap_or(""), text)
    }

    /// An event in a film: `ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV, Effect, Text`.
    pub(crate) fn sample(&self, own: &str) -> Result<Option<Text>, Error> {
        let Some(text) = field(own, 8, true) else { return Ok(None) };
        self.text(field(own, 2, false).unwrap_or(""), text)
    }

    fn named(&self, name: &str) -> (Style, Place) {
        let name = bare(name);
        // (The last one by a name counts.)
        let own = self.styles.iter().rev().find(|own| own.name.eq_ignore_ascii_case(name));
        own.map_or((Style::default(), Place::Bottom), |own| (own.style, own.place))
    }

    pub(crate) fn text(&self, name: &str, own: &str) -> Result<Option<Text>, Error> {
        let (style, place) = self.named(name);
        let mut state =
            State { first: style, script: self, is_drawn: false, lookups: 0, is_placed: false };
        let mut pen = Pen::new(style, place);
        let mut rest = own;
        let mut has_end = true;
        while let Some(letter) = rest.chars().next() {
            rest = rest.get(letter.len_utf8()..).unwrap_or("");
            let letter = match letter {
                '{' if has_end => {
                    if let (codes, Some(more)) = cut(rest, b'}') {
                        state.codes(codes, &mut pen);
                        rest = more;
                        continue;
                    }
                    has_end = false;
                    letter
                }
                '\\' => {
                    let code = rest.bytes().next();
                    let own = match code {
                        Some(b'N') => '\n',
                        Some(b'n') => ' ',
                        Some(b'h') => '\u{A0}',
                        _ => letter,
                    };
                    if own != letter {
                        rest = rest.get(1..).unwrap_or("");
                    }
                    own
                }
                _ => letter,
            };
            if !state.is_drawn {
                pen.push(letter)?;
            }
        }
        Ok(pen.done())
    }
}

/// A style's name, without the star that some programs put before it.
fn bare(own: &str) -> &str {
    own.trim().trim_start_matches('*')
}

/// While a text is read.
struct State<'a> {
    /// The style of the whole, to which `\r` goes back.
    first: Style,
    script: &'a Script,
    /// What comes is no text, but lines to be drawn.
    is_drawn: bool,
    /// How often a style was looked for by its name.
    lookups: u32,
    is_placed: bool,
}

/// How often one text can look for a style by its name.
const LOOKUPS: u32 = 64;

impl State<'_> {
    /// What stands in braces: codes, each after a backslash, and words that mean nothing.
    fn codes(&mut self, own: &str, pen: &mut Pen) {
        let mut rest = cut(own, b'\\').1;
        while let Some(own) = rest {
            let (code, more) = cut(own, b'\\');
            rest = more;
            // (What changes with time has codes within brackets: how it looks then is not shown.)
            if code.starts_with("t(") {
                while let Some(own) = rest {
                    let (code, more) = cut(own, b'\\');
                    rest = more;
                    if code.trim_end().ends_with(')') && !code.contains('(') || code.contains("))")
                    {
                        break;
                    }
                }
                continue;
            }
            self.code(code.trim(), pen);
        }
    }

    fn code(&mut self, own: &str, pen: &mut Pen) {
        let digit = |with: &str| own.strip_prefix(with).and_then(|own| number(own, 4));
        if let Some((own, _, _)) = digit("an") {
            self.place(Place::keys(own), pen);
        } else if let Some((own, _, _)) = digit("a") {
            self.place(Place::old(own), pen);
        } else if let Some((own, _, _)) = digit("i") {
            pen.style.is_italic = own == 1;
        } else if let Some((own, _, _)) = digit("b") {
            pen.style.is_bold = own == 1 || own > 500;
        } else if let Some((own, _, _)) = digit("p") {
            self.is_drawn = own > 0;
        } else if own == "i" {
            pen.style.is_italic = self.first.is_italic;
        } else if own == "b" {
            pen.style.is_bold = self.first.is_bold;
        } else if own == "c" || own == "1c" {
            pen.style.colour = self.first.colour;
        } else if let Some(own) = own.strip_prefix("1c").or_else(|| own.strip_prefix('c')) {
            if own.starts_with('&') {
                pen.style.colour = unless_white(colour(own));
            }
        } else if let Some(name) = own.strip_prefix('r').filter(|_| !own.starts_with("rnd")) {
            pen.style = self.first;
            if !name.is_empty() && self.lookups < LOOKUPS {
                self.lookups = self.lookups.saturating_add(1);
                pen.style = self.script.named(name).0;
            }
        }
    }

    /// (The first one counts.)
    const fn place(&mut self, place: Place, pen: &mut Pen) {
        if !self.is_placed {
            pen.place(place);
        }
        self.is_placed = true;
    }
}
