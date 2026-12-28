//! Texts with tags in angle brackets, as SRT and `WebVTT` have them.

use crate::cut::{after, cut, find, number};
use crate::pen::Pen;
use crate::{Error, Place, Style, Text};

/// Tags within each other at the most; those further in change nothing.
const DEEP: usize = 16;
/// Bytes of an entity at the most (`&nbsp;`, `&#x1F600;`).
const ENTITY: usize = 10;

/// The names of colours that both have, and those of the web that films' files use.
const COLOURS: [(&str, [u8; 3]); 19] = [
    ("white", [255; 3]),
    ("lime", [0, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("red", [255, 0, 0]),
    ("yellow", [255, 255, 0]),
    ("magenta", [255, 0, 255]),
    ("blue", [0, 0, 255]),
    ("black", [0; 3]),
    ("aqua", [0, 255, 255]),
    ("fuchsia", [255, 0, 255]),
    ("green", [0, 128, 0]),
    ("gray", [128; 3]),
    ("grey", [128; 3]),
    ("silver", [192; 3]),
    ("maroon", [128, 0, 0]),
    ("navy", [0, 0, 128]),
    ("olive", [128, 128, 0]),
    ("purple", [128, 0, 128]),
    ("orange", [255, 165, 0]),
];

fn named(own: &str) -> Option<[u8; 3]> {
    COLOURS.iter().find(|all| all.0.eq_ignore_ascii_case(own)).map(|own| own.1)
}

/// `#RRGGBB`, `RRGGBB`, `#RGB`, or a name.
fn colour(own: &str) -> Option<[u8; 3]> {
    let own = own.trim_matches(['"', '\'', ' ']);
    if let Some(own) = named(own) {
        return Some(own);
    }
    let digits = own.strip_prefix('#').unwrap_or(own);
    let all = u32::from_str_radix(digits, 16).ok()?;
    let [_, red, green, blue] = all.to_be_bytes();
    match digits.len() {
        6 => Some([red, green, blue]),
        3 => Some([green & 15, blue.wrapping_shr(4), blue & 15].map(|own| own.wrapping_mul(17))),
        _ => None,
    }
}

/// The tags that are open.
#[derive(Default)]
struct Open<'a> {
    all: [(&'a str, Style); DEEP],
    count: usize,
}

impl<'a> Open<'a> {
    /// Takes the inside of a tag.
    fn tag(&mut self, own: &'a str, pen: &mut Pen) {
        if let Some(own) = own.strip_prefix('/') {
            // It ends what was begun last by this name, and all in it.
            let own = own.trim();
            for at in (0..self.count.min(DEEP)).rev() {
                let Some((name, before)) = self.all.get(at).copied() else { return };
                if name.eq_ignore_ascii_case(own) {
                    pen.style = before;
                    self.count = at;
                    return;
                }
            }
            return;
        }
        let end =
            (0..own.len()).zip(own.bytes()).find(|own| matches!(own.1, b' ' | b'.' | b'\t' | b'/'));
        let end = end.map_or(own.len(), |own| own.0);
        let (name, rest) = (own.get(..end).unwrap_or(own), own.get(end..).unwrap_or(""));
        if name.eq_ignore_ascii_case("br") || rest.ends_with('/') {
            return;
        }
        if let Some(to) = self.all.get_mut(self.count) {
            *to = (name, pen.style);
            self.count = self.count.saturating_add(1);
        } else {
            return;
        }
        if name.eq_ignore_ascii_case("i") {
            pen.style.is_italic = true;
        } else if name.eq_ignore_ascii_case("b") {
            pen.style.is_bold = true;
        } else if name.eq_ignore_ascii_case("font") {
            pen.style.colour = attribute(rest).or(pen.style.colour);
        } else if name.eq_ignore_ascii_case("c") {
            // (Classes, one after the other: `.yellow.bg_black`.)
            let mut rest = cut(rest, b' ').0.strip_prefix('.');
            while let Some(own) = rest {
                let (class, more) = cut(own, b'.');
                pen.style.colour = named(class).or(pen.style.colour);
                rest = more;
            }
        }
    }
}

/// The colour in ` size=12 color="#FF0000"`.
fn attribute(own: &str) -> Option<[u8; 3]> {
    let mut rest = own;
    while !rest.is_empty() {
        if let Some(own) = after(rest, "color") {
            let own = own.trim_start().strip_prefix('=')?.trim_start();
            let quote = own.bytes().next().filter(|own| matches!(own, b'"' | b'\''));
            let own = match quote {
                Some(quote) => cut(own.get(1..)?, quote).0,
                None => cut(own, b' ').0,
            };
            return colour(own);
        }
        let mut all = rest.chars();
        all.next();
        rest = all.as_str();
    }
    None
}

/// A letter that is written as `&name;`, and what comes after it.
fn entity(own: &str) -> Option<(char, &str)> {
    let end = (0..ENTITY).zip(own.bytes()).find(|own| own.1 == b';')?.0;
    let (name, rest) = (own.get(..end)?, own.get(end.saturating_add(1)..)?);
    let letter = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{A0}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        _ => {
            let own = name.strip_prefix('#')?;
            let own = match own.strip_prefix(['x', 'X']) {
                Some(own) => u32::from_str_radix(own, 16),
                None => own.parse(),
            };
            char::from_u32(own.ok().filter(|own| *own > 0)?)?
        }
    };
    Some((letter, rest))
}

/// What is in braces as ASS has it, which files of SRT borrow: `{\an8}`, `{\i1}`.
fn borrowed(own: &str, pen: &mut Pen) {
    if let Some((own, _, _)) = own.strip_prefix("an").and_then(|own| number(own, 1)) {
        pen.place(Place::keys(own));
    } else if let Some((own, _, _)) = own.strip_prefix('i').and_then(|own| number(own, 1)) {
        pen.style.is_italic = own == 1;
    } else if let Some((own, _, _)) = own.strip_prefix('b').and_then(|own| number(own, 1)) {
        pen.style.is_bold = own == 1;
    }
}

/// Reads the lines of a text.
pub(crate) fn read<'a>(
    own: impl Iterator<Item = &'a str>,
    place: Place,
) -> Result<Option<Text>, Error> {
    let mut pen = Pen::new(Style::default(), place);
    let mut open = Open::default();
    for line in own {
        let mut rest = line;
        // (So that a line of `<` alone is not looked through again and again.)
        let mut has_end = true;
        let mut has_brace = true;
        while let Some(letter) = rest.chars().next() {
            let own = rest.get(letter.len_utf8()..).unwrap_or("");
            rest = own;
            let begins = own.bytes().next().unwrap_or(b' ');
            match letter {
                '<' if has_end && (begins.is_ascii_alphanumeric() || begins == b'/') => {
                    if let Some(end) = find(own, b'>') {
                        let inside = own.get(..end).unwrap_or("");
                        if after(inside, "br")
                            .is_some_and(|own| own.trim().trim_matches('/').is_empty())
                        {
                            pen.push('\n')?;
                        } else if !begins.is_ascii_digit() || inside.contains(':') {
                            open.tag(inside, &mut pen);
                        } else {
                            pen.push(letter)?;
                            continue;
                        }
                        rest = own.get(end.saturating_add(1)..).unwrap_or("");
                    } else {
                        has_end = false;
                        pen.push(letter)?;
                    }
                }
                '{' if has_brace && begins == b'\\' => {
                    let (inside, more) = cut(own, b'}');
                    let Some(more) = more else {
                        has_brace = false;
                        pen.push(letter)?;
                        continue;
                    };
                    let mut all = inside.get(1..);
                    while let Some(own) = all {
                        let (one, more) = cut(own, b'\\');
                        borrowed(one, &mut pen);
                        all = more;
                    }
                    rest = more;
                }
                '&' => {
                    let (letter, more) = entity(own).unwrap_or((letter, own));
                    pen.push(letter)?;
                    rest = more;
                }
                _ => pen.push(letter)?,
            }
        }
        pen.push('\n')?;
    }
    Ok(pen.done())
}
