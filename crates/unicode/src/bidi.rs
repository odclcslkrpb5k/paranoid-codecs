//! The bidirectional algorithm (UAX 9): how deep in directions within directions each character of a
//! paragraph is, which says the order they are shown in. The rules are named as it names them.
//!
//! Every pass goes along the text once; brackets are open at most 63 deep, as the standard has it.

#![expect(clippy::wildcard_enum_match_arm, reason = "each rule names the classes it is for")]

use crate::{Bidi, OutOfMemory, bidi_class, bracket};

/// The level of a character the algorithm takes no notice of (rule X9): it shows nothing.
pub const REMOVED: u8 = u8::MAX;
/// The deepest level a character may be put at by the text itself (BD2).
const MAX_DEPTH: u8 = 125;
/// The most brackets open at once (BD16).
const MAX_BRACKETS: usize = 63;

/// What a character costs [`Levels::new`] at most, in units of work of about a nanosecond, for a caller that counts them: measured,
/// on texts of every kind that could be slow, and held to it by this crate's meter test.
pub const LEVELS_WORK: u64 = 64;
/// The same of [`Levels::order`].
pub const ORDER_WORK: u64 = 32;

/// The levels of a paragraph: even ones go from left to right, odd ones from right to left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Levels {
    pub base: u8,
    /// Each character's; [`REMOVED`] for those that show nothing.
    pub of: Vec<u8>,
}

fn filled<T: Copy>(len: usize, value: T) -> Result<Vec<T>, OutOfMemory> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_e| OutOfMemory)?;
    out.resize(len, value);
    Ok(out)
}

fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), OutOfMemory> {
    v.try_reserve(1).map_err(|_e| OutOfMemory)?;
    v.push(item);
    Ok(())
}

fn is_isolate(class: Bidi) -> bool {
    matches!(class, Bidi::LRI | Bidi::RLI | Bidi::FSI)
}

/// A level's own direction.
fn side(level: u8) -> Bidi {
    if level.is_multiple_of(2) { Bidi::L } else { Bidi::R }
}

/// No strong direction of its own, nor a number (NI in the rules).
fn is_neutral(class: Bidi) -> bool {
    matches!(class, Bidi::B | Bidi::S | Bidi::WS | Bidi::ON | Bidi::PDI) || is_isolate(class)
}

/// A direction being in force (X1).
#[derive(Clone, Copy)]
struct Status {
    level: u8,
    /// What characters are made, whatever they are.
    forced: Option<Bidi>,
    isolate: bool,
}

/// A bracket and the one that closes it, by their places in a sequence; and whether letters the way of the level are
/// between them, and any the other way.
struct Pair {
    from: usize,
    to: Option<usize>,
    with: bool,
    against: bool,
}

/// What the rules are done to: the classes as they stand, and the levels.
struct Work<'t> {
    text: &'t [char],
    /// As Unicode has them, and as the rules have made them.
    own: Vec<Bidi>,
    class: Vec<Bidi>,
    level: Vec<u8>,
    /// The levels as the text itself says them, which stretches beside each other look at.
    said: Vec<u8>,
    /// For what begins an isolate, where it ends; and the other way about.
    pair: Vec<Option<usize>>,
}

impl Levels {
    /// The levels of one paragraph, whose own is `base`, or by the first letter with a direction.
    /// ([`LEVELS_WORK`] a character.)
    ///
    /// # Errors
    /// [`OutOfMemory`].
    pub fn new(text: &[char], base: Option<u8>) -> Result<Self, OutOfMemory> {
        let mut own = filled(text.len(), Bidi::L)?;
        for (slot, &c) in own.iter_mut().zip(text) {
            *slot = bidi_class(c);
        }
        let mut class = filled(text.len(), Bidi::L)?;
        for (slot, &own) in class.iter_mut().zip(&own) {
            *slot = own;
        }
        let mut work = Work {
            text,
            pair: filled(text.len(), None)?,
            level: filled(text.len(), 0)?,
            said: filled(text.len(), 0)?,
            own,
            class,
        };
        work.isolates()?;
        let base = base.map_or_else(|| work.first_side(0, text.len()), |base| base.min(1));
        work.explicit(base);
        for (slot, &level) in work.said.iter_mut().zip(&work.level) {
            *slot = level;
        }
        work.sequences(base)?;
        work.ends(base);
        Ok(Self { base, of: work.level })
    }

    /// The order characters are shown in, from left to right, those removed left out (L2). However deep
    /// the levels are, the text is gone along once ([`ORDER_WORK`] a character).
    ///
    /// # Errors
    /// [`OutOfMemory`].
    pub fn order(&self) -> Result<Vec<usize>, OutOfMemory> {
        let shown = || (0..self.of.len()).zip(&self.of).filter(|&(_, &l)| l != REMOVED);
        // Runs of one level, each with the one that is shown after it, as far as is known.
        let mut runs: Vec<Run> = Vec::new();
        let mut len = 0usize;
        for (i, &level) in shown() {
            len = len.saturating_add(1);
            match runs.last_mut() {
                Some(run) if run.level == level => run.last = i,
                _ => push(&mut runs, Run { level, first: i, last: i, next: None })?,
            }
        }
        // Stretches that lie together, each deeper than the one before it. (There are no more than levels.)
        let mut deep: Vec<Stretch> = Vec::new();
        for number in 0..runs.len() {
            let Some(level) = runs.get(number).map(|run| run.level) else { break };
            // Those deeper than this run are done: each goes into the one before it, down to its level.
            while let [.., before, last] = deep.as_slice()
                && last.level > level
                && before.level >= level
            {
                let joined = before.join(*last, &mut runs);
                deep.pop();
                if let Some(to) = deep.last_mut() {
                    *to = joined;
                }
            }
            let own = Stretch { level, first: number, last: number };
            match deep.last_mut() {
                Some(last) if last.level >= level => {
                    *last = Stretch { level, ..*last }.join(own, &mut runs);
                }
                _ => push(&mut deep, own)?,
            }
        }
        while let [.., before, last] = deep.as_slice() {
            let joined = before.join(*last, &mut runs);
            deep.pop();
            if let Some(to) = deep.last_mut() {
                *to = joined;
            }
        }
        let mut order = Vec::new();
        order.try_reserve_exact(len).map_err(|_e| OutOfMemory)?;
        let mut next = deep.first().map(|all| all.first);
        // (Each run is come to once.)
        for _ in 0..runs.len() {
            let Some(run) = next.and_then(|at| runs.get(at)) else { break };
            let own = (run.first..=run.last).filter(|&i| self.of.get(i) != Some(&REMOVED));
            if run.level.is_multiple_of(2) {
                order.extend(own);
            } else {
                order.extend(own.rev());
            }
            next = run.next;
        }
        Ok(order)
    }
}

/// Characters of one level that follow each other, those removed between them left out.
struct Run {
    level: u8,
    first: usize,
    last: usize,
    /// The run shown on its right.
    next: Option<usize>,
}

/// Runs that are shown side by side: the first and the last of them, from left to right, and the least of their levels.
#[derive(Clone, Copy)]
struct Stretch {
    level: u8,
    first: usize,
    last: usize,
}

impl Stretch {
    /// This one with what follows it in the text: on its right, or, where its level goes from right to left, on its left.
    fn join(self, after: Self, runs: &mut [Run]) -> Self {
        let (left, right) =
            if self.level.is_multiple_of(2) { (self, after) } else { (after, self) };
        if let Some(run) = runs.get_mut(left.last) {
            run.next = Some(right.first);
        }
        Self { level: self.level, first: left.first, last: right.last }
    }
}

impl Work<'_> {
    fn own(&self, i: usize) -> Bidi {
        self.own.get(i).copied().unwrap_or(Bidi::BN)
    }

    fn class(&self, i: usize) -> Bidi {
        self.class.get(i).copied().unwrap_or(Bidi::ON)
    }

    fn set(&mut self, i: usize, class: Bidi) {
        if let Some(slot) = self.class.get_mut(i) {
            *slot = class;
        }
    }

    fn level(&self, i: usize) -> u8 {
        self.level.get(i).copied().unwrap_or(REMOVED)
    }

    fn set_level(&mut self, i: usize, level: u8) {
        if let Some(slot) = self.level.get_mut(i) {
            *slot = level;
        }
    }

    /// Finds where each isolate ends (BD9).
    fn isolates(&mut self) -> Result<(), OutOfMemory> {
        let mut open = Vec::new();
        for i in 0..self.own.len() {
            let class = self.own(i);
            if is_isolate(class) {
                push(&mut open, i)?;
            } else if class == Bidi::PDI
                && let Some(from) = open.pop()
            {
                if let Some(slot) = self.pair.get_mut(from) {
                    *slot = Some(i);
                }
                if let Some(slot) = self.pair.get_mut(i) {
                    *slot = Some(from);
                }
            }
        }
        Ok(())
    }

    fn pair(&self, i: usize) -> Option<usize> {
        self.pair.get(i).copied().flatten()
    }

    /// The level of the first letter with a direction from one place to another, isolates passed over
    /// (P2, P3): so that of isolates in isolates each looks at its own text alone.
    fn first_side(&self, from: usize, to: usize) -> u8 {
        let mut i = from;
        while i < to {
            match self.own(i) {
                Bidi::L => return 0,
                Bidi::R | Bidi::AL => return 1,
                class if is_isolate(class) => match self.pair(i) {
                    Some(end) => i = end,
                    None => return 0,
                },
                _ => {}
            }
            i = i.saturating_add(1);
        }
        0
    }

    /// The levels the text says itself (X1 to X8).
    fn explicit(&mut self, base: u8) {
        let mut stack = [Status { level: base, forced: None, isolate: false }; 127];
        let mut depth = 0usize;
        let (mut lost_isolates, mut lost_embeddings, mut isolates) = (0usize, 0usize, 0usize);
        for i in 0..self.own.len() {
            let now = stack.get(depth).copied().unwrap_or(Status {
                level: base,
                forced: None,
                isolate: false,
            });
            let own = self.own(i);
            let next = |odd: bool| {
                let up = now.level.saturating_add(1);
                if (up % 2 == 1) == odd { up } else { up.saturating_add(1) }
            };
            match own {
                Bidi::RLE | Bidi::LRE | Bidi::RLO | Bidi::LRO => {
                    self.set_level(i, REMOVED);
                    let level = next(matches!(own, Bidi::RLE | Bidi::RLO));
                    let forced = match own {
                        Bidi::RLO => Some(Bidi::R),
                        Bidi::LRO => Some(Bidi::L),
                        _ => None,
                    };
                    if level <= MAX_DEPTH && lost_isolates == 0 && lost_embeddings == 0 {
                        depth = depth.saturating_add(1);
                        if let Some(slot) = stack.get_mut(depth) {
                            *slot = Status { level, forced, isolate: false };
                        }
                    } else if lost_isolates == 0 {
                        lost_embeddings = lost_embeddings.saturating_add(1);
                    }
                }
                Bidi::RLI | Bidi::LRI | Bidi::FSI => {
                    self.set_level(i, now.level);
                    if let Some(forced) = now.forced {
                        self.set(i, forced);
                    }
                    let end = self.pair(i).unwrap_or(self.own.len());
                    let odd = match own {
                        Bidi::RLI => true,
                        Bidi::FSI => self.first_side(i.saturating_add(1), end) == 1,
                        _ => false,
                    };
                    let level = next(odd);
                    if level <= MAX_DEPTH && lost_isolates == 0 && lost_embeddings == 0 {
                        isolates = isolates.saturating_add(1);
                        depth = depth.saturating_add(1);
                        if let Some(slot) = stack.get_mut(depth) {
                            *slot = Status { level, forced: None, isolate: true };
                        }
                    } else {
                        lost_isolates = lost_isolates.saturating_add(1);
                    }
                }
                Bidi::PDI => {
                    if lost_isolates > 0 {
                        lost_isolates = lost_isolates.saturating_sub(1);
                    } else if isolates > 0 {
                        lost_embeddings = 0;
                        while depth > 0 && stack.get(depth).is_some_and(|status| !status.isolate) {
                            depth = depth.saturating_sub(1);
                        }
                        depth = depth.saturating_sub(1);
                        isolates = isolates.saturating_sub(1);
                    }
                    let now = stack.get(depth).copied().unwrap_or(now);
                    self.set_level(i, now.level);
                    if let Some(forced) = now.forced {
                        self.set(i, forced);
                    }
                }
                Bidi::PDF => {
                    self.set_level(i, REMOVED);
                    if lost_isolates == 0 {
                        if lost_embeddings > 0 {
                            lost_embeddings = lost_embeddings.saturating_sub(1);
                        } else if !now.isolate && depth > 0 {
                            depth = depth.saturating_sub(1);
                        }
                    }
                }
                Bidi::BN => self.set_level(i, REMOVED),
                Bidi::B => self.set_level(i, base),
                _ => {
                    self.set_level(i, now.level);
                    if let Some(forced) = now.forced {
                        self.set(i, forced);
                    }
                }
            }
        }
    }

    /// Goes through each isolating run sequence (X10): runs of one level, joined where an isolate lies
    /// between them.
    fn sequences(&mut self, base: u8) -> Result<(), OutOfMemory> {
        // Every run, and the run each character begins. (One that ends an isolate always begins one, or
        // follows what began it.)
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut begins = filled(self.own.len(), usize::MAX)?;
        let mut last = REMOVED;
        for i in 0..self.own.len() {
            let level = self.level(i);
            if level == REMOVED {
                continue;
            }
            if level != last || runs.is_empty() {
                if let Some(slot) = begins.get_mut(i) {
                    *slot = runs.len();
                }
                push(&mut runs, (i, i))?;
                last = level;
            }
            if let Some(run) = runs.last_mut() {
                run.1 = i;
            }
        }
        let mut sequence: Vec<usize> = Vec::new();
        for first in 0..runs.len() {
            let Some(&(from, _)) = runs.get(first) else { break };
            if self.own(from) == Bidi::PDI && self.pair(from).is_some() {
                // It goes on from another run.
                continue;
            }
            sequence.clear();
            let mut run = first;
            while let Some(&(from, to)) = runs.get(run) {
                for i in from..=to {
                    if self.level(i) != REMOVED {
                        push(&mut sequence, i)?;
                    }
                }
                let end = self.pair(to).filter(|_| is_isolate(self.own(to)));
                run = end.and_then(|end| begins.get(end)).copied().unwrap_or(usize::MAX);
            }
            self.resolve(&sequence, base)?;
        }
        Ok(())
    }

    /// The level of the nearest character that is not removed, one way or the other; the paragraph's past
    /// its ends.
    fn beside(&self, i: usize, after: bool, base: u8) -> u8 {
        let known = |i: &usize| self.level(*i) != REMOVED;
        let found = if after {
            (i.saturating_add(1)..self.own.len()).find(known)
        } else {
            (0..i).rev().find(known)
        };
        found.and_then(|i| self.said.get(i).copied()).unwrap_or(base)
    }

    /// The rules for one sequence: weak ones (W1 to W7), brackets (N0), neutral ones (N1, N2), and the
    /// levels that come of them (I1, I2).
    fn resolve(&mut self, sequence: &[usize], base: u8) -> Result<(), OutOfMemory> {
        let (Some(&first), Some(&last)) = (sequence.first(), sequence.last()) else {
            return Ok(());
        };
        let level = self.level(first);
        let before = side(level.max(self.beside(first, false, base)));
        let open = is_isolate(self.own(last));
        let after = side(level.max(if open { base } else { self.beside(last, true, base) }));
        self.weak(sequence, before);
        self.brackets(sequence, level, before)?;
        self.neutral(sequence, level, before, after);
        for &i in sequence {
            let up = match (level % 2, self.class(i)) {
                (0, Bidi::R) | (1, Bidi::L | Bidi::EN | Bidi::AN) => 1,
                (0, Bidi::AN | Bidi::EN) => 2,
                _ => 0,
            };
            self.set_level(i, level.saturating_add(up));
        }
        Ok(())
    }

    fn weak(&mut self, sequence: &[usize], before: Bidi) {
        // W1 to W3, and what W2 and W7 look back for.
        let (mut last, mut strong) = (before, before);
        for &i in sequence {
            let mut class = self.class(i);
            if class == Bidi::NSM {
                let beside = is_isolate(last) || last == Bidi::PDI;
                class = if beside { Bidi::ON } else { last };
            }
            last = class;
            match class {
                Bidi::L | Bidi::R | Bidi::AL => strong = class,
                Bidi::EN if strong == Bidi::AL => class = Bidi::AN,
                _ => {}
            }
            // (W1 gives a mark the class its letter has before W2 and W3.)
            self.set(i, if class == Bidi::AL { Bidi::R } else { class });
        }
        // W4: one mark between two numbers of a kind. W5: signs beside European ones.
        let at = |this: &Self, k: usize| sequence.get(k).map(|&i| this.class(i));
        for (k, &i) in (0..sequence.len()).zip(sequence) {
            let class = self.class(i);
            if !matches!(class, Bidi::ES | Bidi::CS) {
                continue;
            }
            let back = k.checked_sub(1).and_then(|k| at(self, k));
            let next = at(self, k.saturating_add(1));
            let both = back.filter(|_| back == next);
            if both == Some(Bidi::EN) || (both == Some(Bidi::AN) && class == Bidi::CS) {
                self.set(i, both.unwrap_or(class));
            }
        }
        let mut k = 0usize;
        while k < sequence.len() {
            let from = k;
            while at(self, k) == Some(Bidi::ET) {
                k = k.saturating_add(1);
            }
            let back = from.checked_sub(1).and_then(|k| at(self, k));
            if k > from && (back == Some(Bidi::EN) || at(self, k) == Some(Bidi::EN)) {
                for &i in sequence.get(from..k).unwrap_or_default() {
                    self.set(i, Bidi::EN);
                }
            }
            k = k.saturating_add(1);
        }
        // W6 and W7.
        let mut strong = before;
        for &i in sequence {
            match self.class(i) {
                Bidi::ES | Bidi::ET | Bidi::CS => self.set(i, Bidi::ON),
                class @ (Bidi::L | Bidi::R) => strong = class,
                Bidi::EN if strong == Bidi::L => self.set(i, Bidi::L),
                _ => {}
            }
        }
    }

    /// What a class counts as when neutral ones look beside them: numbers are from right to left.
    fn strength(class: Bidi) -> Option<Bidi> {
        match class {
            Bidi::L => Some(Bidi::L),
            Bidi::R | Bidi::EN | Bidi::AN => Some(Bidi::R),
            _ => None,
        }
    }

    /// Pairs of brackets go with what is in them (N0).
    fn brackets(&mut self, sequence: &[usize], level: u8, before: Bidi) -> Result<(), OutOfMemory> {
        // Two brackets are the same where one is another's canonical equivalent.
        let same = |c: u32| match c {
            0x2329 => 0x3008,
            0x232A => 0x3009,
            c => c,
        };
        let own = side(level);
        // Those open: what closes each, and which of the pairs it is; and the pairs as they open.
        let mut open = [(0u32, 0usize); MAX_BRACKETS];
        let mut depth = 0usize;
        let mut pairs: Vec<Pair> = Vec::new();
        // The last letters so far that go the way of the level, and the other way.
        let (mut with, mut against) = (None, None);
        for (k, &i) in (0..sequence.len()).zip(sequence) {
            let class = self.class(i);
            match Self::strength(class) {
                Some(strong) if strong == own => with = Some(k),
                Some(_) => against = Some(k),
                None => {}
            }
            if class != Bidi::ON {
                continue;
            }
            let Some(&c) = self.text.get(i) else { continue };
            let Some((other, opens)) = bracket(c) else { continue };
            if opens {
                let Some(slot) = open.get_mut(depth) else { break };
                *slot = (same(other), pairs.len());
                depth = depth.saturating_add(1);
                push(&mut pairs, Pair { from: k, to: None, with: false, against: false })?;
            } else {
                let own = same(u32::from(c));
                let found = open.iter().take(depth).rposition(|slot| slot.0 == own);
                if let Some((at, slot)) = found.and_then(|at| Some((at, open.get(at)?))) {
                    if let Some(pair) = pairs.get_mut(slot.1) {
                        // (Pairs in it are set after it, so that what is in it is as it was.)
                        let from = Some(pair.from);
                        (pair.with, pair.against) = (with > from, against > from);
                        pair.to = Some(k);
                    }
                    depth = at;
                }
            }
        }
        let (mut last, mut seen) = (before, 0usize);
        for Pair { from, to, with, against } in pairs {
            let Some(to) = to else { continue };
            // The last strong one before the pair, brackets set since among them.
            for &i in sequence.get(seen..from).unwrap_or_default() {
                last = Self::strength(self.class(i)).unwrap_or(last);
            }
            seen = seen.max(from);
            let set = if with {
                own
            } else if against {
                if last == own { own } else { last }
            } else {
                continue;
            };
            for k in [from, to] {
                if let Some(&i) = sequence.get(k) {
                    self.set(i, set);
                }
                // Marks on a bracket go with it.
                for &i in sequence.get(k.saturating_add(1)..).unwrap_or_default() {
                    if self.own(i) != Bidi::NSM {
                        break;
                    }
                    self.set(i, set);
                }
            }
        }
        Ok(())
    }

    /// Neutral ones between two of a direction go with them, any others with the level (N1, N2).
    fn neutral(&mut self, sequence: &[usize], level: u8, before: Bidi, after: Bidi) {
        let at = |this: &Self, k: usize| sequence.get(k).map(|&i| this.class(i));
        let mut back = before;
        let mut k = 0usize;
        while k < sequence.len() {
            let from = k;
            while at(self, k).is_some_and(is_neutral) {
                k = k.saturating_add(1);
            }
            let next = at(self, k).map_or(after, |class| Self::strength(class).unwrap_or(after));
            if k > from {
                let set = if back == next { back } else { side(level) };
                for &i in sequence.get(from..k).unwrap_or_default() {
                    self.set(i, set);
                }
            }
            back = next;
            k = k.saturating_add(1);
        }
    }

    /// White space at the end, and what divides, has the paragraph's own level (L1).
    fn ends(&mut self, base: u8) {
        let mut end = true;
        for i in (0..self.own.len()).rev() {
            let own = self.own(i);
            match own {
                Bidi::B | Bidi::S => {
                    self.set_level(i, base);
                    end = true;
                }
                Bidi::WS if end => self.set_level(i, base),
                class if end && (is_isolate(class) || class == Bidi::PDI) => {
                    self.set_level(i, base);
                }
                _ if self.level(i) == REMOVED => {}
                _ => end = false,
            }
        }
    }
}
