//! Finds the syllables of a script by its grammar: rules over kinds of characters, of which the one that goes
//! furthest wins, and of those that go as far the first.
//!
//! A rule is kept as its places, each a set of kinds, and which places may come after each (Glushkov's
//! automaton), so that a syllable is found in one pass over it, whatever it holds.

/// Places a rule may have.
const MOST: usize = 64;

/// Kinds, a bit for each.
pub(crate) type Kinds = u64;

/// A part of a rule: the places it may begin and end with, and whether it may be nothing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part {
    first: u64,
    last: u64,
    empty: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Rule {
    kinds: [Kinds; MOST],
    after: [u64; MOST],
    count: usize,
    whole: Part,
}

/// Nothing at all.
pub(crate) const NOTHING: Part = Part { first: 0, last: 0, empty: true };

impl Rule {
    /// A rule, by what makes it.
    pub(crate) fn new(make: impl FnOnce(&mut Self) -> Part) -> Self {
        let mut rule = Self { kinds: [0; MOST], after: [0; MOST], count: 0, whole: NOTHING };
        rule.whole = make(&mut rule);
        rule
    }

    /// One character of these kinds.
    pub(crate) fn one(&mut self, kinds: Kinds) -> Part {
        let bit = u32::try_from(self.count).ok().and_then(|n| 1u64.checked_shl(n)).unwrap_or(0);
        if let Some(slot) = self.kinds.get_mut(self.count) {
            *slot = kinds;
        }
        self.count = self.count.saturating_add(1);
        Part { first: bit, last: bit, empty: false }
    }

    /// One of these kinds, or none.
    pub(crate) fn maybe(&mut self, kinds: Kinds) -> Part {
        let part = self.one(kinds);
        opt(part)
    }

    /// One part after the other.
    pub(crate) fn then(&mut self, parts: &[Part]) -> Part {
        let mut whole = NOTHING;
        for part in parts {
            self.link(whole.last, part.first);
            whole = Part {
                first: if whole.empty { whole.first | part.first } else { whole.first },
                last: if part.empty { whole.last | part.last } else { part.last },
                empty: whole.empty && part.empty,
            };
        }
        whole
    }

    /// Any number of a part, or none.
    pub(crate) fn many(&mut self, part: Part) -> Part {
        self.link(part.last, part.first);
        opt(part)
    }

    fn link(&mut self, from: u64, to: u64) {
        for (n, after) in (0u32..).zip(&mut self.after) {
            if from.wrapping_shr(n) & 1 != 0 {
                *after |= to;
            }
        }
    }

    /// How many of the kinds from the beginning on are as the rule has them, at most; and how many it looked at.
    fn longest(&self, kinds: impl Iterator<Item = u8>) -> (usize, usize) {
        let mut may = self.whole.first;
        let (mut longest, mut looked) = (0usize, 0usize);
        for (len, kind) in (1usize..).zip(kinds) {
            looked = len;
            let (mut at, mut next) = (0u64, 0u64);
            let mut left = may;
            while left != 0 {
                let n = left.trailing_zeros();
                left &= left.wrapping_sub(1);
                let n = usize::try_from(n).unwrap_or(MOST);
                let fits = self
                    .kinds
                    .get(n)
                    .is_some_and(|kinds| kinds.checked_shr(kind.into()).unwrap_or(0) & 1 != 0);
                if fits {
                    at |= 1u64.wrapping_shl(u32::try_from(n).unwrap_or(0));
                    next |= self.after.get(n).copied().unwrap_or(0);
                }
            }
            if at == 0 {
                break;
            }
            if at & self.whole.last != 0 {
                longest = len;
            }
            may = next;
        }
        (longest, looked)
    }
}

/// A part, or nothing.
pub(crate) fn opt(part: Part) -> Part {
    Part { empty: true, ..part }
}

/// One of two parts.
pub(crate) fn or(a: Part, b: Part) -> Part {
    Part { first: a.first | b.first, last: a.last | b.last, empty: a.empty || b.empty }
}

/// The first syllable of these: its length, one at least; the number of its rule, or none for a single
/// character that is of no rule; and how many kinds were looked at for that, by all rules, which may be far
/// more than are in it.
pub(crate) fn first(
    rules: &[Rule],
    kinds: &(impl Iterator<Item = u8> + Clone),
) -> (usize, Option<usize>, usize) {
    let (mut best, mut kind, mut all) = (0usize, None, 0usize);
    for (i, rule) in (0usize..).zip(rules) {
        let (len, looked) = rule.longest(kinds.clone());
        all = all.saturating_add(looked);
        if len > best {
            (best, kind) = (len, Some(i));
        }
    }
    (best.max(1), kind, all)
}
