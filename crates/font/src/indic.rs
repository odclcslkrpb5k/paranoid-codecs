//! The nine scripts of India that OpenType has rules of its own for: Devanagari, Bengali, Gurmukhi, Gujarati,
//! Oriya, Tamil, Telugu, Kannada and Malayalam. Their letters are not drawn in the order they are written: a
//! syllable is built around one consonant, with others before, below and after it, and signs on all sides.
//!
//! What is done here is what `HarfBuzz` does, which does what Uniscribe did, which fonts are made for.

use crate::apply::{Buffer, IN_SYLLABLE, Item, STOPS_AT_DIVIDERS, STOPS_AT_JOINERS};
use crate::layout::{ALL, Char, Layout, Shaping, lookups, order_of};
use crate::syllable::{Kinds, Part, Rule, first, opt, or};
use crate::{Error, Fuel, push};
use paranoid_unicode::{
    Side, Syllabic, compose, decompose, is_ignorable, is_mark, side, sort, syllabic,
};

/// What a character is in a syllable.
pub(crate) const OTHER: u8 = 0;
pub(crate) const CONSONANT: u8 = 1;
pub(crate) const VOWEL: u8 = 2;
pub(crate) const NUKTA: u8 = 3;
/// The sign that takes a consonant's own vowel away, and joins it to the next.
pub(crate) const VIRAMA: u8 = 4;
pub(crate) const DIVIDER: u8 = 5;
pub(crate) const JOINER: u8 = 6;
/// A sign for a vowel; and one that comes after signs of syllables.
pub(crate) const SIGN: u8 = 7;
const SIGN_AFTER: u8 = 13;
/// Of a syllable as a whole.
pub(crate) const MODIFIER: u8 = 8;
pub(crate) const ACCENT: u8 = 9;
pub(crate) const PLACEHOLDER: u8 = 10;
pub(crate) const CIRCLE: u8 = 11;
const REGISTER: u8 = 12;
/// `r` that is written over the next consonant: a character of its own, or the letter before a virama.
pub(crate) const REPHA: u8 = 14;
pub(crate) const RA: u8 = 15;
const MEDIAL: u8 = 16;
pub(crate) const SYMBOL: u8 = 17;
pub(crate) const STACKER: u8 = 18;
/// A small number, for a tone; by itself it wants nothing to stand on.
const SMALL_NUMBER: u8 = 19;

/// A set of kinds.
pub(crate) const fn of<const N: usize>(kinds: &[u8; N]) -> Kinds {
    let mut set = 0;
    let mut rest: &[u8] = kinds;
    while let [kind, after @ ..] = rest {
        // (`From` is not to be had in what is worked out beforehand.)
        set |= 1u64.wrapping_shl(u32::from_le_bytes([*kind, 0, 0, 0]));
        rest = after;
    }
    set
}

const CONSONANTS: Kinds = of(&[CONSONANT, STACKER, RA, MEDIAL, VOWEL, PLACEHOLDER, CIRCLE]);
const JOINERS: Kinds = of(&[JOINER, DIVIDER]);
const VIRAMAS: Kinds = of(&[VIRAMA]);
const SIGNS: Kinds = of(&[SIGN, SIGN_AFTER]);

/// Where a character stands in its syllable, in the order they are drawn.
const FIRST: u8 = 0;
const TO_BE_REPH: u8 = 1;
pub(crate) const SIGN_BEFORE: u8 = 2;
pub(crate) const BEFORE: u8 = 3;
pub(crate) const BASE: u8 = 4;
pub(crate) const AFTER_MAIN: u8 = 5;
pub(crate) const BEFORE_BELOW: u8 = 7;
pub(crate) const BELOW: u8 = 8;
pub(crate) const AFTER_BELOW: u8 = 9;
const BEFORE_POST: u8 = 10;
const POST: u8 = 11;
const AFTER_POST: u8 = 12;
const OF_ALL: u8 = 13;
const LAST: u8 = 14;

/// Which glyphs features are for, that are not for all.
const RPHF: u16 = 1 << 1;
const PREF: u16 = 1 << 2;
const BLWF: u16 = 1 << 3;
const ABVF: u16 = 1 << 4;
const HALF: u16 = 1 << 5;
const PSTF: u16 = 1 << 6;
const INIT: u16 = 1 << 7;

/// How a script writes `r` before a consonant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reph {
    /// `r` and a virama.
    Plain,
    /// With a joiner after them.
    Asked,
    /// A character of its own.
    Own,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Script {
    pub(crate) tag: [u8; 4],
    /// The tag of fonts made for the rules of 2005 and after.
    pub(crate) new_tag: [u8; 4],
    virama: char,
    reph_place: u8,
    reph: Reph,
    /// Forms below are for consonants before the main one too.
    below_before: bool,
    /// Where signs stand: after the main consonant, over it and under it.
    signs: [u8; 3],
}

const fn script(
    tag: [u8; 4],
    new_tag: [u8; 4],
    virama: char,
    (reph, reph_place): (Reph, u8),
    below_before: bool,
    signs: [u8; 3],
) -> Script {
    Script { tag, new_tag, virama, reph_place, reph, below_before, signs }
}

/// OpenType's own page for each says how it writes `r`; the places of signs are those `HarfBuzz` has.
const SCRIPTS: [Script; 9] = [
    script(*b"deva", *b"dev2", '\u{94D}', (Reph::Plain, BEFORE_POST), true, [AFTER_BELOW; 3]),
    script(
        *b"beng",
        *b"bng2",
        '\u{9CD}',
        (Reph::Plain, AFTER_BELOW),
        true,
        [AFTER_POST, AFTER_BELOW, AFTER_BELOW],
    ),
    script(*b"guru", *b"gur2", '\u{A4D}', (Reph::Plain, BEFORE_BELOW), true, [AFTER_POST; 3]),
    script(
        *b"gujr",
        *b"gjr2",
        '\u{ACD}',
        (Reph::Plain, BEFORE_POST),
        true,
        [AFTER_POST, AFTER_BELOW, AFTER_POST],
    ),
    script(
        *b"orya",
        *b"ory2",
        '\u{B4D}',
        (Reph::Plain, AFTER_MAIN),
        true,
        [AFTER_POST, AFTER_MAIN, AFTER_BELOW],
    ),
    script(
        *b"taml",
        *b"tml2",
        '\u{BCD}',
        (Reph::Plain, AFTER_POST),
        true,
        [AFTER_POST, AFTER_BELOW, AFTER_POST],
    ),
    script(*b"telu", *b"tel2", '\u{C4D}', (Reph::Asked, AFTER_POST), false, [BEFORE_BELOW; 3]),
    script(*b"knda", *b"knd2", '\u{CCD}', (Reph::Plain, AFTER_POST), false, [BEFORE_BELOW; 3]),
    script(
        *b"mlym",
        *b"mlm2",
        '\u{D4D}',
        (Reph::Own, AFTER_MAIN),
        true,
        [AFTER_POST, AFTER_BELOW, AFTER_POST],
    ),
];

impl Script {
    pub(crate) fn of(tag: [u8; 4]) -> Option<&'static Self> {
        SCRIPTS.iter().find(|script| script.tag == tag)
    }

    fn is(&self, tags: &[&[u8; 4]]) -> bool {
        tags.contains(&&self.tag)
    }

    /// What a character is, and where it stands.
    fn sorts(&self, c: char) -> (u8, u8) {
        let code = u32::from(c);
        let kind = match code {
            0x930 | 0x9B0 | 0x9F0 | 0xA30 | 0xAB0 | 0xB30 | 0xBB0 | 0xC30 | 0xCB0 | 0xD30 => RA,
            0xA40 => SIGN_AFTER,
            0xA72 | 0xA73 | 0x1CF5 | 0x1CF6 => CONSONANT,
            0xA51 => SIGN,
            0xAFB | 0xB55 => NUKTA,
            0x980
            | 0x9FC
            | 0xC80
            | 0xD04
            | 0xA0
            | 0xD7
            | 0x2010..=0x2015
            | 0x2022
            | 0x25FB..=0x25FE => PLACEHOLDER,
            0x25CC => CIRCLE,
            0x1CE1..=0x1CE8 | 0x1CED | 0xA8E0..=0xA8F1 => ACCENT,
            0x1CE9..=0x1CEC | 0x1CEE..=0x1CF1 | 0xA8F2..=0xA8F7 => SYMBOL,
            0x953 | 0x954 => MODIFIER,
            0xB2 | 0xB3 | 0x2074 | 0x2082..=0x2084 => SMALL_NUMBER,
            _ => match syllabic(c) {
                Syllabic::Avagraha => SYMBOL,
                Syllabic::Bindu
                | Syllabic::GeminationMark
                | Syllabic::SyllableModifier
                | Syllabic::Visarga => MODIFIER,
                Syllabic::BrahmiJoiningNumber
                | Syllabic::ConsonantPlaceholder
                | Syllabic::Number
                | Syllabic::NumberJoiner => PLACEHOLDER,
                Syllabic::CantillationMark => ACCENT,
                Syllabic::Consonant
                | Syllabic::ConsonantDead
                | Syllabic::ConsonantHeadLetter
                | Syllabic::ConsonantInitialPostfixed => CONSONANT,
                Syllabic::ConsonantFinal
                | Syllabic::ConsonantMedial
                | Syllabic::ConsonantSubjoined
                | Syllabic::ConsonantSucceedingRepha => MEDIAL,
                Syllabic::ConsonantKiller | Syllabic::PureKiller | Syllabic::VowelDependent => SIGN,
                Syllabic::ConsonantPrecedingRepha => REPHA,
                Syllabic::ConsonantWithStacker => STACKER,
                Syllabic::InvisibleStacker | Syllabic::Virama => VIRAMA,
                Syllabic::Joiner => JOINER,
                Syllabic::NonJoiner => DIVIDER,
                Syllabic::Nukta | Syllabic::ToneMark => NUKTA,
                Syllabic::RegisterShifter => REGISTER,
                Syllabic::Vowel | Syllabic::VowelIndependent => VOWEL,
                Syllabic::ConsonantPrefixed
                | Syllabic::ModifyingLetter
                | Syllabic::ToneLetter
                | Syllabic::Other => OTHER,
            },
        };
        let [after, above, below] = self.signs;
        let place = match kind {
            _ if CONSONANTS & of(&[kind]) != 0 => BASE,
            MODIFIER | SMALL_NUMBER | ACCENT | SYMBOL => OF_ALL,
            SIGN | SIGN_AFTER => match side(c) {
                _ if code == 0xA51 => BELOW,
                Side::Left => SIGN_BEFORE,
                // Telugu's and Kannada's differ among each other.
                _ if matches!(code, 0xC43 | 0xC44 | 0xCC3..=0xCD6) && side(c) == Side::Right => {
                    AFTER_BELOW
                }
                Side::Right
                | Side::BottomAndRight
                | Side::LeftAndRight
                | Side::TopAndBottomAndRight
                | Side::TopAndLeftAndRight
                | Side::TopAndRight => after,
                Side::Top | Side::TopAndLeft => above,
                Side::Bottom
                | Side::TopAndBottom
                | Side::TopAndBottomAndLeft
                | Side::BottomAndLeft => below,
                Side::Overstruck => AFTER_MAIN,
                Side::VisualOrderLeft => SIGN_BEFORE,
                Side::Nowhere => LAST,
            },
            _ => LAST,
        };
        // (Oriya's candrabindu goes with the main consonant.)
        (kind, if code == 0xB01 { BEFORE_BELOW } else { place })
    }

    fn grammar() -> [Rule; 6] {
        let joiner = of(&[JOINER]);
        let modifiers = of(&[MODIFIER, SMALL_NUMBER]);
        let nukta = |r: &mut Rule| {
            let parts = [
                r.maybe(of(&[DIVIDER])),
                r.one(of(&[REGISTER])),
                r.one(of(&[NUKTA])),
                r.maybe(of(&[NUKTA])),
            ];
            let shifted = r.then(&parts[..2]);
            let nuktas = r.then(&parts[2..]);
            r.then(&[opt(shifted), opt(nuktas)])
        };
        let consonant = |r: &mut Rule| {
            let parts = [r.one(of(&[CONSONANT, RA])), r.maybe(of(&[JOINER])), nukta(r)];
            r.then(&parts)
        };
        let reph = |r: &mut Rule| {
            let parts = [r.one(of(&[RA])), r.one(VIRAMAS)];
            let (written, own) = (r.then(&parts), r.one(of(&[REPHA])));
            or(written, own)
        };
        let end = |r: &mut Rule| {
            let parts =
                [r.maybe(JOINERS), r.one(modifiers), r.maybe(modifiers), r.maybe(of(&[DIVIDER]))];
            let signs = r.then(&parts);
            let accent = r.one(of(&[ACCENT]));
            let accents = r.many(accent);
            r.then(&[opt(signs), accents])
        };
        // A virama; and a nukta only after a joiner on it.
        let virama = |r: &mut Rule| {
            let parts = [r.one(joiner), r.maybe(of(&[NUKTA]))];
            let on_it = r.then(&parts);
            let parts = [r.maybe(JOINERS), r.one(VIRAMAS), opt(on_it)];
            r.then(&parts)
        };
        let tail = |r: &mut Rule| {
            // Consonants, each after a virama.
            let parts = [virama(r), consonant(r)];
            let more = r.then(&parts);
            let more = r.many(more);
            let medial = r.maybe(of(&[MEDIAL]));
            // A virama at the end, or signs.
            let parts = [r.one(VIRAMAS), r.one(of(&[DIVIDER]))];
            let divided = r.then(&parts);
            let last = or(virama(r), divided);
            let any = r.one(JOINERS);
            let any = r.many(any);
            let parts = [r.maybe(modifiers), r.one(of(&[SIGN_AFTER]))];
            let after = r.then(&parts);
            let plain = r.one(of(&[SIGN]));
            let parts = [any, or(plain, after), r.maybe(of(&[NUKTA])), r.maybe(VIRAMAS)];
            let signs = r.then(&parts);
            let signs = r.many(signs);
            let end = end(r);
            r.then(&[more, medial, or(last, signs), end])
        };
        let with_repha = |r: &mut Rule| r.maybe(of(&[REPHA, STACKER]));
        [
            Rule::new(|r| {
                let parts = [with_repha(r), consonant(r), tail(r)];
                r.then(&parts)
            }),
            Rule::new(|r| {
                let parts = [opt(reph(r)), r.one(of(&[VOWEL])), nukta(r)];
                let vowel = r.then(&parts);
                let (joiner, tail) = (r.one(joiner), tail(r));
                r.then(&[vowel, or(joiner, tail)])
            }),
            Rule::new(|r| {
                let parts = [with_repha(r), r.one(of(&[PLACEHOLDER]))];
                let place = r.then(&parts);
                let parts = [opt(reph(r)), r.one(of(&[CIRCLE]))];
                let circle = r.then(&parts);
                let parts: [Part; 3] = [or(place, circle), nukta(r), tail(r)];
                r.then(&parts)
            }),
            Rule::new(|r| {
                let parts = [r.one(of(&[SYMBOL])), r.maybe(of(&[NUKTA])), end(r)];
                r.then(&parts)
            }),
            Rule::new(|r| r.one(of(&[SMALL_NUMBER]))),
            Rule::new(|r| {
                let parts = [opt(reph(r)), nukta(r), tail(r)];
                r.then(&parts)
            }),
        ]
    }
}

/// The rules of [`Script::grammar`] by their numbers.
const SYMBOLS: usize = 3;
const NUMBERS: usize = 4;
const BROKEN: usize = 5;

/// A vowel's letter that looks like another with a sign, before that sign: a circle goes between, so that the
/// one is not taken for the other.
fn is_taken_for_another(c: char, next: char) -> bool {
    matches!(
        (u32::from(c), u32::from(next)),
        (0x905, 0x93A | 0x93B | 0x93E | 0x945 | 0x946 | 0x949..=0x94C | 0x94F | 0x956 | 0x957)
            | (0x906, 0x93A | 0x945..=0x948)
            | (0x909, 0x941)
            | (0x90F, 0x945..=0x947)
            | (0x985, 0x9BE)
            | (0x98B, 0x9C3)
            | (0x98C, 0x9E2)
            | (0xA05, 0xA3E | 0xA48 | 0xA4C)
            | (0xA72, 0xA3F | 0xA40 | 0xA47)
            | (0xA73, 0xA41 | 0xA42 | 0xA4B)
            | (0xA85, 0xABE | 0xAC5 | 0xAC7..=0xAC9 | 0xACB | 0xACC)
            | (0xAC5, 0xABE)
            | (0xB05, 0xB3E)
            | (0xB0F | 0xB13, 0xB57)
            | (0xB85, 0xBC2)
            | (0xC12, 0xC4C | 0xC55)
            | (0xC3F | 0xC46 | 0xC4A, 0xC55)
            | (0xC89 | 0xC8B, 0xCBE)
            | (0xC92, 0xCCC)
            | (0xD07 | 0xD09, 0xD57)
            | (0xD0E, 0xD46)
            | (0xD12, 0xD3E | 0xD57)
            | (0xD85, 0xDCF..=0xDD1)
            // Brahmi's.
            | (0x11005, 0x11038)
            | (0x1100B, 0x1103E)
            | (0x1100F, 0x11042)
            | (0xD8B | 0xD8F | 0xD94, 0xDDF)
            | (0xD8D, 0xDD8)
            | (0xD91, 0xDCA | 0xDD9..=0xDDE)
    )
}

/// Characters as glyphs: those that are several as those, but what is one letter as one, where the font has it.
pub(crate) fn characters(
    text: &[Char],
    split: &dyn Fn(char) -> Option<(char, Option<char>)>,
    glyph: &impl Fn(char) -> Option<u16>,
    fuel: &mut Fuel,
) -> Result<Vec<(Char, u16)>, Error> {
    let mut apart: Vec<Char> = Vec::new();
    let mut before: Option<char> = None;
    for (i, &char) in (0usize..).zip(text) {
        fuel.spend(8)?;
        if let Some(last) = before {
            let next = text.get(i.saturating_add(1)).map(|char| char.c);
            // (`r`, a virama and the letter for `i` look like the letter for `ii`.)
            let long = last == '\u{930}' && char.c == '\u{94D}' && next == Some('\u{907}');
            if is_taken_for_another(last, char.c) {
                push(&mut apart, Char { c: '\u{25CC}', ..char })?;
            }
            if long {
                take_apart(char, split, glyph, &mut apart, 0)?;
                push(&mut apart, Char { c: '\u{25CC}', ..char })?;
                before = None;
                continue;
            }
        }
        before = Some(char.c);
        take_apart(char, split, glyph, &mut apart, 0)?;
    }
    // Marks in their order.
    let class = order_of;
    let mut from = 0usize;
    let mut marks: Vec<(u8, usize, Char)> = Vec::new();
    while from < apart.len() {
        let rest = apart.get_mut(from..).unwrap_or_default();
        let own = rest.iter().take_while(|char| class(char.c) != 0).count();
        if own > 1 {
            marks.clear();
            for (i, &char) in (0usize..).zip(rest.iter().take(own)) {
                push(&mut marks, (class(char.c), i, char))?;
            }
            sort(&mut marks, |a, b| (a.0, a.1) <= (b.0, b.1));
            for (slot, mark) in rest.iter_mut().zip(&marks) {
                *slot = mark.2;
            }
        }
        from = from.saturating_add(own).saturating_add(1);
    }
    // Put together again; but (as HarfBuzz has it) not in a text without a mark by itself.
    let any = text.iter().skip(1).any(|char| is_mark(char.c));
    let mut out: Vec<(Char, u16)> = Vec::new();
    let mut start = 0usize;
    for &char in &apart {
        let last = out.last().map(|(char, _)| class(char.c));
        let near = out.len() == start.saturating_add(1) || last < Some(class(char.c));
        let whole = out
            .get(start)
            .filter(|_| any && near && is_mark(char.c) && !char.apart)
            .filter(|(letter, _)| !is_mark(letter.c))
            .and_then(|(letter, _)| match (letter.c, char.c) {
                ('\u{9AF}', '\u{9BC}') => Some('\u{9DF}'),
                (first, last) => compose(first, last),
            })
            .and_then(|c| Some((c, glyph(c)?)));
        if let (Some((c, id)), Some(letter)) = (whole, out.get_mut(start)) {
            letter.0.c = c;
            letter.1 = id;
            continue;
        }
        if class(char.c) == 0 {
            start = out.len();
        }
        push(&mut out, (char, glyph(char.c).unwrap_or(0)))?;
    }
    Ok(out)
}

/// A character as two, but for four letters that are written as one.
fn split(c: char) -> Option<(char, Option<char>)> {
    if matches!(c, '\u{931}' | '\u{9DC}' | '\u{9DD}' | '\u{B94}') { None } else { decompose(c) }
}

/// Adds the characters that one is made of, if the font has them.
fn take_apart(
    char: Char,
    split: &dyn Fn(char) -> Option<(char, Option<char>)>,
    glyph: &impl Fn(char) -> Option<u16>,
    out: &mut Vec<Char>,
    depth: u8,
) -> Result<(), Error> {
    if depth < 4
        && let Some((first, last)) = split(char.c)
        && last.is_none_or(|last| glyph(last).is_some())
    {
        let from = out.len();
        take_apart(Char { c: first, ..char }, split, glyph, out, depth.saturating_add(1))?;
        if out.get(from..).unwrap_or_default().iter().all(|char| glyph(char.c).is_some()) {
            if let Some(c) = last {
                push(out, Char { c, ..char })?;
            }
            return Ok(());
        }
        out.truncate(from);
    }
    push(out, char)
}

/// A character's kind by Unicode's word for it; `vowel` for the sign of one.
pub(crate) fn look(kinds: &[(Syllabic, u8)], own: Syllabic, vowel: u8) -> u8 {
    if own == Syllabic::VowelDependent {
        return vowel;
    }
    kinds.iter().find(|one| one.0 == own).map_or(OTHER, |one| one.1)
}

pub(crate) fn is(items: &[Item], i: usize, kinds: Kinds) -> bool {
    items.get(i).is_some_and(|item| !item.is_joined() && has(kinds, item.kind))
}

pub(crate) fn has(kinds: Kinds, kind: u8) -> bool {
    kinds.checked_shr(kind.into()).unwrap_or(0) & 1 != 0
}

pub(crate) fn kind(items: &[Item], i: usize) -> u8 {
    items.get(i).map_or(OTHER, |item| item.kind)
}

pub(crate) fn place(items: &[Item], i: usize) -> u8 {
    items.get(i).map_or(LAST, |item| item.place)
}

pub(crate) fn set_place(items: &mut [Item], i: usize, place: u8) {
    if let Some(item) = items.get_mut(i) {
        item.place = place;
    }
}

pub(crate) fn mark(items: &mut [Item], from: usize, to: usize, mask: u16) {
    for item in items.get_mut(from..to).unwrap_or_default() {
        item.mask |= mask;
    }
}

/// Takes a glyph from one place to another; those between move up.
pub(crate) fn carry(items: &mut [Item], from: usize, to: usize) {
    let Some(own) = items.get(from).copied() else { return };
    let mut at = from;
    while at != to {
        let next = if at < to { at.saturating_add(1) } else { at.saturating_sub(1) };
        let Some(other) = items.get(next).copied() else { break };
        if let Some(slot) = items.get_mut(at) {
            *slot = other;
        }
        at = next;
    }
    if let Some(slot) = items.get_mut(at) {
        *slot = own;
    }
}

/// Puts those from one place to another in the opposite order.
pub(crate) fn turn_around(items: &mut [Item], mut from: usize, mut to: usize) {
    while from < to {
        let (a, b) = (items.get(from).copied(), items.get(to).copied());
        if let (Some(a), Some(b)) = (a, b) {
            for (at, item) in [(from, b), (to, a)] {
                if let Some(slot) = items.get_mut(at) {
                    *slot = item;
                }
            }
        }
        from = from.saturating_add(1);
        to = to.saturating_sub(1);
    }
}

/// The lookups of features that say what a consonant may become.
struct Plan {
    script: &'static Script,
    /// The font is made for the rules before 2005.
    old: bool,
    rphf: Vec<(u16, u16)>,
    pref: Vec<(u16, u16)>,
    below: Vec<(u16, u16)>,
    vatu: Vec<(u16, u16)>,
    post: Vec<(u16, u16)>,
    virama: Option<u16>,
}

/// Whether one of these lookups does something to these glyphs.
fn would(
    buffer: &Buffer<'_>,
    all: &[(u16, u16)],
    glyphs: &[u16],
    alone: bool,
    fuel: &mut Fuel,
) -> Result<bool, Error> {
    for &(number, _) in all {
        if buffer.would(number, glyphs, alone, fuel)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Puts characters in a row, each with what it is in a syllable and where it stands.
pub(crate) fn fill(
    buffer: &mut Buffer<'_>,
    characters: &[(Char, u16)],
    sorts: &dyn Fn(char) -> (u8, u8),
) -> Result<(), Error> {
    for &(char, id) in characters {
        let class = buffer.class_of(id).unwrap_or(if is_mark(char.c) { 3 } else { 1 });
        let (kind, place) = sorts(char.c);
        push(
            &mut buffer.items,
            Item {
                ignorable: is_ignorable(char.c),
                divides: char.c == '\u{200C}',
                joins: char.c == '\u{200D}',
                apart: char.apart,
                in_word: char.c.is_alphabetic() || is_mark(char.c) || is_ignorable(char.c),
                is_sign: is_mark(char.c),
                kind,
                place,
                ..Item::new(id, char.cluster, class)
            },
        )?;
    }
    Ok(())
}

/// Glyphs that have changed places stand for the first of the characters they were among.
pub(crate) fn number_again(buffer: &mut Buffer<'_>) {
    let mut least = usize::MAX;
    for item in buffer.items.iter_mut().rev() {
        least = least.min(item.cluster);
        item.cluster = least;
    }
}

/// Sets a run of one of these scripts, up to where its glyphs stand.
pub(crate) fn substitute<'a>(
    layout: Layout<'a>,
    script: &'static Script,
    (text, how, most): (&[Char], Shaping, usize),
    glyph: &impl Fn(char) -> Option<u16>,
    fuel: &mut Fuel,
) -> Result<Buffer<'a>, Error> {
    let mut buffer = Buffer::new(layout, most);
    fill(&mut buffer, &characters(text, &split, glyph, fuel)?, &|c| script.sorts(c))?;
    let find = |tag: [u8; 4], fuel: &mut Fuel| {
        lookups((layout.gsub, layout.place), how.script, &[(tag, ALL)], fuel)
    };
    let plan = Plan {
        script,
        old: !layout.has_script(script.new_tag),
        rphf: find(*b"rphf", fuel)?,
        pref: find(*b"pref", fuel)?,
        below: find(*b"blwf", fuel)?,
        vatu: find(*b"vatu", fuel)?,
        post: find(*b"pstf", fuel)?,
        virama: glyph(script.virama),
    };

    buffer.stage(how, &[(*b"rvrn", ALL)], fuel)?;
    buffer.stage(how, &[(*b"ltra", ALL), (*b"ltrm", ALL)], fuel)?;
    let kinds = syllables(&mut buffer, &Script::grammar(), fuel)?;
    buffer.stage(how, &[(*b"locl", ALL | IN_SYLLABLE), (*b"ccmp", ALL | IN_SYLLABLE)], fuel)?;

    plan.look_at_consonants(&mut buffer, fuel)?;
    add_circles(&mut buffer, (&kinds, BROKEN), (glyph('\u{25CC}'), CIRCLE, REPHA), fuel)?;
    each(&mut buffer, &kinds, fuel, &mut |buffer, from, to, kind, fuel| {
        if kind.is_some_and(|kind| !matches!(kind, SYMBOLS | NUMBERS)) {
            plan.order(buffer, from, to, fuel)?;
        }
        Ok(())
    })?;
    let own = |mask: u16| mask | IN_SYLLABLE | STOPS_AT_JOINERS | STOPS_AT_DIVIDERS;
    for (tag, mask) in [
        (*b"nukt", ALL),
        (*b"akhn", ALL),
        (*b"rphf", RPHF),
        (*b"rkrf", ALL),
        (*b"pref", PREF),
        (*b"blwf", BLWF),
        (*b"abvf", ABVF),
        (*b"half", HALF),
        (*b"pstf", PSTF),
        (*b"vatu", ALL),
        (*b"cjct", ALL),
    ] {
        buffer.stage(how, &[(tag, own(mask))], fuel)?;
    }
    each(&mut buffer, &kinds, fuel, &mut |buffer, from, to, _, fuel| {
        let in_word =
            from.checked_sub(1).and_then(|i| buffer.items.get(i)).is_some_and(|item| item.in_word);
        if let Some(items) = buffer.items.get_mut(from..to) {
            plan.order_again(items, in_word, fuel)?;
        }
        Ok(())
    })?;
    let when = |tag: [u8; 4], on: bool| (tag, if on { ALL } else { 0 });
    buffer.stage(
        how,
        &[
            (*b"init", own(INIT)),
            (*b"pres", own(ALL)),
            (*b"abvs", own(ALL)),
            (*b"blws", own(ALL)),
            (*b"psts", own(ALL)),
            (*b"haln", own(ALL)),
            (*b"rlig", ALL),
            (*b"calt", ALL),
            (*b"rclt", ALL),
            when(*b"clig", how.ligatures),
            when(*b"smcp", how.small_capitals),
        ],
        fuel,
    )?;
    number_again(&mut buffer);
    Ok(buffer)
}

/// Numbers the syllables, from 1, and says of each by which rule it is one.
pub(crate) fn syllables(
    buffer: &mut Buffer<'_>,
    rules: &[Rule],
    fuel: &mut Fuel,
) -> Result<Vec<Option<usize>>, Error> {
    let mut kinds: Vec<Option<usize>> = Vec::new();
    let mut from = 0usize;
    while from < buffer.items.len() {
        let rest = buffer.items.get(from..).unwrap_or_default();
        let (len, kind, looked) = first(rules, &rest.iter().map(|item| item.kind));
        fuel.spend_usize(looked.saturating_add(4))?;
        push(&mut kinds, kind)?;
        for item in buffer.items.iter_mut().skip(from).take(len) {
            item.syllable = kinds.len();
        }
        from = from.saturating_add(len);
    }
    Ok(kinds)
}

/// What is done to a syllable: from where to where it is, and by which rule.
pub(crate) type Do<'f, 'a> =
    dyn FnMut(&mut Buffer<'a>, usize, usize, Option<usize>, &mut Fuel) -> Result<(), Error> + 'f;

pub(crate) fn each<'a>(
    buffer: &mut Buffer<'a>,
    kinds: &[Option<usize>],
    fuel: &mut Fuel,
    act: &mut Do<'_, 'a>,
) -> Result<(), Error> {
    let mut from = 0usize;
    while let Some(own) = buffer.items.get(from).map(|item| item.syllable) {
        let rest = buffer.items.get(from..).unwrap_or_default();
        let len = rest.iter().take_while(|item| item.syllable == own).count();
        fuel.spend_usize(len.saturating_mul(16))?;
        let to = from.saturating_add(len);
        // (What is before the first is as one of the first rule.)
        let kind = own.checked_sub(1).map_or(Some(0), |i| kinds.get(i).copied().flatten());
        act(buffer, from, to, kind, fuel)?;
        from = to;
    }
    Ok(())
}

/// Puts a dotted circle where a syllable has nothing to stand on.
pub(crate) fn add_circles(
    buffer: &mut Buffer<'_>,
    (kinds, broken): (&[Option<usize>], usize),
    (circle, own, over): (Option<u16>, u8, u8),
    fuel: &mut Fuel,
) -> Result<(), Error> {
    let Some(circle) = circle.filter(|_| kinds.contains(&Some(broken))) else { return Ok(()) };
    let mut out: Vec<Item> = Vec::new();
    fuel.spend_usize(buffer.items.len().saturating_mul(2))?;
    // Whether one is still to be put in the syllable, and what it is put with.
    let mut wanted: Option<Item> = None;
    let mut last = 0usize;
    for &item in &buffer.items {
        if item.syllable != last {
            if let Some(one) = wanted.take() {
                push(&mut out, one.circle(circle, own))?;
            }
            last = item.syllable;
            let kind = last.checked_sub(1).and_then(|i| kinds.get(i)).copied().flatten();
            wanted = (kind == Some(broken)).then_some(item);
        }
        // (After an `r` that is written over the next.)
        if item.kind != over
            && let Some(one) = wanted.take()
        {
            push(&mut out, one.circle(circle, own))?;
        }
        push(&mut out, item)?;
    }
    if let Some(one) = wanted {
        push(&mut out, one.circle(circle, own))?;
    }
    buffer.items = out;
    Ok(())
}

impl Item {
    /// A dotted circle in the same syllable.
    fn circle(&self, id: u16, kind: u8) -> Self {
        // (Rules that pass over letters or marks do not pass over it: it is of no class.)
        let own = Self::new(id, self.cluster, 0);
        Self { kind, place: LAST, syllable: self.syllable, mask: self.mask, ..own }
    }
}

impl Plan {
    /// Finds which consonants have forms below others, or after them.
    fn look_at_consonants(&self, buffer: &mut Buffer<'_>, fuel: &mut Fuel) -> Result<(), Error> {
        let Some(virama) = self.virama else { return Ok(()) };
        let alone = !self.old && !self.script.is(&[b"mlym"]);
        // (Those just asked for are remembered: texts are of few letters.)
        let mut known: Vec<(u16, u8)> = Vec::new();
        for i in 0..buffer.items.len() {
            let Some(item) = buffer.items.get(i).filter(|item| item.place == BASE) else {
                continue;
            };
            let id = item.id;
            fuel.spend_usize(known.len() / 8)?;
            let place = if let Some(found) = known.iter().find(|one| one.0 == id) {
                found.1
            } else {
                let (after, before) = ([virama, id], [id, virama]);
                let any = |all: &[(u16, u16)], fuel: &mut Fuel| {
                    Ok(would(buffer, all, &after, alone, fuel)?
                        || would(buffer, all, &before, alone, fuel)?)
                };
                let place = if any(&self.below, fuel)? || any(&self.vatu, fuel)? {
                    BELOW
                } else if any(&self.post, fuel)? || any(&self.pref, fuel)? {
                    POST
                } else {
                    BASE
                };
                push(&mut known, (id, place))?;
                place
            };
            set_place(&mut buffer.items, i, place);
        }
        Ok(())
    }

    /// The main consonant: the last that has no form below or after another. And whether there is an `r` over the
    /// others, which is then the first.
    fn find_base(
        &self,
        buffer: &Buffer<'_>,
        items: &[Item],
        alone: bool,
        fuel: &mut Fuel,
    ) -> Result<(usize, bool), Error> {
        let (script, end) = (self.script, items.len());
        // An `r` over the others.
        let (mut base, mut limit, mut reph) = (end, 0usize, false);
        let third = kind(items, 2);
        let may = match script.reph {
            Reph::Plain => !has(JOINERS, third),
            Reph::Asked => third == JOINER,
            Reph::Own => false,
        };
        if !self.rphf.is_empty() && end >= 3 && may {
            let id = |i: usize| items.get(i).map_or(0, |item| item.id);
            let ids = [id(0), id(1), id(2)];
            reph = would(buffer, &self.rphf, &ids[..2], alone, fuel)?
                || (script.reph == Reph::Asked && would(buffer, &self.rphf, &ids, alone, fuel)?);
            limit = if reph { 2 } else { 0 };
        } else if script.reph == Reph::Own && kind(items, 0) == REPHA {
            (reph, limit) = (true, 1);
        }
        if reph {
            while is(items, limit, JOINERS) {
                limit = limit.saturating_add(1);
            }
            base = 0;
        }

        // The last consonant that has no form below or after another.
        let mut below = false;
        let mut i = end;
        while i > limit {
            i = i.saturating_sub(1);
            if is(items, i, CONSONANTS) {
                let place = place(items, i);
                base = i;
                if place != BELOW && (place != POST || below) {
                    break;
                }
                below |= place == BELOW;
            } else if i > 0
                && kind(items, i) == JOINER
                && kind(items, i.saturating_sub(1)) == VIRAMA
            {
                // (A joiner after a virama asks for half a letter before it.)
                break;
            }
        }
        if reph && base == 0 && limit <= 2 {
            reph = false;
        }
        Ok((base, reph))
    }

    /// Says which glyphs of a syllable in its order features are for.
    fn say_which(
        &self,
        buffer: &Buffer<'_>,
        items: &mut [Item],
        base: usize,
        alone: bool,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        let (script, end) = (self.script, items.len());
        for item in items.iter_mut().take_while(|item| item.place == TO_BE_REPH) {
            item.mask |= RPHF;
        }
        let below_too = if !self.old && script.below_before { BLWF } else { 0 };
        mark(items, 0, base, HALF | below_too);
        mark(items, base.saturating_add(1), end, BLWF | ABVF | PSTF);
        if self.old && script.is(&[b"deva"]) {
            // (`r` before others is half a letter, but with a joiner after it.)
            for i in 0..base.saturating_sub(1) {
                let next = i.saturating_add(2);
                if [kind(items, i), kind(items, i.saturating_add(1))] == [RA, VIRAMA]
                    && (next == base || kind(items, next) != JOINER)
                {
                    mark(items, i, next, BLWF);
                }
            }
        }
        if !self.pref.is_empty() {
            // The first two that become one that goes before.
            for i in base.saturating_add(1)..end.saturating_sub(1) {
                let id = |i: usize| items.get(i).map_or(0, |item| item.id);
                let ids = [id(i), id(i.saturating_add(1))];
                if would(buffer, &self.pref, &ids, alone, fuel)? {
                    mark(items, i, i.saturating_add(2), PREF);
                    break;
                }
            }
        }
        // What divides leaves no half letter before it.
        for i in 1..end {
            if kind(items, i) == DIVIDER {
                for j in (0..i).rev() {
                    fuel.spend(1)?;
                    if let Some(item) = items.get_mut(j) {
                        item.mask &= !HALF;
                    }
                    if is(items, j, CONSONANTS) {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    /// Finds the main consonant of a syllable, puts all else in its order around it, and says which glyphs
    /// features are for.
    fn order(
        &self,
        buffer: &mut Buffer<'_>,
        from: usize,
        to: usize,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        let script = self.script;
        let alone = !self.old && !script.is(&[b"mlym"]);
        let end = to.saturating_sub(from);
        let mut own: Vec<Item> = Vec::new();
        own.try_reserve_exact(end).map_err(|_e| Error::OutOfMemory)?;
        for &item in buffer.items.get(from..to).unwrap_or_default() {
            push(&mut own, item)?;
        }
        let items = &mut own[..];

        // (As Kannada was once written: `r`, virama, joiner is `r`, joiner, virama.)
        if script.is(&[b"knda"]) && [0, 1, 2].map(|i| kind(items, i)) == [RA, VIRAMA, JOINER] {
            carry(items, 1, 2);
        }

        let (mut base, reph) = self.find_base(buffer, items, alone, fuel)?;
        for item in items.iter_mut().take(base) {
            item.place = item.place.min(BEFORE);
        }
        set_place(items, base, BASE);
        if reph {
            set_place(items, 0, TO_BE_REPH);
        }

        // Fonts of the old rules have the first virama after the main consonant behind the last one.
        if self.old {
            let twice = script.is(&[b"knda"]);
            let virama =
                (base.saturating_add(1)..end).find(|&i| kind(items, i) == VIRAMA).unwrap_or(end);
            let last = (virama.saturating_add(1)..end)
                .rev()
                .find(|&i| is(items, i, CONSONANTS) || (twice && kind(items, i) == VIRAMA));
            if let Some(last) = last.filter(|&i| kind(items, i) != VIRAMA) {
                carry(items, virama, last);
            }
        }

        Self::go_along(items, base);

        // All in its order; signs before the consonant the other way around, each with what is on it.
        for (turn, item) in (0usize..).zip(&mut *items) {
            item.turn = turn;
        }
        sort(items, |a, b| (a.place, a.turn) <= (b.place, b.turn));
        base = items.iter().position(|item| item.place >= BASE).unwrap_or(end);
        base = if place(items, base) == BASE { base } else { end };
        let signs = |item: &Item| item.place == SIGN_BEFORE;
        if let (Some(a), Some(b)) = (items.iter().position(signs), items.iter().rposition(signs))
            && a < b
        {
            turn_around(items, a, b);
            let mut from = a;
            for i in a..=b {
                if has(SIGNS, kind(items, i)) {
                    turn_around(items, from, i);
                    from = i.saturating_add(1);
                }
            }
        }

        self.say_which(buffer, items, base, alone, fuel)?;
        for (slot, &item) in buffer.items.iter_mut().skip(from).zip(items.iter()) {
            *slot = item;
        }
        Ok(())
    }

    /// Lets each sign of no place of its own go where the one before it goes; and what is between consonants
    /// after the main one, with the later.
    fn go_along(items: &mut [Item], base: usize) {
        let small = JOINERS | of(&[NUKTA, REGISTER, MEDIAL, VIRAMA]);
        let mut last = FIRST;
        // Where the last stands that is no sign before the consonant.
        let mut other: Option<u8> = None;
        for i in 0..items.len() {
            if let Some(before) = i.checked_sub(1).map(|i| place(items, i))
                && before != SIGN_BEFORE
            {
                other = Some(before);
            }
            let (own, at) = (kind(items, i), place(items, i));
            if has(small, own) {
                // (A virama does not go before with a sign.)
                let stays = own == VIRAMA && last == SIGN_BEFORE;
                set_place(items, i, other.filter(|_| stays).unwrap_or(last));
            } else if at != OF_ALL {
                if own == SIGN_AFTER
                    && let Some(before) = i.checked_sub(1)
                    && kind(items, before) == MODIFIER
                {
                    set_place(items, before, at);
                }
                last = at;
            }
        }
        let mut last = base;
        for i in base.saturating_add(1)..items.len() {
            if is(items, i, CONSONANTS) {
                let at = place(items, i);
                for item in items.iter_mut().take(i).skip(last.saturating_add(1)) {
                    if item.place < OF_ALL {
                        item.place = at;
                    }
                }
                last = i;
            } else if has(SIGNS, kind(items, i)) {
                last = i;
            }
        }
    }

    /// Puts what has become of a syllable in its last order: signs before what is left of half letters, `r` over
    /// the others at its place, and one that goes before the main consonant there.
    fn order_again(&self, items: &mut [Item], in_word: bool, fuel: &mut Fuel) -> Result<(), Error> {
        let script = self.script;
        let end = items.len();
        for item in &mut *items {
            // (A virama that was made one with something, and then came apart again, is one.)
            if Some(item.id) == self.virama && item.came_apart_again() {
                item.kind = VIRAMA;
                item.made = crate::apply::Made::Given;
            }
        }
        let mut before = !self.pref.is_empty();
        let virama = |items: &[Item], i: usize| is(items, i, VIRAMAS);

        // The main consonant again.
        let mut base = items.iter().position(|item| item.place >= BASE).unwrap_or(end);
        if base < end {
            if before {
                let after = base.saturating_add(1)..end;
                let asked =
                    after.clone().find(|&i| items.get(i).is_some_and(|it| it.mask & PREF != 0));
                if let Some(i) = asked
                    && !items.get(i).is_some_and(|item| item.changed && item.is_one_of_several())
                {
                    // One that should have gone before the main consonant and has no such form: it is that now.
                    base = i;
                    while base < end && virama(items, base) {
                        base = base.saturating_add(1);
                    }
                    set_place(items, base, BASE);
                    before = false;
                }
            }
            if base < end && script.is(&[b"mlym"]) {
                // Consonants that have no form below are main ones too.
                let past_joiners = |items: &[Item], mut i: usize| {
                    while is(items, i, JOINERS) {
                        i = i.saturating_add(1);
                    }
                    i
                };
                let mut i = base.saturating_add(1);
                while i < end {
                    i = past_joiners(items, i);
                    if !virama(items, i) {
                        break;
                    }
                    i = past_joiners(items, i.saturating_add(1));
                    if is(items, i, CONSONANTS) && place(items, i) == BELOW {
                        base = i;
                        set_place(items, base, BASE);
                    }
                    i = i.saturating_add(1);
                }
            }
            if base > 0 && base < end && place(items, base) > BASE {
                base = base.saturating_sub(1);
            }
        }
        if base == end && base > 0 && is(items, base.saturating_sub(1), of(&[JOINER])) {
            base = base.saturating_sub(1);
        }
        if base < end {
            while base > 0 && is(items, base, of(&[NUKTA, VIRAMA])) {
                base = base.saturating_sub(1);
            }
        }

        base = self.move_signs(items, base, fuel)?;
        base = self.move_reph(items, base);
        if before && base.saturating_add(1) < end {
            self.move_before(items, base);
        }
        if !in_word && place(items, 0) == SIGN_BEFORE {
            mark(items, 0, 1, INIT);
        }
        Ok(())
    }

    /// Signs before the consonant go to right before it, or after the last virama that shows: a sign belongs to
    /// what it is said with.
    fn move_signs(
        &self,
        items: &mut [Item],
        mut base: usize,
        fuel: &mut Fuel,
    ) -> Result<usize, Error> {
        let end = items.len();
        if end < 2 || base == 0 {
            return Ok(base);
        }
        let mut to = base.saturating_sub(if base == end { 2 } else { 1 });
        if !self.script.is(&[b"mlym", b"taml"]) {
            loop {
                while to > 0 && !is(items, to, SIGNS | VIRAMAS) {
                    to = to.saturating_sub(1);
                }
                if !is(items, to, VIRAMAS) || place(items, to) == SIGN_BEFORE {
                    to = 0;
                    break;
                }
                let next = to.saturating_add(1);
                if next < end && kind(items, next) == JOINER && to > 0 {
                    to = to.saturating_sub(1);
                    continue;
                }
                if next < end && kind(items, next) == DIVIDER {
                    to = next;
                }
                break;
            }
        }
        if to > 0 && place(items, to) != SIGN_BEFORE {
            for i in (1..=to).rev() {
                let old = i.saturating_sub(1);
                if place(items, old) == SIGN_BEFORE {
                    if old < base && base <= to {
                        base = base.saturating_sub(1);
                    }
                    fuel.spend_usize(to.saturating_sub(old))?;
                    carry(items, old, to);
                    to = to.saturating_sub(1);
                }
            }
        }
        Ok(base)
    }

    /// `r` over the others goes to its place, which is not the same in any two scripts.
    fn move_reph(&self, items: &mut [Item], base: usize) -> usize {
        let end = items.len();
        let Some(&own) = items.first() else { return base };
        let made = (own.kind == REPHA) != own.is_one_of_several();
        if end < 2 || own.place != TO_BE_REPH || !made {
            return base;
        }
        let wanted = self.script.reph_place;
        let to = 'found: {
            // After the first virama that shows, and a joiner on it.
            if let Some(at) = (1..base).find(|&i| is(items, i, VIRAMAS)) {
                let next = at.saturating_add(1);
                break 'found if next < base && is(items, next, JOINERS) { next } else { at };
            }
            let upto = |stops: &dyn Fn(u8) -> bool| {
                let mut to = base;
                while to.saturating_add(1) < end && !stops(place(items, to.saturating_add(1))) {
                    to = to.saturating_add(1);
                }
                (to < end).then_some(to)
            };
            if wanted == AFTER_MAIN
                && let Some(to) = upto(&|at| at > AFTER_MAIN)
            {
                break 'found to;
            }
            if wanted == AFTER_BELOW
                && let Some(to) = upto(&|at| matches!(at, POST | AFTER_POST | OF_ALL))
            {
                break 'found to;
            }
            // At the end, but for the signs of the whole; before a virama that is a sign's.
            let mut to = end.saturating_sub(1);
            while to > 0 && place(items, to) == OF_ALL {
                to = to.saturating_sub(1);
            }
            if is(items, to, VIRAMAS) {
                // (Before as many more glyphs as there are signs, up to where it then is.)
                let mut i = base.saturating_add(1);
                while i < to {
                    if has(SIGNS, kind(items, i)) {
                        to = to.saturating_sub(1);
                    }
                    i = i.saturating_add(1);
                }
            }
            to
        };
        carry(items, 0, to);
        if base > 0 && base <= to { base.saturating_sub(1) } else { base }
    }

    /// A consonant made one that goes before the main one is put there.
    fn move_before(&self, items: &mut [Item], base: usize) {
        let end = items.len();
        let asked = (base.saturating_add(1)..end)
            .find(|&i| items.get(i).is_some_and(|item| item.mask & PREF != 0));
        let Some(old) = asked.filter(|&i| items.get(i).is_some_and(Item::is_one_of_several)) else {
            return;
        };
        let mut to = base;
        if !self.script.is(&[b"mlym", b"taml"]) {
            while to > 0 && !is(items, to.saturating_sub(1), SIGNS | VIRAMAS) {
                to = to.saturating_sub(1);
            }
        }
        if to > 0 && is(items, to.saturating_sub(1), VIRAMAS) && is(items, to, JOINERS) {
            to = to.saturating_add(1);
        }
        carry(items, old, to);
    }
}
