#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! What Unicode says of characters, as far as setting text needs it (docs/plan.md §4.1m).
//!
//! The order characters of both directions are shown in ([`Levels`]), where a line may end
//! ([`line_breaks`]), how letters join, marks, characters that are two others, and small and large letters
//! as one ([`fold`]). The tables are Unicode 15.0's, made by tools/unicode-tables.

mod bidi;
mod lines;
mod sort;
#[rustfmt::skip]
#[expect(clippy::unreadable_literal, reason = "characters, as they are always written")]
mod tables;

pub use bidi::{LEVELS_WORK, Levels, ORDER_WORK, REMOVED};
pub use lines::{Break, line_breaks};
pub use sort::sort;

/// There was no memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfMemory;

impl std::fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no memory")
    }
}

impl std::error::Error for OutOfMemory {}

/// The bidirectional class of a character, by its short name (UAX 9, 3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bidi {
    L,
    R,
    AL,
    EN,
    ES,
    ET,
    AN,
    CS,
    NSM,
    BN,
    B,
    S,
    WS,
    ON,
    LRE,
    LRO,
    RLE,
    RLO,
    PDF,
    LRI,
    RLI,
    FSI,
    PDI,
}

/// How a letter joins those beside it, in the order they are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joining {
    None,
    /// It joins nothing itself, but those beside it are as if joined.
    Causing,
    /// On both sides.
    Dual,
    Left,
    /// To the one before it alone.
    Right,
    /// As if it were not there: a mark.
    Transparent,
}

/// What a character is in a syllable of an Indic script or one like them (UAX 44, `Indic_Syllabic_Category`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syllabic {
    Avagraha,
    Bindu,
    BrahmiJoiningNumber,
    CantillationMark,
    Consonant,
    ConsonantDead,
    ConsonantFinal,
    ConsonantHeadLetter,
    ConsonantInitialPostfixed,
    ConsonantKiller,
    ConsonantMedial,
    ConsonantPlaceholder,
    ConsonantPrecedingRepha,
    ConsonantPrefixed,
    ConsonantSubjoined,
    ConsonantSucceedingRepha,
    ConsonantWithStacker,
    GeminationMark,
    InvisibleStacker,
    Joiner,
    ModifyingLetter,
    NonJoiner,
    Nukta,
    Number,
    NumberJoiner,
    Other,
    PureKiller,
    RegisterShifter,
    SyllableModifier,
    ToneLetter,
    ToneMark,
    Virama,
    Visarga,
    Vowel,
    VowelDependent,
    VowelIndependent,
}

/// On which side of its letter a sign stands (UAX 44, `Indic_Positional_Category`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Bottom,
    BottomAndLeft,
    BottomAndRight,
    Left,
    LeftAndRight,
    Nowhere,
    Overstruck,
    Right,
    Top,
    TopAndBottom,
    TopAndBottomAndLeft,
    TopAndBottomAndRight,
    TopAndLeft,
    TopAndLeftAndRight,
    TopAndRight,
    VisualOrderLeft,
}

/// The value of the run a character is in; the first run begins at 0.
fn look<T: Copy>(table: &[(u32, T)], c: char) -> Option<T> {
    let after = table.partition_point(|run| run.0 <= u32::from(c));
    table.get(after.checked_sub(1)?).map(|run| run.1)
}

#[must_use]
pub fn bidi_class(c: char) -> Bidi {
    look(tables::BIDI, c).unwrap_or(Bidi::L)
}

#[must_use]
pub fn joining(c: char) -> Joining {
    look(tables::JOINING, c).unwrap_or(Joining::None)
}

/// The canonical combining class: 0 for all but some marks, which are put in its order.
#[must_use]
pub fn combining_class(c: char) -> u8 {
    look(tables::COMBINING, c).unwrap_or(0)
}

/// Whether a character is a mark on the one before it.
#[must_use]
pub fn is_mark(c: char) -> bool {
    look(tables::MARKS, c).unwrap_or(false)
}

/// The script a character is of, as the tag fonts have for it: `latn`, `arab`. Those of any script are
/// `zyyy`, marks that go with their letter `zinh`.
#[must_use]
pub fn script(c: char) -> [u8; 4] {
    look(tables::SCRIPTS, c).unwrap_or(*b"zzzz")
}

/// Whether a character stands upright in a line from top to bottom (UAX 50), and does not lie on its side.
#[must_use]
pub fn is_upright(c: char) -> bool {
    look(tables::UPRIGHT, c).unwrap_or(false)
}

#[must_use]
pub fn syllabic(c: char) -> Syllabic {
    look(tables::SYLLABIC, c).unwrap_or(Syllabic::Other)
}

#[must_use]
pub fn side(c: char) -> Side {
    look(tables::SIDES, c).unwrap_or(Side::Nowhere)
}

/// Whether a character shows nothing by itself: a joiner, or what chooses a variant.
#[must_use]
pub fn is_ignorable(c: char) -> bool {
    look(tables::IGNORABLE, c).unwrap_or(false)
}

/// The character that looks as `c` does from right to left: `)` for `(`.
#[must_use]
pub fn mirrored(c: char) -> char {
    let found = tables::MIRRORED.binary_search_by_key(&u32::from(c), |pair| pair.0).ok();
    let other = found.and_then(|i| tables::MIRRORED.get(i)).and_then(|pair| char::from_u32(pair.1));
    other.unwrap_or(c)
}

/// The bracket a bracket is paired with, and whether `c` is the one that opens.
fn bracket(c: char) -> Option<(u32, bool)> {
    let i = tables::BRACKETS.binary_search_by_key(&u32::from(c), |pair| pair.0).ok()?;
    tables::BRACKETS.get(i).map(|pair| (pair.1, pair.2))
}

/// Hangul's syllables, which are worked out (Unicode, 3.12): the first of each part, and how many.
const S: u32 = 0xAC00;
const L: u32 = 0x1100;
const V: u32 = 0x1161;
const T: u32 = 0x11A7;
const VS: u32 = 21;
const TS: u32 = 28;

/// The two characters `c` is the same as, or the one; one step at a time.
#[must_use]
pub fn decompose(c: char) -> Option<(char, Option<char>)> {
    let code = u32::from(c);
    let whole = |v: u32| char::from_u32(v);
    if let Some(i) = code.checked_sub(S).filter(|&i| i < 19 * VS * TS) {
        let last = i % TS;
        if last > 0 {
            return Some((whole(code.wrapping_sub(last))?, whole(T.wrapping_add(last))));
        }
        let (first, middle) = (i / (VS * TS), i % (VS * TS) / TS);
        return Some((whole(L.wrapping_add(first))?, whole(V.wrapping_add(middle))));
    }
    let i = tables::DECOMPOSED.binary_search_by_key(&code, |row| row.0).ok()?;
    let &(_, first, last) = tables::DECOMPOSED.get(i)?;
    Some((whole(first)?, whole(last).filter(|&last| last != '\0')))
}

/// What a character is compared as where small and large letters are one (full case folding): itself, or up
/// to three others.
pub fn fold(c: char) -> impl Iterator<Item = char> {
    let found = tables::FOLDED.binary_search_by_key(&u32::from(c), |row| row.0).ok();
    let row = found.and_then(|i| tables::FOLDED.get(i)).map_or([u32::from(c), 0, 0], |row| row.1);
    // (That is no text's NUL: only the first place can be one.)
    row.into_iter()
        .enumerate()
        .filter(|&(i, v)| i == 0 || v != 0)
        .filter_map(|(_, v)| char::from_u32(v))
}

/// The one character that two are the same as.
#[must_use]
pub fn compose(first: char, last: char) -> Option<char> {
    let (a, b) = (u32::from(first), u32::from(last));
    let within = |v: u32, from: u32, len: u32| v.checked_sub(from).filter(|&i| i < len);
    if let (Some(l), Some(v)) = (within(a, L, 19), within(b, V, VS)) {
        let i = l.wrapping_mul(VS).wrapping_add(v).wrapping_mul(TS);
        return char::from_u32(S.wrapping_add(i));
    }
    if let (Some(s), Some(t)) = (within(a, S, 19 * VS * TS), within(b, T, TS))
        && s % TS == 0
        && t > 0
    {
        return char::from_u32(a.wrapping_add(t));
    }
    let i = tables::COMPOSED.binary_search_by_key(&(a, b), |row| (row.0, row.1)).ok()?;
    tables::COMPOSED.get(i).and_then(|row| char::from_u32(row.2))
}
