//! Khmer: consonants under others, each after a sign that is not seen, and vowels on all sides.

use crate::apply::{Buffer, IN_SYLLABLE, STOPS_AT_DIVIDERS, STOPS_AT_JOINERS};
use crate::indic::{
    CIRCLE, CONSONANT, DIVIDER, JOINER, PLACEHOLDER, RA, REPHA, VIRAMA, add_circles, carry,
    characters, each, fill, kind, look, mark, number_again, of, syllables,
};
use crate::layout::{ALL, Char, Layout, Shaping};
use crate::syllable::{Rule, opt, or};
use crate::{Error, Fuel};
use paranoid_unicode::{Side, Syllabic, decompose, side, syllabic};

/// Signs that change a consonant; those that go anywhere after it; and those at the end.
const ON_CONSONANT: u8 = 20;
const ANYWHERE: u8 = 21;
const AT_END: u8 = 22;
/// Vowels, by the side they stand on.
const ABOVE: u8 = 26;
const BELOW: u8 = 27;
const BEFORE: u8 = 28;
const AFTER: u8 = 29;

const PREF: u16 = 1 << 1;
/// For all after the first.
const REST: u16 = 1 << 2;
const CFAR: u16 = 1 << 3;

/// The rules of [`grammar`] by number.
const BROKEN: usize = 1;

/// What characters are by Unicode's word for them.
const KINDS: &[(Syllabic, u8)] = &[
    (Syllabic::Consonant, CONSONANT),
    (Syllabic::Vowel, CONSONANT),
    (Syllabic::VowelIndependent, CONSONANT),
    (Syllabic::InvisibleStacker, VIRAMA),
    (Syllabic::Virama, VIRAMA),
    (Syllabic::Joiner, JOINER),
    (Syllabic::NonJoiner, DIVIDER),
    (Syllabic::Number, PLACEHOLDER),
    (Syllabic::ConsonantPlaceholder, PLACEHOLDER),
];

fn sort_of(c: char) -> (u8, u8) {
    let kind = match u32::from(c) {
        0x179A => RA,
        0x17C9 | 0x17CA | 0x17CC => ON_CONSONANT,
        0x17C6 | 0x17CB | 0x17CD..=0x17D1 => ANYWHERE,
        0x17C7 | 0x17C8 | 0x17D3 | 0x17DD => AT_END,
        0x25CC => CIRCLE,
        0xA0 | 0xD7 | 0x17D9 | 0x2010..=0x2015 | 0x2022 | 0x25FB..=0x25FE => PLACEHOLDER,
        _ => {
            let at = side(c);
            let vowel = if at == Side::Left {
                BEFORE
            } else if at == Side::Bottom {
                BELOW
            } else if matches!(at, Side::Top | Side::TopAndLeft) {
                ABOVE
            } else {
                AFTER
            };
            look(KINDS, syllabic(c), vowel)
        }
    };
    (kind, 0)
}

fn grammar() -> [Rule; 2] {
    let joiners = of(&[JOINER, DIVIDER]);
    let letters = of(&[CONSONANT, RA]);
    let letter = |r: &mut Rule| {
        let parts = [r.maybe(joiners), r.one(of(&[ON_CONSONANT]))];
        let sign = r.then(&parts);
        let parts = [r.one(letters), opt(sign)];
        r.then(&parts)
    };
    let anywhere = |r: &mut Rule| {
        let any = r.one(joiners);
        let parts = [r.many(any), r.one(of(&[ANYWHERE]))];
        let one = r.then(&parts);
        r.many(one)
    };
    let tail = |r: &mut Rule| {
        let parts = [r.one(of(&[VIRAMA])), letter(r)];
        let below = r.then(&parts);
        let below = r.many(below);
        let alone = r.one(of(&[VIRAMA]));
        let parts = [r.maybe(joiners), r.one(of(&[ABOVE]))];
        let above = r.then(&parts);
        let parts = [r.one(of(&[VIRAMA])), r.one(letters)];
        let last = r.then(&parts);
        let ends = r.one(of(&[AT_END]));
        let parts = [
            anywhere(r),
            r.maybe(of(&[BEFORE])),
            anywhere(r),
            r.maybe(of(&[BELOW])),
            anywhere(r),
            opt(above),
            anywhere(r),
            r.maybe(of(&[AFTER])),
            anywhere(r),
            opt(last),
            r.many(ends),
        ];
        let signs = r.then(&parts);
        let parts = [r.maybe(of(&[ON_CONSONANT])), below, or(alone, signs)];
        r.then(&parts)
    };
    [
        Rule::new(|r| {
            let start = or(letter(r), r.one(of(&[PLACEHOLDER, CIRCLE])));
            let tail = tail(r);
            r.then(&[start, tail])
        }),
        Rule::new(tail),
    ]
}

/// The vowels of two sides, of which Unicode does not say that they are two.
fn split(c: char) -> Option<(char, Option<char>)> {
    match u32::from(c) {
        0x17BE | 0x17BF | 0x17C0 | 0x17C4 | 0x17C5 => Some(('\u{17C1}', Some(c))),
        _ => decompose(c),
    }
}

pub(crate) fn substitute<'a>(
    layout: Layout<'a>,
    (text, how, most): (&[Char], Shaping, usize),
    glyph: &impl Fn(char) -> Option<u16>,
    fuel: &mut Fuel,
) -> Result<Buffer<'a>, Error> {
    let mut buffer = Buffer::new(layout, most);
    fill(&mut buffer, &characters(text, &split, glyph, fuel)?, &sort_of)?;
    buffer.stage(how, &[(*b"rvrn", ALL)], fuel)?;
    buffer.stage(how, &[(*b"ltra", ALL), (*b"ltrm", ALL)], fuel)?;
    let kinds = syllables(&mut buffer, &grammar(), fuel)?;
    add_circles(&mut buffer, (&kinds, BROKEN), (glyph('\u{25CC}'), CIRCLE, REPHA), fuel)?;
    each(&mut buffer, &kinds, fuel, &mut |buffer, from, to, kind, fuel| {
        if kind.is_some()
            && let Some(items) = buffer.items.get_mut(from..to)
        {
            order(items, fuel)?;
        }
        Ok(())
    })?;
    let own = |mask: u16| mask | IN_SYLLABLE | STOPS_AT_JOINERS | STOPS_AT_DIVIDERS;
    buffer.stage(
        how,
        &[
            (*b"locl", ALL | IN_SYLLABLE),
            (*b"ccmp", ALL | IN_SYLLABLE),
            (*b"pref", own(PREF)),
            (*b"blwf", own(REST)),
            (*b"abvf", own(REST)),
            (*b"pstf", own(REST)),
            (*b"cfar", own(CFAR)),
        ],
        fuel,
    )?;
    let own = ALL | STOPS_AT_JOINERS | STOPS_AT_DIVIDERS;
    buffer.stage(
        how,
        &[
            (*b"pres", own),
            (*b"abvs", own),
            (*b"blws", own),
            (*b"psts", own),
            (*b"rlig", ALL),
            (*b"calt", ALL),
            (*b"rclt", ALL),
            // (What other scripts have for show Khmer cannot do without.)
            (*b"clig", ALL),
            (*b"smcp", if how.small_capitals { ALL } else { 0 }),
        ],
        fuel,
    )?;
    number_again(&mut buffer);
    Ok(buffer)
}

/// Puts vowels that stand before their consonant there, and `r` under it, which stands before it too.
fn order(items: &mut [crate::apply::Item], fuel: &mut Fuel) -> Result<(), Error> {
    let end = items.len();
    mark(items, 1, end, REST);
    let mut below = 0u8;
    for i in 1..end {
        let next = i.saturating_add(1);
        if kind(items, i) == VIRAMA && below <= 2 && next < end {
            below = below.saturating_add(1);
            if kind(items, next) == RA {
                mark(items, i, i.saturating_add(2), PREF);
                fuel.spend_usize(i.saturating_mul(2))?;
                carry(items, i, 0);
                carry(items, next, 1);
                mark(items, i.saturating_add(2), end, CFAR);
                below = 2;
            }
        } else if kind(items, i) == BEFORE {
            fuel.spend_usize(i)?;
            carry(items, i, 0);
        }
    }
    Ok(())
}
