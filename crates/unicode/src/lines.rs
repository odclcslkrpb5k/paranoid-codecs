//! Where a line may end (UAX 14). The rules are named as it names them, and tried in its order.
//!
//! One pass, which carries on what the rules look back for. Numbers are kept together by the expression of
//! the standard's 8.2, example 7, as its own test has it.

#![expect(clippy::wildcard_enum_match_arm, reason = "each rule names the classes it is for")]
#![expect(clippy::match_same_arms, reason = "one for each rule, in the order of the standard")]

use crate::{OutOfMemory, look, tables};

/// The line breaking class of a character, by its short name, those that depend on the surroundings
/// resolved as rule LB1 has it. Two are split for rules that ask for more than the class.
#[expect(clippy::upper_case_acronyms, reason = "the names that UAX 14 has for them")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Line {
    AL,
    B2,
    BA,
    BB,
    BK,
    CB,
    CL,
    CM,
    CP,
    CR,
    EB,
    EM,
    EX,
    GL,
    H2,
    H3,
    HL,
    HY,
    ID,
    /// `ID` for a picture that is yet to come (`LB30b`).
    IDFuture,
    IN,
    IS,
    JL,
    JT,
    JV,
    LF,
    NL,
    NS,
    NU,
    OP,
    /// `OP` that is as wide as an ideograph (LB30).
    OPWide,
    PO,
    PR,
    QU,
    RI,
    SP,
    SY,
    WJ,
    ZW,
    ZWJ,
}

/// Whether a line may end before a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Break {
    No,
    May,
    Must,
}

/// How far a number has come.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Number {
    None,
    /// In its digits, or signs between them.
    Digits,
    /// Behind the bracket that closes it.
    Closed,
}

/// What stands before a character, marks counted to what they are on.
#[expect(clippy::struct_excessive_bools, reason = "each is what one rule looks back for")]
struct Before {
    /// The last that is no space; `None` at the start of the text.
    class: Option<Line>,
    /// Whether spaces stand behind it.
    spaces: bool,
    /// Whether the very last character is a joiner (`LB8a`).
    joiner: bool,
    /// Whether it is a hyphen right behind a Hebrew letter (`LB21a`).
    hebrew_hyphen: bool,
    /// Whether it is the first of a pair that makes a flag (`LB30a`).
    half_flag: bool,
    number: Number,
    /// A bracket right behind the sign of a currency or the like, which stays there if a number is in it.
    bracket: Option<usize>,
}

/// For each character of a text, whether a line may end before it, as far as no language says otherwise.
/// Before the first none may; that the last line ends where the text does is not said. Words of scripts
/// that write no spaces between them (Thai, Khmer) are not told apart: no line ends in them.
///
/// # Errors
/// [`OutOfMemory`].
pub fn line_breaks(text: &[char]) -> Result<Vec<Break>, OutOfMemory> {
    let mut out: Vec<Break> = Vec::new();
    out.try_reserve_exact(text.len()).map_err(|_e| OutOfMemory)?;
    let mut before = Before {
        class: None,
        spaces: false,
        joiner: false,
        hebrew_hyphen: false,
        half_flag: false,
        number: Number::None,
        bracket: None,
    };
    for (i, &c) in (0..text.len()).zip(text) {
        let class = look(tables::LINES, c).unwrap_or(Line::AL);
        let joiner = class == Line::ZWJ;
        let first = before.class.is_none() && !before.spaces;
        if matches!(class, Line::CM | Line::ZWJ) && before.takes_marks() {
            // LB9: it is counted to what it is on.
            out.push(Break::No);
            before.joiner = joiner;
            continue;
        }
        // LB10
        let class = if matches!(class, Line::CM | Line::ZWJ) { Line::AL } else { class };
        let found = if first { Break::No } else { before.then(class) };
        if class == Line::NU
            && !before.spaces
            && let Some(slot) = before.bracket.and_then(|at| out.get_mut(at))
        {
            *slot = Break::No;
        }
        out.push(found);
        before.go_on(class, i);
        before.joiner = joiner;
    }
    Ok(out)
}

fn is_letter(class: Line) -> bool {
    matches!(class, Line::AL | Line::HL)
}

/// Before or behind a number: `$`, `%`.
fn is_sign(class: Line) -> bool {
    matches!(class, Line::PR | Line::PO)
}

fn is_ideograph(class: Line) -> bool {
    matches!(class, Line::ID | Line::IDFuture | Line::EB | Line::EM)
}

/// A syllable of Hangul, or a part of one.
fn is_hangul(class: Line) -> bool {
    matches!(class, Line::JL | Line::JV | Line::JT | Line::H2 | Line::H3)
}

impl Before {
    /// Whether a mark that follows is on the last character, and does not stand alone (LB9).
    fn takes_marks(&self) -> bool {
        !self.spaces
            && !matches!(
                self.class,
                None | Some(Line::BK | Line::CR | Line::LF | Line::NL | Line::ZW)
            )
    }

    /// What the rules say between what was before and a character.
    fn then(&self, now: Line) -> Break {
        use Line as L;
        // At the start of the text only spaces can be before: they are as after any letter.
        let last = self.class.unwrap_or(L::AL);
        if !self.spaces {
            match (last, now) {
                (L::CR, L::LF) => return Break::No,                       // LB5
                (L::BK | L::CR | L::LF | L::NL, _) => return Break::Must, // LB4, LB5
                _ => {}
            }
        }
        // LB6, LB7
        if matches!(now, L::BK | L::CR | L::LF | L::NL | L::SP | L::ZW) {
            return Break::No;
        }
        // LB8, LB8a
        if last == L::ZW {
            return Break::May;
        }
        if self.joiner {
            return Break::No;
        }
        // LB11 to LB12a
        let is_free = self.spaces || matches!(last, L::BA | L::HY);
        let is_held = !self.spaces && matches!(last, L::WJ | L::GL);
        if now == L::WJ || is_held || (now == L::GL && !is_free) {
            return Break::No;
        }
        // LB13
        if matches!(now, L::CL | L::CP | L::EX | L::IS | L::SY) {
            return Break::No;
        }
        // LB14 to LB17, which look past spaces
        match (last, now) {
            (L::OP | L::OPWide, _)
            | (L::QU, L::OP | L::OPWide)
            | (L::CL | L::CP, L::NS)
            | (L::B2, L::B2) => return Break::No,
            _ => {}
        }
        // LB18
        if self.spaces || !self.holds(last, now) { Break::May } else { Break::No }
    }

    /// Whether the rules from LB19 on keep two characters together.
    fn holds(&self, last: Line, now: Line) -> bool {
        use Line as L;
        // LB19, LB20
        if last == L::QU || now == L::QU {
            return true;
        }
        if last == L::CB || now == L::CB {
            return false;
        }
        // LB21 to LB22
        if matches!(now, L::BA | L::HY | L::NS | L::IN) || last == L::BB || self.hebrew_hyphen {
            return true;
        }
        let is_word = |class: Line| is_letter(class) || class == L::NU;
        match (last, now) {
            (L::SY, L::HL) => true, // LB21b
            // LB23, LB28, and LB25 between digits
            (last, now) if is_word(last) && is_word(now) => true,
            // LB23a
            (L::PR, now) if is_ideograph(now) => true,
            (last, L::PO) if is_ideograph(last) => true,
            // LB24
            (last, now) if is_sign(last) && is_letter(now) => true,
            (last, now) if is_letter(last) && is_sign(now) => true,
            // LB25
            (L::PR | L::PO | L::HY, L::NU) => true,
            (_, L::NU) if self.number == Number::Digits => true,
            (_, now) if self.number != Number::None && is_sign(now) => true,
            // LB26, LB27
            (L::JL, L::JL | L::JV | L::H2 | L::H3)
            | (L::JV | L::H2, L::JV | L::JT)
            | (L::JT | L::H3, L::JT) => true,
            (last, L::PO) if is_hangul(last) => true,
            (L::PR, now) if is_hangul(now) => true,
            (L::IS, now) if is_letter(now) => true, // LB29
            // LB30
            (last, L::OP) if is_word(last) => true,
            (L::CP, now) if is_word(now) => true,
            (L::RI, L::RI) => self.half_flag,     // LB30a
            (L::EB | L::IDFuture, L::EM) => true, // LB30b
            _ => false,                           // LB31
        }
    }

    /// Goes behind a character, the `at`th.
    fn go_on(&mut self, now: Line, at: usize) {
        use Line as L;
        if now == L::SP {
            // A line's end is no character that spaces follow.
            if matches!(self.class, Some(L::BK | L::CR | L::LF | L::NL)) {
                self.class = None;
            }
            self.spaces = true;
            self.number = Number::None;
            self.half_flag = false;
            self.bracket = None;
            return;
        }
        let beside = self.class.filter(|_| !self.spaces);
        self.hebrew_hyphen = beside == Some(L::HL) && matches!(now, L::HY | L::BA);
        self.half_flag = now == L::RI && !(beside == Some(L::RI) && self.half_flag);
        self.bracket =
            (matches!(now, L::OP | L::OPWide) && beside.is_some_and(is_sign)).then_some(at);
        self.number = match now {
            L::NU => Number::Digits,
            L::SY | L::IS if self.number == Number::Digits => Number::Digits,
            L::CL | L::CP if self.number == Number::Digits => Number::Closed,
            _ => Number::None,
        };
        self.class = Some(now);
        self.spaces = false;
    }
}
