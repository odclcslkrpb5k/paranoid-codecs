//! When pictures are shown, which of them are held for others to be made of, and which a slice chooses from (§8.2.1, §8.2.4, §8.2.5).

use crate::Error;
use crate::header::{CHOICES, Change, Field, Keep, Keeping, Kind, Lines, Slice};
use crate::sets::{FRAMES, Order, Sequence};

/// A frame that is held for others, or one of its fields: bit 0 is for the upper one, bit 1 for the lower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    /// Our number for it; `None` for one that was left out.
    pub(crate) frame: Option<usize>,
    /// Its own number, which goes round.
    pub(crate) number: u32,
    /// Which fields are held as the last ones are, and which for long; and under which number.
    pub(crate) short: u8,
    pub(crate) long: u8,
    pub(crate) place: u32,
    /// When its fields are shown; and which it has.
    pub(crate) order: [i32; 2],
    has: u8,
}

/// Of two fields, or of one, the earlier.
fn earlier(order: [i32; 2], has: u8) -> i32 {
    match has & 3 {
        1 => order[0],
        2 => order[1],
        _ => order[0].min(order[1]),
    }
}

/// The picture that is to be made, as far as the choice of others goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Now {
    pub(crate) number: u32,
    /// After so many, numbers begin again.
    pub(crate) round: u32,
    pub(crate) lines: Lines,
    pub(crate) order: [i32; 2],
    /// When frames are shown that were left out is not known.
    is_told: bool,
}

/// A picture that others are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) frame: Option<usize>,
    pub(crate) lines: Lines,
    pub(crate) is_long: bool,
}

/// Those that a slice chooses from, by their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct List {
    /// (One more than there can be, for when it is changed.)
    all: [Option<Choice>; CHOICES + 1],
    count: usize,
}

impl List {
    const NONE: Self = Self { all: [None; CHOICES + 1], count: 0 };

    fn push(&mut self, own: Choice) {
        if let Some(to) = self.all.get_mut(self.count) {
            *to = Some(own);
            self.count = self.count.saturating_add(1);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Option<Choice>> {
        self.all.iter().take(self.count).copied()
    }

    /// Puts one at a place, and those that were there after it, but for the same one.
    fn insert(&mut self, at: usize, own: Option<Choice>) {
        let Some(rest) = self.all.get_mut(at..) else { return };
        let mut next = own;
        for to in rest {
            let before = std::mem::replace(to, next);
            if before == own {
                return;
            }
            next = before;
        }
    }
}

impl Now {
    /// A number as it is counted from here: those that are larger are of the round before.
    fn wrapped(&self, number: u32) -> i64 {
        let own = i64::from(number);
        if number > self.number { own.saturating_sub(self.round.into()) } else { own }
    }

    /// The lists of a slice, from what is held.
    pub(crate) fn lists(&self, held: &[Held], slice: &Slice) -> [List; 2] {
        let mut lists = [List::NONE; 2];
        match slice.kind.lists() {
            0 => return lists,
            1 => {
                let mut short = Sorted::of(held, |own| own.short, |own| self.wrapped(own.number));
                short.reverse();
                self.fill(&mut lists[0], &short);
            }
            _ => {
                let now = earlier(self.order, self.lines.mask());
                let is_field = self.lines != Lines::All;
                let is_known = |own: &Held| own.frame.is_some() || !self.is_told;
                let when = |own: &Held| earlier(own.order, own.has);
                // (A field can be made of the other one of its frame, that is shown at the same time.)
                let is_before = |own: &Held| when(own) < now || is_field && when(own) == now;
                let mask = |own: &Held| if is_known(own) { own.short } else { 0 };
                let mut before = Sorted::of(
                    held,
                    |own| if is_before(own) { mask(own) } else { 0 },
                    |own| when(own).into(),
                );
                before.reverse();
                let after = Sorted::of(
                    held,
                    |own| if is_before(own) { 0 } else { mask(own) },
                    |own| when(own).into(),
                );
                let mut first = before;
                first.append(&after);
                let mut second = after;
                second.append(&before);
                // (Those after are nearest first, and in the first list they come last in this same order.)
                let [one, two] = &mut lists;
                self.fill(one, &first);
                self.fill(two, &second);
            }
        }
        let long = Sorted::of(held, |own| own.long, |own| own.place.into());
        for list in lists.iter_mut().take(slice.kind.lists()) {
            self.fill_long(list, &long);
        }
        let [one, two] = &mut lists;
        if slice.kind == Kind::Two && two.count > 1 && one == two {
            two.all.swap(0, 1);
        }
        for ((list, count), changes) in lists.iter_mut().zip(slice.counts).zip(&slice.changes) {
            let count = usize::from(count);
            for to in list.all.iter_mut().skip(count) {
                *to = None;
            }
            list.count = count;
            self.change(held, list, changes.iter());
        }
        lists
    }

    fn fill(&self, list: &mut List, own: &Sorted<'_>) {
        self.add(list, own, |own| own.short, false);
    }

    fn fill_long(&self, list: &mut List, own: &Sorted<'_>) {
        self.add(list, own, |own| own.long, true);
    }

    /// Adds frames to a list; or their fields, by turns of this kind and the other, as long as there are both (§8.2.4.2.5).
    fn add(&self, list: &mut List, own: &Sorted<'_>, mask: impl Fn(&Held) -> u8, is_long: bool) {
        if self.lines == Lines::All {
            for own in own.iter().filter(|own| mask(own) == 3) {
                list.push(Choice { frame: own.frame, lines: Lines::All, is_long });
            }
            return;
        }
        let has = |own: &&Held, lines: Lines| mask(own) & lines.mask() != 0;
        let mut same = own.iter().filter(|own| has(own, self.lines));
        let mut other = own.iter().filter(|own| has(own, self.lines.other()));
        loop {
            let one = same.next();
            if let Some(own) = one {
                list.push(Choice { frame: own.frame, lines: self.lines, is_long });
            }
            let two = other.next();
            if let Some(own) = two {
                list.push(Choice { frame: own.frame, lines: self.lines.other(), is_long });
            }
            if one.is_none() && two.is_none() {
                return;
            }
        }
    }

    /// Changes a list as the slice says (§8.2.4.3).
    fn change(&self, held: &[Held], list: &mut List, changes: impl Iterator<Item = Change>) {
        let is_field = self.lines != Lines::All;
        let round = i64::from(self.round).saturating_mul(if is_field { 2 } else { 1 });
        let now = self.count();
        let mut count = now;
        for (at, change) in changes.enumerate() {
            let own = match change {
                Change::Before(by) => {
                    count = count.saturating_sub(by.into()).checked_rem_euclid(round).unwrap_or(0);
                    self.short(held, if count > now { count.saturating_sub(round) } else { count })
                }
                Change::After(by) => {
                    count = count.saturating_add(by.into()).checked_rem_euclid(round).unwrap_or(0);
                    self.short(held, if count > now { count.saturating_sub(round) } else { count })
                }
                Change::Long(number) => self.long(held, number),
            };
            // (What is not there leaves a hole: so it is known that something lacks.)
            let own = own.and_then(|(at, lines, is_long)| {
                Some(Choice { frame: held.get(at)?.frame, lines, is_long })
            });
            list.insert(at, own);
        }
        if let Some(last) = list.all.last_mut() {
            *last = None;
        }
    }

    /// The number of this picture as slices count.
    fn count(&self) -> i64 {
        let own = i64::from(self.number);
        if self.lines == Lines::All { own } else { own.saturating_mul(2).saturating_add(1) }
    }

    /// What a number of a picture means: which frame's, and which lines. (Of fields, those of the same kind as this have odd numbers.)
    fn lines_of(&self, number: i64) -> (i64, Lines) {
        match self.lines {
            Lines::All => (number, Lines::All),
            Lines::Upper | Lines::Lower if number & 1 == 1 => (number.div_euclid(2), self.lines),
            Lines::Upper | Lines::Lower => (number.div_euclid(2), self.lines.other()),
        }
    }

    /// The place of one that is held as the last ones are.
    fn short(&self, held: &[Held], number: i64) -> Option<(usize, Lines, bool)> {
        let (number, lines) = self.lines_of(number);
        let is_it = |own: &Held| {
            own.short & lines.mask() == lines.mask() && self.wrapped(own.number) == number
        };
        held.iter().position(is_it).map(|at| (at, lines, false))
    }

    /// And of one that is held for long.
    fn long(&self, held: &[Held], number: u32) -> Option<(usize, Lines, bool)> {
        let (number, lines) = self.lines_of(number.into());
        let is_it =
            |own: &Held| own.long & lines.mask() == lines.mask() && i64::from(own.place) == number;
        held.iter().position(is_it).map(|at| (at, lines, true))
    }
}

/// Some of those that are held, in order.
#[derive(Clone, Copy)]
struct Sorted<'a> {
    all: [Option<(i64, &'a Held)>; FRAMES + 1],
    count: usize,
}

impl<'a> Sorted<'a> {
    fn of(held: &'a [Held], mask: impl Fn(&Held) -> u8, by: impl Fn(&Held) -> i64) -> Self {
        let mut own = Self { all: [None; FRAMES + 1], count: 0 };
        for one in held.iter().filter(|own| mask(own) != 0).take(own.all.len()) {
            // Before the first that comes later: there are too few of them for a better way, and the library's may ask for memory.
            let mut next = Some((by(one), one));
            for to in own.all.iter_mut().take(own.count.saturating_add(1)) {
                if to.is_none_or(|own| next.is_some_and(|next| next.0 < own.0)) {
                    std::mem::swap(to, &mut next);
                }
            }
            own.count = own.count.saturating_add(1);
        }
        own
    }

    fn reverse(&mut self) {
        self.all.get_mut(..self.count).unwrap_or_default().reverse();
    }

    fn append(&mut self, others: &Self) {
        let rest = self.all.get_mut(self.count..).unwrap_or_default();
        for (to, own) in rest.iter_mut().zip(others.all.iter().take(others.count)) {
            *to = *own;
            self.count = self.count.saturating_add(1);
        }
    }

    fn iter(&self) -> impl Iterator<Item = &'a Held> {
        self.all.iter().take(self.count).flatten().map(|own| own.1)
    }
}

/// What is known of the pictures up to the next one.
#[derive(Clone, Debug, Default)]
pub(crate) struct Buffer {
    pub(crate) held: Vec<Held>,
    /// The number of the last picture that others are made of.
    used: Option<u32>,
    /// The number of the last picture, and what is added to it as numbers go round.
    last: (u32, i64),
    /// What was told of the order of the last one that others are made of: in rounds, and within one.
    told: (i64, u32),
    /// The largest number of one that is held for long, and one more.
    longs: u32,
    /// A field whose other one may come.
    open: Option<Open>,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    frame: usize,
    field: Field,
    order: [i32; 2],
}

/// What a picture is, by its first slice and those before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) now: Now,
    /// It is the other field of this frame.
    pub(crate) other: Option<usize>,
    /// Numbers were left out before it, though the sequence says that none are.
    pub(crate) has_gap: bool,
}

fn small(own: i64) -> i32 {
    i32::try_from(own).unwrap_or(if own < 0 { i32::MIN } else { i32::MAX })
}

impl Buffer {
    /// A picture begins.
    pub(crate) fn begin(&mut self, sequence: &Sequence, slice: &Slice) -> Result<Placed, Error> {
        let round = 1u32.wrapping_shl(sequence.number_bits);
        let is_told = matches!(sequence.order, Order::Told { .. });
        let open = self.open.take().filter(|own| slice.field(false).completes(own.field));
        let mut has_gap = false;
        if slice.begins && open.is_none() {
            (self.used, self.last, self.told) = (Some(0), (0, 0), (0, 0));
        } else if open.is_none() {
            let used = self.used.unwrap_or(slice.number);
            let next = used.wrapping_add(1) & round.wrapping_sub(1);
            if slice.number != used && slice.number != next {
                has_gap = !sequence.has_gaps;
                self.fill_gap(sequence, (next, slice.number, round))?;
            }
        }
        let own = self.when(sequence, slice, round);
        let mut order = own;
        if let Some(open) = open {
            match slice.lines {
                Lines::Upper => order[1] = open.order[1],
                Lines::Lower | Lines::All => order[0] = open.order[0],
            }
        }
        let now = Now { number: slice.number, round, lines: slice.lines, order, is_told };
        Ok(Placed { now, other: open.map(|own| own.frame), has_gap })
    }

    /// When both fields are shown, or this one (§8.2.1).
    fn when(&mut self, sequence: &Sequence, slice: &Slice, round: u32) -> [i32; 2] {
        let (told, [first, second]) = slice.order;
        let (first, second) = (i64::from(first), i64::from(second));
        let own = match &sequence.order {
            Order::Told { bits } => {
                let (rounds, last) = self.told;
                let long = 1i64.wrapping_shl(*bits);
                let half = long.wrapping_shr(1);
                let far = i64::from(told).saturating_sub(last.into());
                let rounds = if far <= half.saturating_neg() {
                    rounds.saturating_add(long)
                } else if far > half {
                    rounds.saturating_sub(long)
                } else {
                    rounds
                };
                if slice.is_used {
                    self.told = (rounds, told);
                }
                let own = rounds.saturating_add(told.into());
                let second = if slice.lines == Lines::All { second } else { 0 };
                [own, own.saturating_add(second)]
            }
            Order::Counted { steps, count, round: all, spare, lower, .. } => {
                let more = self.count(slice.number, round);
                let mut number =
                    if *count > 0 { more.saturating_add(slice.number.into()) } else { 0 };
                if !slice.is_used {
                    number = number.saturating_sub(1).max(0);
                }
                let mut own = 0i64;
                if let Some(number) = number.checked_sub(1).filter(|own| *own >= 0) {
                    let long = i64::from(*count).max(1);
                    let rounds = number.div_euclid(long);
                    own = rounds.saturating_mul((*all).into());
                    let some = usize::try_from(number.rem_euclid(long)).unwrap_or(0);
                    for step in steps.iter().take(some.saturating_add(1)) {
                        own = own.saturating_add((*step).into());
                    }
                }
                if !slice.is_used {
                    own = own.saturating_add((*spare).into());
                }
                let own = own.saturating_add(first);
                let after = own.saturating_add((*lower).into());
                [own, after.saturating_add(if slice.lines == Lines::All { second } else { 0 })]
            }
            Order::Same => {
                let own = self.count(slice.number, round).saturating_add(slice.number.into());
                let own = own.saturating_mul(2);
                [if slice.is_used || slice.begins { own } else { own.saturating_sub(1) }; 2]
            }
        };
        own.map(small)
    }

    /// What is added to numbers from here on, as they go round.
    fn count(&mut self, number: u32, round: u32) -> i64 {
        let (last, more) = self.last;
        let more = if last > number { more.saturating_add(round.into()) } else { more };
        self.last = (number, more);
        more
    }

    /// Frames were left out: from this number up to that one (§8.2.5.2).
    fn fill_gap(
        &mut self,
        sequence: &Sequence,
        (from, to, round): (u32, u32, u32),
    ) -> Result<(), Error> {
        let mask = round.wrapping_sub(1);
        // (No more than can be held are of any use.)
        let count = to.wrapping_sub(from) & mask;
        let some = count.min(16);
        let first = to.wrapping_sub(some);
        for at in 0..some {
            let number = first.wrapping_add(at) & mask;
            let made = Slice::left_out(number);
            let order = if matches!(sequence.order, Order::Told { .. }) {
                [0; 2]
            } else {
                self.when(sequence, &made, round)
            };
            self.slide(sequence, number, round);
            self.held.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.held.push(Held {
                frame: None,
                number,
                short: 3,
                long: 0,
                place: 0,
                order,
                has: 3,
            });
            self.used = Some(number);
        }
        Ok(())
    }

    /// The oldest is let go of, if there are as many as there can be (§8.2.5.3).
    fn slide(&mut self, sequence: &Sequence, number: u32, round: u32) {
        let now = Now { number, round, lines: Lines::All, order: [0; 2], is_told: false };
        while self.held.len() >= usize::from(sequence.frames).max(1) {
            let all = self.held.iter().enumerate();
            let oldest = all.min_by_key(|(_, own)| (own.short == 0, now.wrapped(own.number)));
            let Some(at) = oldest.map(|own| own.0) else { return };
            self.held.remove(at);
        }
    }

    /// The picture is there, which has this number of ours. Returns when it is shown, if all before it comes first: as if it was the
    /// first (§8.2.1, of `memory_management_control_operation` 5).
    pub(crate) fn end(
        &mut self,
        sequence: &Sequence,
        slice: &Slice,
        placed: &Placed,
        frame: usize,
    ) -> Result<Option<[i32; 2]>, Error> {
        let now = &placed.now;
        let mask = now.lines.mask();
        let is_first = placed.other.is_none();
        let mut order = now.order;
        let mut is_end = false;
        if slice.is_used {
            is_end = self.mark(sequence, slice, placed, frame)?;
            self.used = Some(slice.number);
        }
        if is_end {
            let least = earlier(order, mask);
            for own in &mut order {
                *own = own.saturating_sub(least);
            }
            self.used = Some(0);
            self.last = (0, 0);
            let upper = u32::try_from(order[0]).unwrap_or(0);
            self.told = (0, if now.lines == Lines::Lower { 0 } else { upper });
            for own in self.held.iter_mut().filter(|own| own.frame == Some(frame)) {
                (own.number, own.order) = (0, order);
            }
        }
        if is_first && now.lines != Lines::All {
            self.open = Some(Open { frame, field: slice.field(is_end), order });
        }
        Ok(is_end.then_some(order))
    }

    fn mark(
        &mut self,
        sequence: &Sequence,
        slice: &Slice,
        placed: &Placed,
        frame: usize,
    ) -> Result<bool, Error> {
        let now = &placed.now;
        let mask = now.lines.mask();
        let is_first = placed.other.is_none();
        let mut place = None;
        let mut is_end = false;
        match &slice.keeping {
            Keeping::Only { is_long } => {
                if is_first {
                    self.held.clear();
                    self.longs = u32::from(*is_long);
                }
                place = is_long.then_some(0);
            }
            Keeping::Last => {
                if !self.held.iter().any(|own| own.frame == Some(frame)) {
                    self.slide(sequence, now.number, now.round);
                }
            }
            own @ Keeping::Orders { .. } => {
                for own in own.orders() {
                    match own {
                        Keep::HoldThis(at) => {
                            self.free(at, Some(frame));
                            place = Some(at);
                        }
                        Keep::DropAll => {
                            self.held.clear();
                            (self.longs, is_end) = (0, true);
                        }
                        Keep::Drop(_) | Keep::DropLong(_) | Keep::Hold(..) | Keep::Most(_) => {
                            self.keep(now, own);
                        }
                    }
                }
            }
        }
        if let Some(own) = self.held.iter_mut().find(|own| own.frame == Some(frame)) {
            own.has |= mask;
            own.order = now.order;
            match place {
                Some(place) => (own.long, own.place) = (own.long | mask, place),
                None => own.short |= mask,
            }
        } else {
            // (More than there can be are of a film that is damaged.)
            self.slide(sequence, now.number, now.round);
            self.held.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.held.push(Held {
                frame: Some(frame),
                number: now.number,
                short: if place.is_some() { 0 } else { mask },
                long: if place.is_some() { mask } else { 0 },
                place: place.unwrap_or(0),
                order: now.order,
                has: mask,
            });
        }
        Ok(is_end)
    }

    /// Does what is ordered of those that are held (§8.2.5.4).
    fn keep(&mut self, now: &Now, order: Keep) {
        let before = |by: u32| now.count().saturating_sub(by.into());
        match order {
            Keep::Drop(by) => {
                if let Some((at, lines, _)) = now.short(&self.held, before(by))
                    && let Some(own) = self.held.get_mut(at)
                {
                    own.short &= !lines.mask();
                }
            }
            Keep::DropLong(number) => {
                if let Some((at, lines, _)) = now.long(&self.held, number)
                    && let Some(own) = self.held.get_mut(at)
                {
                    own.long &= !lines.mask();
                }
            }
            Keep::Hold(by, place) => {
                let Some((at, lines, _)) = now.short(&self.held, before(by)) else { return };
                let frame = self.held.get(at).map(|own| (own.number, own.frame));
                self.free(place, frame.and_then(|own| own.1));
                let is_it = |own: &&mut Held| Some((own.number, own.frame)) == frame;
                if let Some(own) = self.held.iter_mut().find(is_it) {
                    own.short &= !lines.mask();
                    own.long |= lines.mask();
                    own.place = place;
                }
            }
            Keep::Most(longs) => {
                self.longs = longs;
                for own in self.held.iter_mut().filter(|own| own.place >= longs) {
                    own.long = 0;
                }
            }
            Keep::DropAll | Keep::HoldThis(_) => {}
        }
        self.held.retain(|own| own.short | own.long != 0);
    }

    /// Lets go of what is held for long under this number, if it is not of this frame.
    fn free(&mut self, place: u32, frame: Option<usize>) {
        for own in &mut self.held {
            if own.long != 0 && own.place == place && (own.frame != frame || frame.is_none()) {
                own.long = 0;
            }
        }
        self.held.retain(|own| own.short | own.long != 0);
    }
}
