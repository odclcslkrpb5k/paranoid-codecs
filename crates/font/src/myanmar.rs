//! Burmese and the other languages written in its script.

use crate::apply::{Buffer, IN_SYLLABLE, Item, STOPS_AT_JOINERS};
use crate::indic::{
    ACCENT, AFTER_BELOW, AFTER_MAIN, BASE, BEFORE, BEFORE_BELOW, BELOW, CIRCLE, CONSONANT, DIVIDER,
    JOINER, MODIFIER, NUKTA, PLACEHOLDER, RA, REPHA, SIGN_BEFORE, STACKER, VIRAMA, VOWEL,
    add_circles, characters, each, fill, has, kind, look, number_again, of, place, set_place,
    syllables, turn_around,
};
use crate::layout::{ALL, Char, Layout, Shaping};
use crate::syllable::{Rule, opt, or};
use crate::{Error, Fuel};
use paranoid_unicode::{Side, Syllabic, decompose, side, sort, syllabic};

/// The sign that takes a vowel away and is seen.
const KILLER: u8 = 20;
/// Consonants written on others: `h`, `r`, `w`, `y` and Mon's `l`.
const H: u8 = 21;
const R: u8 = 22;
const W: u8 = 23;
const Y: u8 = 24;
const L: u8 = 25;
/// Vowels, by the side they stand on.
const ABOVE: u8 = 26;
const UNDER: u8 = 27;
const AHEAD: u8 = 28;
const AFTER: u8 = 29;
/// A tone of Karen's; and what chooses a variant.
const TONE: u8 = 30;
const VARIANT: u8 = 31;

/// The rules of [`grammar`] by number.
const JOINERS: usize = 1;
const BROKEN: usize = 2;

/// What characters are by Unicode's word for them.
const KINDS: &[(Syllabic, u8)] = &[
    (Syllabic::Consonant, CONSONANT),
    (Syllabic::Vowel, VOWEL),
    (Syllabic::VowelIndependent, VOWEL),
    (Syllabic::ConsonantWithStacker, STACKER),
    (Syllabic::InvisibleStacker, VIRAMA),
    (Syllabic::Virama, VIRAMA),
    (Syllabic::Joiner, JOINER),
    (Syllabic::NonJoiner, DIVIDER),
    (Syllabic::Number, PLACEHOLDER),
    (Syllabic::ConsonantPlaceholder, PLACEHOLDER),
];

/// The kind of a vowel over its letter, under it or after it.
fn by_height(c: char) -> u8 {
    if side(c) == Side::Bottom {
        UNDER
    } else if side(c) == Side::Top {
        ABOVE
    } else {
        AFTER
    }
}

fn sort_of(c: char) -> (u8, u8) {
    let kind = match u32::from(c) {
        0x1004 | 0x101B | 0x105A => RA,
        0x1032 | 0x1036 => ACCENT,
        0x1037 | 0xAA7C | 0xAA7D => NUKTA,
        0x103A => KILLER,
        0x103B | 0x105E | 0x105F => Y,
        0x103C => R,
        0x103D | 0x1082 => W,
        0x103E => H,
        0x1060 => L,
        0x1063 | 0x1064 | 0x1069..=0x106D | 0xAA7B => TONE,
        0x1038 | 0x1087..=0x108D | 0x108F | 0x109A..=0x109C => MODIFIER,
        0xFE00..=0xFE0F => VARIANT,
        0x25CC => CIRCLE,
        0xA0 | 0xD7 | 0x104A | 0x104B | 0x2010..=0x2015 | 0x2022 | 0x25FB..=0x25FE => PLACEHOLDER,
        _ => {
            let vowel = if side(c) == Side::Left { AHEAD } else { by_height(c) };
            look(KINDS, syllabic(c), vowel)
        }
    };
    (kind, 0)
}

fn grammar() -> [Rule; 3] {
    let letters = of(&[CONSONANT, RA, VOWEL]);
    let killer = of(&[KILLER]);
    let variant = of(&[VARIANT]);
    let over = |r: &mut Rule| {
        let parts = [r.one(of(&[RA])), r.one(killer), r.one(of(&[VIRAMA]))];
        r.then(&parts)
    };
    // Accents, and a dot below with the killer on it.
    let accents = |r: &mut Rule| {
        let accent = r.one(of(&[ACCENT]));
        let parts = [r.one(of(&[NUKTA])), r.maybe(killer)];
        let dot = r.then(&parts);
        let parts = [r.many(accent), opt(dot)];
        r.then(&parts)
    };
    let tail = |r: &mut Rule| {
        let parts = [r.one(of(&[VIRAMA])), r.one(letters), r.maybe(variant)];
        let below = r.then(&parts);
        let below = r.many(below);
        let alone = r.one(of(&[VIRAMA]));

        let kills = r.one(killer);
        let kills = r.many(kills);
        let parts = [r.one(of(&[W])), r.maybe(of(&[H])), r.maybe(of(&[L]))];
        let w = r.then(&parts);
        let parts = [r.one(of(&[H])), r.maybe(of(&[L]))];
        let h = r.then(&parts);
        let l = r.one(of(&[L]));
        let parts = [or(w, or(h, l)), r.maybe(killer)];
        let last = r.then(&parts);
        let parts = [r.maybe(of(&[Y])), r.maybe(killer), r.maybe(of(&[R])), opt(last)];
        let medials = r.then(&parts);

        let parts = [r.one(of(&[AHEAD])), r.maybe(variant)];
        let ahead = r.then(&parts);
        let (above, under) = (r.one(of(&[ABOVE])), r.one(of(&[UNDER])));
        let parts = [r.many(ahead), r.many(above), r.many(under), accents(r)];
        let vowels = r.then(&parts);

        let (kill, above) = (r.one(killer), r.one(of(&[ABOVE])));
        let parts = [
            r.one(of(&[AFTER])),
            r.maybe(of(&[H])),
            r.maybe(of(&[L])),
            r.many(kill),
            r.many(above),
            accents(r),
        ];
        let after = r.then(&parts);
        let after = r.many(after);

        let accent = r.one(of(&[ACCENT]));
        let parts = [r.one(of(&[TONE])), r.many(accent), r.maybe(of(&[NUKTA])), r.maybe(killer)];
        let tone = r.then(&parts);
        let tones = or(tone, r.one(of(&[MODIFIER])));
        let parts = [kills, medials, vowels, after, r.many(tones), r.maybe(of(&[JOINER, DIVIDER]))];
        let signs = r.then(&parts);
        r.then(&[below, or(alone, signs)])
    };
    [
        Rule::new(|r| {
            let start = or(over(r), r.one(of(&[STACKER])));
            let parts = [
                opt(start),
                r.one(letters | of(&[PLACEHOLDER, CIRCLE])),
                r.maybe(variant),
                tail(r),
            ];
            r.then(&parts)
        }),
        // (A joiner by itself wants nothing to stand on.)
        Rule::new(|r| r.one(of(&[JOINER, DIVIDER]))),
        Rule::new(|r| {
            let parts = [opt(over(r)), r.maybe(variant), tail(r)];
            r.then(&parts)
        }),
    ]
}

pub(crate) fn substitute<'a>(
    layout: Layout<'a>,
    (text, how, most): (&[Char], Shaping, usize),
    glyph: &impl Fn(char) -> Option<u16>,
    fuel: &mut Fuel,
) -> Result<Buffer<'a>, Error> {
    let mut buffer = Buffer::new(layout, most);
    fill(&mut buffer, &characters(text, &decompose, glyph, fuel)?, &sort_of)?;
    buffer.stage(how, &[(*b"rvrn", ALL)], fuel)?;
    buffer.stage(how, &[(*b"ltra", ALL), (*b"ltrm", ALL)], fuel)?;
    let kinds = syllables(&mut buffer, &grammar(), fuel)?;
    buffer.stage(how, &[(*b"locl", ALL | IN_SYLLABLE), (*b"ccmp", ALL | IN_SYLLABLE)], fuel)?;
    add_circles(&mut buffer, (&kinds, BROKEN), (glyph('\u{25CC}'), CIRCLE, REPHA), fuel)?;
    each(&mut buffer, &kinds, fuel, &mut |buffer, from, to, kind, _| {
        if kind.is_some_and(|kind| kind != JOINERS)
            && let Some(items) = buffer.items.get_mut(from..to)
        {
            order(items);
        }
        Ok(())
    })?;
    let own = ALL | IN_SYLLABLE | STOPS_AT_JOINERS;
    for tag in [*b"rphf", *b"pref", *b"blwf", *b"pstf"] {
        buffer.stage(how, &[(tag, own)], fuel)?;
    }
    let own = ALL | STOPS_AT_JOINERS;
    let when = |tag: [u8; 4], on: bool| (tag, if on { ALL } else { 0 });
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
            when(*b"liga", how.ligatures),
            when(*b"clig", how.ligatures),
            when(*b"smcp", how.small_capitals),
        ],
        fuel,
    )?;
    number_again(&mut buffer);
    Ok(buffer)
}

/// Puts a syllable in the order it is drawn.
fn order(items: &mut [Item]) {
    let end = items.len();
    let letters = of(&[CONSONANT, RA, VOWEL, STACKER, PLACEHOLDER, CIRCLE]);
    // `ng` over the others: three characters.
    let over = end >= 3 && [0, 1, 2].map(|i| kind(items, i)) == [RA, KILLER, VIRAMA];
    let from = if over { 3 } else { 0 };
    let base = (from..end).find(|&i| has(letters, kind(items, i)));
    let base = base.unwrap_or(if over { 0 } else { from });
    for i in 0..end.min(base.max(from)) {
        set_place(items, i, if i < from { AFTER_MAIN } else { BEFORE });
    }
    let start = base.max(from);
    set_place(items, start, BASE);
    let mut at = AFTER_MAIN;
    for i in start.saturating_add(1)..end {
        let own = match kind(items, i) {
            R => BEFORE,
            AHEAD => SIGN_BEFORE,
            VARIANT => place(items, i.saturating_sub(1)),
            UNDER if at == AFTER_MAIN => {
                at = BELOW;
                at
            }
            ACCENT if at == BELOW => BEFORE_BELOW,
            UNDER if at == BELOW => at,
            _ if at == BELOW => {
                at = AFTER_BELOW;
                at
            }
            _ => at,
        };
        set_place(items, i, own);
    }
    for (turn, item) in (0usize..).zip(&mut *items) {
        item.turn = turn;
    }
    sort(items, |a, b| (a.place, a.turn) <= (b.place, b.turn));
    // Vowels before the consonant the other way around, each with what chooses its variant.
    let ahead = |item: &Item| item.place == SIGN_BEFORE;
    if let (Some(a), Some(b)) = (items.iter().position(ahead), items.iter().rposition(ahead)) {
        turn_around(items, a, b);
        let mut from = a;
        for i in a..=b {
            if kind(items, i) == AHEAD {
                turn_around(items, from, i);
                from = i.saturating_add(1);
            }
        }
    }
}
