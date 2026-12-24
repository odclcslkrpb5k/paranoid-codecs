//! The scripts of South and South-East Asia that have no rules of their own, but one set for all: OpenType's
//! Universal Shaping Engine. Sinhala, Tibetan, Javanese, Balinese and many more.
//!
//! What a character is comes from Unicode's two properties for it, with the exceptions `HarfBuzz` has.

use crate::apply::{Buffer, IN_SYLLABLE, Item, STOPS_AT_JOINERS};
use crate::indic::{
    add_circles, carry, characters, each, fill, has, is, kind, mark, number_again, of, syllables,
};
use crate::layout::{ALL, Char, Layout, Shaping};
use crate::syllable::{Kinds, Rule, opt, or};
use crate::{Error, Fuel};
use paranoid_unicode::{
    Joining, Side, Syllabic, decompose, is_ignorable, is_mark, joining, side, syllabic,
};

const OTHER: u8 = 0;
const LETTER: u8 = 1;
/// One of those that a joiner makes one number of (Brahmi's); and what stands for a letter.
const NUMBER: u8 = 2;
const PLACE: u8 = 3;
/// It joins what is around it and is not seen: a joiner, what chooses a variant.
const UNSEEN: u8 = 4;
const DIVIDER: u8 = 5;
const VIRAMA: u8 = 6;
/// A virama that may be a vowel's sign: Sinhala's.
const VIRAMA_OR_SIGN: u8 = 7;
const STACKER: u8 = 8;
/// Tai Tham's.
const SAKOT: u8 = 9;
const NUMBER_JOINER: u8 = 10;
const REPHA: u8 = 11;
const WITH_STACKER: u8 = 12;
const BELOW: u8 = 13;
/// By where they stand: over, under, after, before.
const FINAL: [u8; 4] = [14, 15, 16, 16];
const MEDIAL: [u8; 4] = [17, 18, 19, 20];
const VOWEL: [u8; 4] = [21, 22, 23, 24];
const VOWEL_SIGN: [u8; 4] = [25, 26, 27, 28];
const LETTER_SIGN: [u8; 4] = [29, 30, 30, 30];
const SYMBOL_SIGN: u8 = 31;
const LAST_SIGN: [u8; 4] = [33, 34, 35, 35];
/// It takes a vowel away, and nothing comes with it: Batak's.
const KILLER: u8 = 36;

/// Which glyphs features are for: an `r` over the others, and syllables by where they are in a word.
const RPHF: u16 = 1 << 1;
const ISOL: u16 = 1 << 2;
const INIT: u16 = 1 << 3;
const MEDI: u16 = 1 << 4;
const FINA: u16 = 1 << 5;

/// The rules of [`grammar`] by number.
const NUMBERS: usize = 1;
const ALONE: usize = 3;
const BROKEN: usize = 4;

/// The scripts set so. (Those of them whose letters join as Arabic's do are not done here.)
const SCRIPTS: &[&[u8; 4]] = &[
    b"ahom", b"bali", b"batk", b"bhks", b"brah", b"bugi", b"buhd", b"cakm", b"cham", b"diak",
    b"dogr", b"gong", b"gonm", b"gran", b"hano", b"java", b"kali", b"kawi", b"khoj", b"kits",
    b"kthi", b"lana", b"lepc", b"limb", b"mahj", b"maka", b"marc", b"modi", b"mtei", b"mult",
    b"nand", b"newa", b"rjng", b"saur", b"shrd", b"sidd", b"sind", b"sinh", b"soyo", b"sund",
    b"sylo", b"tagb", b"takr", b"tale", b"tavt", b"tfng", b"tglg", b"tibt", b"tirh", b"zanb",
];

pub(crate) fn is_for(script: [u8; 4]) -> bool {
    SCRIPTS.contains(&&script)
}

/// What Unicode does not say of a character, or says otherwise than fonts have it.
fn what_of(c: char) -> Syllabic {
    match u32::from(c) {
        0x1CE2..=0x1CE8 => Syllabic::CantillationMark,
        0xF18 | 0xF19 | 0xF3E | 0xF3F => Syllabic::VowelDependent,
        // (Of Limbu, Tai Tham and Cham: said after the vowel; and two of Tibetan.)
        0x1CED | 0x193A | 0x1A7F | 0xAA29 | 0xF86 | 0xF87 => Syllabic::ToneMark,
        // Chakma's and Tibetan's, which vowels may follow.
        0x11134 | 0xF71 => Syllabic::Nukta,
        // Tibetan's, which stands by itself; and a sign of Sharada's that is a letter.
        0xF7F => Syllabic::Other,
        0x111DA => Syllabic::Consonant,
        _ => syllabic(c),
    }
}

fn side_of(c: char) -> Side {
    match u32::from(c) {
        0x1C29 => Side::Left,
        0xA9BE => Side::Right,
        // Written after others that stand over their letter, though they stand elsewhere: of Buginese, Tai Viet,
        // Cham and Grantha; and vowels of Tibetan and Chakma under a letter go before those over it.
        0x1A18 | 0xAAB4 | 0xAA35 | 0x11302 | 0x11303 | 0xF74 | 0x1112A | 0x1112B | 0x11131
        | 0x11132 => Side::Top,
        0xF72 | 0xF7A..=0xF7D | 0xF80 | 0x11127..=0x11129 | 0x1112D | 0x11130 => Side::Bottom,
        _ => side(c),
    }
}

/// Over, under, after or before, of all signs; and of vowels and medials that are on more than one side.
const SIDES: &[(Side, usize)] =
    &[(Side::Top, 0), (Side::Bottom, 1), (Side::Overstruck, 1), (Side::Right, 2), (Side::Left, 3)];
const VOWEL_SIDES: &[(Side, usize)] = &[
    (Side::TopAndBottom, 0),
    (Side::TopAndBottomAndRight, 0),
    (Side::TopAndRight, 0),
    (Side::BottomAndRight, 1),
    (Side::TopAndLeft, 3),
    (Side::TopAndLeftAndRight, 3),
    (Side::LeftAndRight, 3),
];
const MEDIAL_SIDES: &[(Side, usize)] =
    &[(Side::BottomAndLeft, 1), (Side::BottomAndRight, 1), (Side::TopAndBottomAndLeft, 3)];

/// One of four kinds, by the side a sign stands on.
fn by_side(kinds: [u8; 4], own: Side, more: &[(Side, usize)]) -> u8 {
    let at = SIDES.iter().chain(more).find(|one| one.0 == own);
    at.and_then(|one| kinds.get(one.1)).copied().unwrap_or(OTHER)
}

fn sort_of(c: char) -> (u8, u8) {
    use Syllabic as S;
    let (what, at) = (what_of(c), side_of(c));
    let own = match u32::from(c) {
        0x25CC => Some(LETTER),
        0x1A60 => Some(SAKOT),
        0xDCA => Some(VIRAMA_OR_SIGN),
        0x1BF2 | 0x1BF3 => Some(KILLER),
        0x1B6B..=0x1B73 => Some(SYMBOL_SIGN),
        0x2015 | 0x2022 | 0x25FB..=0x25FE => Some(PLACE),
        _ => None,
    };
    if let Some(kind) = own {
        return (kind, 0);
    }
    let kind = match what {
        S::NonJoiner => DIVIDER,
        S::Joiner => UNSEEN,
        S::Virama => VIRAMA,
        S::InvisibleStacker => STACKER,
        S::NumberJoiner => NUMBER_JOINER,
        S::BrahmiJoiningNumber => NUMBER,
        S::ConsonantPlaceholder => PLACE,
        S::ConsonantWithStacker => WITH_STACKER,
        S::ConsonantPrecedingRepha | S::ConsonantPrefixed => REPHA,
        S::Number | S::Consonant | S::ConsonantHeadLetter | S::ToneLetter | S::VowelIndependent => {
            LETTER
        }
        // (Those of these that are no marks.)
        S::Avagraha
        | S::Bindu
        | S::ConsonantFinal
        | S::ConsonantMedial
        | S::ConsonantSubjoined
        | S::Vowel
        | S::VowelDependent
            if !is_mark(c) =>
        {
            LETTER
        }
        S::ConsonantFinal | S::ConsonantSucceedingRepha => by_side(FINAL, at, &[]),
        S::SyllableModifier => by_side(LAST_SIGN, at, &[(Side::Nowhere, 2)]),
        S::ConsonantMedial | S::ConsonantInitialPostfixed => by_side(MEDIAL, at, MEDIAL_SIDES),
        S::Nukta | S::GeminationMark | S::ConsonantKiller => by_side(LETTER_SIGN, at, &[]),
        S::ConsonantSubjoined => BELOW,
        S::PureKiller | S::Vowel | S::VowelDependent => by_side(VOWEL, at, VOWEL_SIDES),
        S::ToneMark | S::CantillationMark | S::RegisterShifter | S::Visarga | S::Bindu => {
            by_side(VOWEL_SIGN, at, &[])
        }
        S::Avagraha | S::ConsonantDead | S::ModifyingLetter | S::Other => {
            let joins = !matches!(joining(c), Joining::None | Joining::Transparent);
            if is_ignorable(c) && is_mark(c) {
                UNSEEN
            } else if joins {
                LETTER
            } else {
                OTHER
            }
        }
    };
    (kind, 0)
}

const VIRAMAS: Kinds = of(&[VIRAMA, VIRAMA_OR_SIGN, STACKER]);

fn grammar() -> [Rule; 5] {
    let some = |r: &mut Rule, kind: u8| {
        let one = r.one(of(&[kind]));
        r.many(one)
    };
    // What may come after a letter.
    let tail = |r: &mut Rule| {
        let signs = |r: &mut Rule| {
            let parts = [some(r, LETTER_SIGN[0]), some(r, LETTER_SIGN[1])];
            r.then(&parts)
        };
        let first = signs(r);
        let parts = [r.one(VIRAMAS | of(&[SAKOT])), r.one(of(&[LETTER]))];
        let under = or(r.then(&parts), r.one(of(&[BELOW])));
        let parts = [under, signs(r)];
        let more = r.then(&parts);
        let more = r.many(more);
        let letters = r.then(&[first, more]);
        let stacker = r.one(of(&[STACKER]));

        let parts = [MEDIAL[3], MEDIAL[0], MEDIAL[1], MEDIAL[2]].map(|kind| r.maybe(of(&[kind])));
        let medials = r.then(&parts);
        let parts = [VOWEL[3], VOWEL[0], VOWEL[1], VOWEL[2]].map(|kind| some(r, kind));
        let vowels = or(r.then(&parts), r.one(of(&[VIRAMA])));
        let parts =
            [VOWEL_SIGN[3], VOWEL_SIGN[0], VOWEL_SIGN[1], VOWEL_SIGN[2]].map(|kind| some(r, kind));
        let on_vowels = r.then(&parts);
        let parts = [r.maybe(of(&[VIRAMA_OR_SIGN])), on_vowels];
        let on_vowels = r.then(&parts);
        let parts = [r.one(of(&[SAKOT])), r.one(of(&[LETTER]))];
        let joined = r.then(&parts);
        let joined = r.many(joined);
        let middle = r.then(&[medials, vowels, on_vowels, joined]);
        let sakot = r.one(of(&[SAKOT]));
        let parts = [FINAL[0], FINAL[1], FINAL[2]].map(|kind| some(r, kind));
        let finals = r.then(&parts);
        let parts = [some(r, LAST_SIGN[0]), some(r, LAST_SIGN[1])];
        let last = or(r.then(&parts), r.maybe(of(&[LAST_SIGN[2]])));
        let end = r.then(&[finals, last]);
        let rest = r.then(&[middle, or(sakot, end)]);
        let alone = or(stacker, r.one(of(&[KILLER])));
        r.then(&[letters, or(alone, rest)])
    };
    let symbols = |r: &mut Rule| {
        let one = r.one(of(&[SYMBOL_SIGN]));
        let more = r.many(one);
        r.then(&[one, more])
    };
    let numbers = |r: &mut Rule| {
        let parts = [r.one(of(&[NUMBER_JOINER])), r.one(of(&[NUMBER]))];
        let one = r.then(&parts);
        let any = r.many(one);
        let parts = [any, r.maybe(of(&[NUMBER_JOINER]))];
        r.then(&parts)
    };
    let divided = |r: &mut Rule| r.maybe(of(&[DIVIDER]));
    [
        Rule::new(|r| {
            let parts = [
                r.maybe(of(&[REPHA, WITH_STACKER])),
                r.one(of(&[LETTER, PLACE])),
                tail(r),
                divided(r),
            ];
            r.then(&parts)
        }),
        Rule::new(|r| {
            let parts = [r.one(of(&[NUMBER])), numbers(r), divided(r)];
            r.then(&parts)
        }),
        Rule::new(|r| {
            let parts = [r.one(of(&[OTHER])), opt(or(tail(r), symbols(r))), divided(r)];
            r.then(&parts)
        }),
        // (A last sign by itself wants nothing to stand on.)
        Rule::new(|r| r.one(of(&[LAST_SIGN[2]]))),
        Rule::new(|r| {
            let own = or(tail(r), or(symbols(r), numbers(r)));
            let parts = [r.maybe(of(&[REPHA])), own, divided(r)];
            r.then(&parts)
        }),
    ]
}

/// What is drawn after the letter: `r` over the others stays before it.
const AFTER_LETTER: Kinds =
    of(&[14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 33, 34, 35]);
/// What is written after its letter and drawn before it.
const DRAWN_BEFORE: Kinds = of(&[24, 28]);

/// Finds the syllables, what is not seen aside.
fn find(buffer: &mut Buffer<'_>, fuel: &mut Fuel) -> Result<Vec<Option<usize>>, Error> {
    // (What divides counts for the grammar, but not before a mark.)
    let count = buffer.items.len();
    let mut seen = buffer.like();
    let mut places: Vec<usize> = Vec::new();
    for i in 0..count {
        let Some(&item) = buffer.items.get(i) else { break };
        if item.kind == UNSEEN {
            continue;
        }
        if item.kind == DIVIDER {
            let mut rest = buffer.items.iter().skip(i.saturating_add(1));
            fuel.spend(1)?;
            if rest.find(|item| item.kind != UNSEEN).is_some_and(|item| item.is_sign) {
                continue;
            }
        }
        crate::push(&mut seen.items, item)?;
        crate::push(&mut places, i)?;
    }
    let kinds = syllables(&mut seen, &grammar(), fuel)?;
    // (Those left out are of the syllable before them; before the first, of none.)
    let mut own = 0usize;
    let mut next = places.iter().zip(&seen.items).peekable();
    for (i, item) in (0usize..).zip(&mut buffer.items) {
        if let Some((_, known)) = next.next_if(|(at, _)| **at == i) {
            own = known.syllable;
        }
        item.syllable = own;
    }
    Ok(kinds)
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
    let kinds = find(&mut buffer, fuel)?;
    each(&mut buffer, &kinds, fuel, &mut |buffer, from, to, _, _| {
        let long = to.saturating_sub(from).min(3);
        let len = if kind(&buffer.items, from) == REPHA { 1 } else { long };
        mark(&mut buffer.items, from, from.saturating_add(len), RPHF);
        Ok(())
    })?;
    forms(&mut buffer, &kinds, fuel)?;
    let own = |mask: u16| mask | IN_SYLLABLE | STOPS_AT_JOINERS;
    let features = [
        (*b"locl", ALL | IN_SYLLABLE),
        (*b"ccmp", ALL | IN_SYLLABLE),
        (*b"nukt", ALL | IN_SYLLABLE),
        (*b"akhn", own(ALL)),
    ];
    buffer.stage(how, &features, fuel)?;
    // What has become an `r` over the others is one, and what has become a sign before its letter.
    for (tag, mask, becomes) in [(*b"rphf", RPHF, REPHA), (*b"pref", ALL, VOWEL[3])] {
        for item in &mut buffer.items {
            item.changed = false;
        }
        buffer.stage(how, &[(tag, own(mask))], fuel)?;
        let mut last = 0usize;
        for item in &mut buffer.items {
            if item.changed && item.syllable != last && item.mask & mask != 0 {
                last = item.syllable;
                item.kind = becomes;
            }
        }
    }
    let basic = [*b"rkrf", *b"abvf", *b"blwf", *b"half", *b"pstf", *b"vatu", *b"cjct"];
    buffer.stage(how, &basic.map(|tag| (tag, own(ALL))), fuel)?;
    let circle = (glyph('\u{25CC}'), LETTER, REPHA);
    add_circles(&mut buffer, (&kinds, BROKEN), circle, fuel)?;
    each(&mut buffer, &kinds, fuel, &mut |buffer, from, to, kind, fuel| {
        if kind.is_some_and(|kind| !matches!(kind, NUMBERS | ALONE))
            && let Some(items) = buffer.items.get_mut(from..to)
        {
            order(items, fuel)?;
        }
        Ok(())
    })?;
    let forms = [(*b"isol", ISOL), (*b"init", INIT), (*b"medi", MEDI), (*b"fina", FINA)];
    buffer.stage(how, &forms, fuel)?;
    let own = ALL | STOPS_AT_JOINERS;
    let when = |tag: [u8; 4], on: bool| (tag, if on { ALL } else { 0 });
    buffer.stage(
        how,
        &[
            (*b"abvs", own),
            (*b"blws", own),
            (*b"haln", own),
            (*b"pres", own),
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

/// Says of each syllable where in its word it is: alone, at its beginning, in it or at its end.
fn forms(buffer: &mut Buffer<'_>, kinds: &[Option<usize>], fuel: &mut Fuel) -> Result<(), Error> {
    let mut last: Option<(usize, usize, u16)> = None;
    each(buffer, kinds, fuel, &mut |buffer, from, to, kind, _| {
        if matches!(kind, None | Some(ALONE)) {
            last = None;
            return Ok(());
        }
        let joined = last.is_some();
        if let Some((a, b, form)) = last {
            let now = if form == FINA { MEDI } else { INIT };
            for item in buffer.items.iter_mut().take(b).skip(a) {
                item.mask = item.mask & !form | now;
            }
        }
        let form = if joined { FINA } else { ISOL };
        mark(&mut buffer.items, from, to, form);
        last = Some((from, to, form));
        Ok(())
    })
}

/// Puts a syllable in the order it is drawn.
fn order(items: &mut [Item], fuel: &mut Fuel) -> Result<(), Error> {
    let end = items.len();
    if kind(items, 0) == REPHA && end > 1 {
        // To the end, or before the first that is drawn after the letter.
        let stop = (1..end).find(|&i| has(AFTER_LETTER, kind(items, i)) || is(items, i, VIRAMAS));
        carry(items, 0, stop.unwrap_or(end).saturating_sub(1));
    }
    let mut to = 0usize;
    for i in 0..end {
        if is(items, i, VIRAMAS) {
            to = i.saturating_add(1);
        } else if has(DRAWN_BEFORE, kind(items, i))
            && to < i
            // (Of what came of one the first alone.)
            && items.get(i).is_some_and(|item| item.piece <= 1)
        {
            fuel.spend_usize(i.saturating_sub(to))?;
            carry(items, i, to);
        }
    }
    Ok(())
}
