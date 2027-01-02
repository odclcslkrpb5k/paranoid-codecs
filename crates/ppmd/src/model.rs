//! The model of `PPMd` variant H: which bytes have followed the last few, and how often.
//!
//! All of it is in one piece of memory of the size that the packer chose, as what is forgotten when that
//! is full depends on where everything stands. There are three things in it: at the beginning the text so far (as
//! much of it as is needed), then, in units of 12 bytes, contexts and lists of bytes that follow one.
//!
//! - A context: how many bytes follow (16 bits), the sum of their counts (16), where the list of them is (32), and
//!   the context that is one byte shorter (32). If only one follows, it is in the place of the sum and of the list.
//! - A byte that follows (6 bytes): itself, its count, and where to go from there: 0, or a place in the text if there
//!   is no context yet, or a context.
//!
//! Written after the LZMA SDK's `Ppmd7.c`, by Igor Pavlov after Dmitry Shkarin's program, both in the public domain.

/// Bytes of a unit, and of a context.
const UNIT: usize = 12;
/// Bytes of a byte that follows, with its count and its successor.
const STATE: usize = 6;
/// Where a context has the only byte that follows it, the place of its list, and the shorter context.
const ONLY: usize = 2;
const LIST: usize = 4;
const SHORTER: usize = 8;
/// A count that is larger makes all counts of its context be halved.
const MOST_FREQ: u32 = 124;
/// How many sizes of free pieces there are.
const SIZES: usize = 38;
/// The sizes of free pieces, in units: in steps of 1, 2, 3 and 4.
const UNITS: [u8; SIZES] = [
    1, 2, 3, 4, 6, 8, 10, 12, 15, 18, 21, 24, 28, 32, 36, 40, 44, 48, 52, 56, 60, 64, 68, 72, 76,
    80, 84, 88, 92, 96, 100, 104, 108, 112, 116, 120, 124, 128,
];
/// How often pieces are taken from the free text before small free ones are joined again.
const BETWEEN_JOINS: u32 = 255;
/// The longest order.
pub(crate) const MOST_ORDER: usize = 64;
/// Chances that the only byte follows are in parts of this.
pub(crate) const CERTAIN: u32 = 1 << 14;
/// What a chance moves by, as a shift.
pub(crate) const PERIOD: u32 = 7;
/// How much less than certain the only byte is at first, by what came before, divided by its count and one.
const FIRST_ESCAPES: [u16; 8] = [0x3CDD, 0x1F3F, 0x59BF, 0x48F3, 0x64A1, 0x5ABC, 0x6632, 0x6051];
/// The first count of "another byte" in a context that had one, by how likely that one was.
const ESCAPES: [u8; 16] = [25, 14, 9, 7, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2];

/// Units of work: to begin anew, for a context that is looked at on the way, and for a free piece when they are joined.
const RESTART_WORK: u64 = 16_000;
const CONTEXT_WORK: u64 = 8;
const JOIN_WORK: u64 = 12;

/// A byte that follows, its count, and where it leads.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct State {
    pub(crate) symbol: u8,
    pub(crate) freq: u8,
    next: u32,
}

/// How often there was another byte than those that longer contexts had ruled out.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Escape {
    pub(crate) sum: u16,
    shift: u8,
    count: u8,
}

impl Escape {
    /// After a byte that was found.
    pub(crate) fn update(&mut self) {
        if u32::from(self.shift) < PERIOD {
            self.count = self.count.wrapping_sub(1);
            if self.count == 0 {
                self.sum = self.sum.wrapping_mul(2);
                self.count = 3u8.wrapping_shl(self.shift.into());
                self.shift = self.shift.wrapping_add(1);
            }
        }
    }
}

/// A row and a column of [`Model::escapes`]; None where all bytes follow.
pub(crate) type EscapeAt = Option<(usize, usize)>;

pub(crate) struct Model {
    memory: Vec<u8>,
    most_order: usize,
    /// The end of the text, where the units begin, and the free part among them.
    text: usize,
    units: usize,
    low: usize,
    high: usize,
    /// The first free piece of each size; each has the next one at its beginning.
    free: [u32; SIZES],
    until_join: u32,
    /// The context that the next byte is looked up in, and the longest that there is.
    pub(crate) context: usize,
    longest: usize,
    /// The byte that was found last.
    pub(crate) found: usize,
    /// How much shorter than the longest order the context is.
    pub(crate) fall: usize,
    /// The first count of "another byte".
    pub(crate) first_escape: u32,
    /// Whether the last byte was likely, and how many of that kind in a row.
    pub(crate) was_likely: bool,
    pub(crate) run: i32,
    pub(crate) first_run: i32,
    /// 8 if the byte before was 0x40 or more.
    pub(crate) high_before: usize,
    pub(crate) escapes: [[Escape; 16]; 25],
    rows: [u8; 256],
    /// Chances of the only byte, by its count and by what came before.
    pub(crate) chances: [[u16; 64]; 128],
    pub(crate) work: u64,
}

/// The smallest free piece with so many units, by its place in [`UNITS`].
const fn size_of(units: usize) -> usize {
    match units {
        0..=4 => units.wrapping_sub(1),
        5..=12 => (units.wrapping_sub(5) / 2).wrapping_add(4),
        13..=24 => (units.wrapping_sub(13) / 3).wrapping_add(8),
        _ => (units.wrapping_sub(25) / 4).wrapping_add(12),
    }
}

/// How many units a free piece of a size has.
fn units_of(size: usize) -> usize {
    UNITS.get(size).copied().unwrap_or(1).into()
}

/// A place as it is kept in the memory.
fn place(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(0)
}

/// And back.
fn far(at: u32) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

impl Model {
    /// With memory that is all zero and has the packer's size (2 KB or more).
    pub(crate) fn new(memory: Vec<u8>, most_order: usize) -> Self {
        let mut rows = [0; 256];
        // 0, 1, 2, 3, then twice 4, three times 5, and so on.
        let (mut row, mut left) = (0u8, 1u8);
        for to in &mut rows {
            *to = row;
            left = left.wrapping_sub(1);
            if left == 0 {
                row = row.wrapping_add(1);
                left = row.saturating_sub(2).max(1);
            }
        }
        let mut model = Self {
            memory,
            most_order,
            text: 0,
            units: 0,
            low: 0,
            high: 0,
            free: [0; SIZES],
            until_join: 0,
            context: 0,
            longest: 0,
            found: 0,
            fall: 0,
            first_escape: 0,
            was_likely: false,
            run: 0,
            first_run: 0,
            high_before: 0,
            escapes: [[Escape::default(); 16]; 25],
            rows,
            chances: [[0; 64]; 128],
            work: 0,
        };
        model.restart();
        model
    }

    fn get<const N: usize>(&self, at: usize) -> [u8; N] {
        self.memory.get(at..).and_then(<[u8]>::first_chunk).copied().unwrap_or([0; N])
    }

    fn put<const N: usize>(&mut self, at: usize, what: [u8; N]) {
        if let Some(to) = self.memory.get_mut(at..).and_then(<[u8]>::first_chunk_mut) {
            *to = what;
        }
    }

    /// How many bytes follow a context.
    pub(crate) fn count(&self, context: usize) -> usize {
        u16::from_le_bytes(self.get(context)).into()
    }

    /// The sum of the counts, with that of "another byte".
    pub(crate) fn sum(&self, context: usize) -> u32 {
        u16::from_le_bytes(self.get(context.wrapping_add(ONLY))).into()
    }

    /// (16 bits are kept.)
    fn set_sum(&mut self, context: usize, sum: u32) {
        let [a, b, ..] = sum.to_le_bytes();
        self.put(context.wrapping_add(ONLY), [a, b]);
    }

    pub(crate) fn add_to_sum(&mut self, more: u32) {
        self.set_sum(self.context, self.sum(self.context).wrapping_add(more));
    }

    fn link(&self, at: usize) -> usize {
        far(u32::from_le_bytes(self.get(at)))
    }

    fn set_link(&mut self, at: usize, to: usize) {
        self.put(at, place(to).to_le_bytes());
    }

    /// The context that is one byte shorter; 0 if there is none.
    pub(crate) fn shorter(&self, context: usize) -> usize {
        self.link(context.wrapping_add(SHORTER))
    }

    /// Where the list of bytes that follow is: in the context itself if it is only one.
    pub(crate) fn list(&self, context: usize) -> usize {
        if self.count(context) == 1 {
            context.wrapping_add(ONLY)
        } else {
            self.link(context.wrapping_add(LIST))
        }
    }

    /// The same list, as bytes.
    pub(crate) fn states(&self, context: usize) -> &[[u8; STATE]] {
        let len = self.count(context).wrapping_mul(STATE);
        let all = self.memory.get(self.list(context)..).unwrap_or_default();
        all.get(..len).unwrap_or_default().as_chunks().0
    }

    pub(crate) fn state(&self, at: usize) -> State {
        let [symbol, freq, a, b, c, d] = self.get(at);
        State { symbol, freq, next: u32::from_le_bytes([a, b, c, d]) }
    }

    fn set_state(&mut self, at: usize, state: State) {
        let [a, b, c, d] = state.next.to_le_bytes();
        self.put(at, [state.symbol, state.freq, a, b, c, d]);
    }

    pub(crate) fn set_freq(&mut self, at: usize, freq: u8) {
        self.put(at.wrapping_add(1), [freq]);
    }

    /// Where a byte leads that stands at `at`.
    fn next(&self, at: usize) -> usize {
        self.link(at.wrapping_add(2))
    }

    fn set_next(&mut self, at: usize, to: usize) {
        self.set_link(at.wrapping_add(2), to);
    }

    /// Where a context has a byte. (It is there: a shorter context has every byte of a longer one.)
    fn find(&mut self, context: usize, symbol: u8) -> usize {
        let mut at = self.list(context);
        let mut looked = 0;
        for &[own, ..] in self.states(context) {
            if own == symbol {
                break;
            }
            at = at.wrapping_add(STATE);
            looked = u64::wrapping_add(looked, 1);
        }
        self.work = self.work.saturating_add(looked / 2);
        at
    }

    fn give_back(&mut self, at: usize, size: usize) {
        if let Some(first) = self.free.get_mut(size) {
            let next = std::mem::replace(first, place(at));
            self.put(at, next.to_le_bytes());
        }
    }

    fn take_free(&mut self, size: usize) -> Option<usize> {
        let at = far(self.free.get(size).copied().filter(|at| *at != 0)?);
        let next = u32::from_le_bytes(self.get(at));
        if let Some(first) = self.free.get_mut(size) {
            *first = next;
        }
        Some(at)
    }

    /// Gives `units` units back, as one piece or two.
    fn give_units(&mut self, at: usize, units: usize) {
        let mut size = size_of(units);
        if units_of(size) != units {
            size = size.wrapping_sub(1);
            let first = units_of(size);
            let rest = units.wrapping_sub(first);
            self.give_back(at.wrapping_add(first.wrapping_mul(UNIT)), rest.wrapping_sub(1));
        }
        self.give_back(at, size);
    }

    /// Cuts a piece down to a smaller size.
    fn split(&mut self, at: usize, old: usize, new: usize) {
        let keep = units_of(new);
        let rest = units_of(old).wrapping_sub(keep);
        self.give_units(at.wrapping_add(keep.wrapping_mul(UNIT)), rest);
    }

    /// Joins free pieces that stand side by side.
    ///
    /// A free piece has 0 (16 bits), its units (16), and the next one (32) at its beginning while this is done. All
    /// else that stands in units begins with 16 bits that are not 0.
    fn join(&mut self) {
        self.until_join = BETWEEN_JOINS;
        if self.low != self.high {
            self.put(self.low, [1, 0]);
        }
        let mut head = 0usize;
        for size in 0..SIZES {
            let mut at = self.free.get_mut(size).map_or(0, |first| far(std::mem::take(first)));
            while at != 0 {
                let next = self.link(at);
                self.set_piece(at, units_of(size));
                self.set_link(at.wrapping_add(4), head);
                head = at;
                at = next;
                self.work = self.work.saturating_add(JOIN_WORK);
            }
        }
        // Where the place of the next one is kept that is not yet known to be empty.
        let mut before = None;
        let mut at = head;
        while at != 0 {
            let mut units = self.piece(at);
            let next = self.link(at.wrapping_add(4));
            if units == 0 {
                match before {
                    None => head = next,
                    Some(before) => self.set_link(before, next),
                }
                at = next;
                continue;
            }
            before = Some(at.wrapping_add(4));
            loop {
                let behind = at.wrapping_add(units.wrapping_mul(UNIT));
                units = units.wrapping_add(self.piece(behind));
                if self.get(behind) != [0, 0]
                    || units > usize::from(u16::MAX)
                    || behind >= self.memory.len()
                {
                    break;
                }
                self.set_piece(at, units);
                self.set_piece(behind, 0);
            }
            at = next;
        }
        at = head;
        while at != 0 {
            let mut units = self.piece(at);
            let next = self.link(at.wrapping_add(4));
            if units != 0 {
                while units > 128 {
                    self.give_back(at, SIZES - 1);
                    units = units.wrapping_sub(128);
                    at = at.wrapping_add(128 * UNIT);
                }
                self.give_units(at, units);
            }
            at = next;
        }
    }

    fn piece(&self, at: usize) -> usize {
        u16::from_le_bytes(self.get(at.wrapping_add(2))).into()
    }

    fn set_piece(&mut self, at: usize, units: usize) {
        let [a, b, ..] = units.to_le_bytes();
        self.put(at, [0, 0, a, b]);
    }

    /// A piece of a size when there is none free of just that size, nor room between the ends.
    fn take_rare(&mut self, size: usize) -> Option<usize> {
        if self.until_join == 0 {
            self.join();
            if let Some(at) = self.take_free(size) {
                return Some(at);
            }
        }
        for larger in size.wrapping_add(1)..SIZES {
            if let Some(at) = self.take_free(larger) {
                self.split(at, larger, size);
                return Some(at);
            }
        }
        let bytes = units_of(size).wrapping_mul(UNIT);
        self.until_join = self.until_join.wrapping_sub(1);
        if self.units.saturating_sub(self.text) <= bytes {
            return None;
        }
        self.units = self.units.wrapping_sub(bytes);
        Some(self.units)
    }

    fn take(&mut self, size: usize) -> Option<usize> {
        if let Some(at) = self.take_free(size) {
            return Some(at);
        }
        let bytes = units_of(size).wrapping_mul(UNIT);
        if self.high.saturating_sub(self.low) >= bytes {
            let at = self.low;
            self.low = at.wrapping_add(bytes);
            return Some(at);
        }
        self.take_rare(size)
    }

    fn take_context(&mut self) -> Option<usize> {
        if self.high != self.low {
            self.high = self.high.wrapping_sub(UNIT);
            return Some(self.high);
        }
        self.take_free(0).or_else(|| self.take_rare(0))
    }

    fn copy(&mut self, from: usize, to: usize, units: usize) {
        for unit in 0..units {
            let skip = unit.wrapping_mul(UNIT);
            let own: [u8; UNIT] = self.get(from.wrapping_add(skip));
            self.put(to.wrapping_add(skip), own);
        }
    }

    /// Forgets everything.
    fn restart(&mut self) {
        self.work = self.work.saturating_add(RESTART_WORK);
        self.free = [0; SIZES];
        self.until_join = 0;
        self.text = 0;
        let size = self.memory.len();
        // Seven eighths are for units.
        self.units = size.wrapping_sub((size / 8 / UNIT).wrapping_mul(7 * UNIT));
        let list = self.units;
        self.low = list.wrapping_add(128 * UNIT);
        self.high = size.wrapping_sub(UNIT);
        self.fall = self.most_order;
        let run = i32::try_from(self.most_order.min(12)).unwrap_or(12);
        self.first_run = run.wrapping_neg().wrapping_sub(1);
        self.run = self.first_run;
        self.was_likely = false;
        let context = self.high;
        self.context = context;
        self.longest = context;
        self.found = list;
        self.put(context, 256u16.to_le_bytes());
        self.set_sum(context, 257);
        self.set_link(context.wrapping_add(LIST), list);
        self.set_link(context.wrapping_add(SHORTER), 0);
        let mut at = list;
        for symbol in 0..=u8::MAX {
            self.set_state(at, State { symbol, freq: 1, next: 0 });
            at = at.wrapping_add(STATE);
        }
        for (row, count) in self.chances.iter_mut().zip(2u16..=129) {
            for eight in row.as_chunks_mut::<8>().0 {
                for (to, less) in eight.iter_mut().zip(FIRST_ESCAPES) {
                    *to = (1u16 << 14).wrapping_sub(less.checked_div(count).unwrap_or(0));
                }
            }
        }
        for (row, at) in self.escapes.iter_mut().zip(0u16..25) {
            let sum = at.wrapping_mul(5).wrapping_add(10) << (PERIOD - 4);
            *row = [Escape { sum, shift: 3, count: 4 }; 16];
        }
    }

    /// Makes the contexts that the byte found last leads to, where there is only a place in the text yet. None if
    /// the memory is full.
    fn successors(&mut self) -> Option<usize> {
        let mut context = self.context;
        let found = self.state(self.found);
        let raw = far(found.next);
        let mut leading = [0usize; MOST_ORDER];
        let mut count = 0usize;
        if self.fall != 0 {
            leading = [self.found; MOST_ORDER];
            count = 1;
        }
        loop {
            let shorter = self.shorter(context);
            if shorter == 0 {
                break;
            }
            self.work = self.work.saturating_add(CONTEXT_WORK);
            context = shorter;
            let at = self.find(context, found.symbol);
            let next = self.next(at);
            if next != raw {
                if count == 0 {
                    return Some(next);
                }
                context = next;
                break;
            }
            if let Some(to) = leading.get_mut(count) {
                *to = at;
            }
            count = count.wrapping_add(1);
        }
        let [symbol] = self.get(raw);
        let same = self.find(context, symbol);
        let mut freq = self.state(same).freq;
        let others = self.count(context);
        if others != 1 {
            let own = u32::from(freq).wrapping_sub(1);
            let others = u32::try_from(others).unwrap_or(0);
            let rest = self.sum(context).wrapping_sub(others).wrapping_sub(own);
            let twice = own.wrapping_mul(2);
            let more = if twice <= rest {
                u32::from(own.wrapping_mul(5) > rest)
            } else {
                let all = twice.wrapping_add(rest).wrapping_sub(1);
                all.checked_div(rest.wrapping_mul(2)).unwrap_or(0).wrapping_add(1)
            };
            freq = u8::try_from(more.wrapping_add(1) & 0xFF).unwrap_or(1);
        }
        let only = State { symbol, freq, next: place(raw.wrapping_add(1)) };
        for &at in leading.get(..count).unwrap_or_default().iter().rev() {
            let new = self.take_context()?;
            self.put(new, 1u16.to_le_bytes());
            self.set_state(new.wrapping_add(ONLY), only);
            self.set_link(new.wrapping_add(SHORTER), context);
            self.set_next(at, new);
            context = new;
        }
        Some(context)
    }

    /// Goes on to the context that follows the byte that was found.
    pub(crate) fn go_on(&mut self) {
        let next = self.next(self.found);
        if self.fall == 0 && next > self.text {
            self.context = next;
            self.longest = next;
        } else {
            self.update();
        }
    }

    /// Learns the byte that was found, and goes on.
    pub(crate) fn update(&mut self) {
        if self.learn().is_none() {
            self.restart();
        }
    }

    /// The byte that was found becomes more likely in the shorter context too.
    fn learn_shorter(&mut self, found: State) {
        let shorter = self.shorter(self.context);
        if u32::from(found.freq) >= MOST_FREQ / 4 || shorter == 0 {
            return;
        }
        let first = self.list(shorter);
        let mut at = self.find(shorter, found.symbol);
        let mut own = self.state(at);
        if self.count(shorter) == 1 {
            if own.freq < 32 {
                self.set_freq(at, own.freq.wrapping_add(1));
            }
            return;
        }
        if at != first {
            let before = at.wrapping_sub(STATE);
            let other = self.state(before);
            if own.freq >= other.freq {
                self.set_state(before, own);
                self.set_state(at, other);
                at = before;
            }
        }
        if u32::from(own.freq) < MOST_FREQ - 9 {
            own.freq = own.freq.wrapping_add(2);
            self.set_freq(at, own.freq);
            self.set_sum(shorter, self.sum(shorter).wrapping_add(2));
        }
    }

    /// None if the memory is full.
    fn learn(&mut self) -> Option<()> {
        let found = self.state(self.found);
        self.learn_shorter(found);
        if self.fall == 0 {
            let next = self.successors()?;
            self.context = next;
            self.longest = next;
            self.set_next(self.found, next);
            return Some(());
        }
        self.put(self.text, [found.symbol]);
        self.text = self.text.wrapping_add(1);
        if self.text >= self.units {
            return None;
        }
        // Where new bytes in longer contexts will lead, and where to go on.
        let mut raw = self.text;
        let mut next = far(found.next);
        if next == 0 {
            self.set_next(self.found, raw);
            next = self.context;
        } else {
            if next <= raw {
                next = self.successors()?;
            }
            self.fall = self.fall.wrapping_sub(1);
            if self.fall == 0 {
                raw = next;
                if self.longest != self.context {
                    self.text = self.text.wrapping_sub(1);
                }
            }
        }
        let (old, mut at) = (self.context, self.longest);
        self.context = next;
        self.longest = next;
        if at == old {
            return Some(());
        }
        let count = u32::try_from(self.count(old)).unwrap_or(0);
        // (The count may have grown, and the sum with it.)
        let freq = u32::from(self.state(self.found).freq);
        let rest = self.sum(old).wrapping_sub(count).wrapping_sub(freq.wrapping_sub(1));
        let new =
            State { symbol: found.symbol, freq: self.state(self.found).freq, next: place(raw) };
        while at != old {
            self.add(at, new, count, rest)?;
            at = self.shorter(at);
        }
        Some(())
    }

    /// Adds a byte to a context that did not have it. `others` and `rest` are of the context that did.
    fn add(&mut self, context: usize, new: State, others: u32, rest: u32) -> Option<()> {
        self.work = self.work.saturating_add(CONTEXT_WORK);
        let own = self.count(context);
        let count = u32::try_from(own).unwrap_or(0);
        let mut sum;
        if own == 1 {
            let at = self.take(0)?;
            let mut first = self.state(context.wrapping_add(ONLY));
            self.set_link(context.wrapping_add(LIST), at);
            first.freq = if u32::from(first.freq) < MOST_FREQ / 4 - 1 {
                first.freq.wrapping_mul(2)
            } else {
                120
            };
            self.set_state(at, first);
            sum = u32::from(first.freq)
                .wrapping_add(self.first_escape)
                .wrapping_add(u32::from(others > 3));
        } else {
            let units = own / 2;
            if own.is_multiple_of(2) && size_of(units) != size_of(units.wrapping_add(1)) {
                let size = size_of(units);
                let to = self.take(size.wrapping_add(1))?;
                let from = self.list(context);
                self.copy(from, to, units);
                self.give_back(from, size);
                self.set_link(context.wrapping_add(LIST), to);
            }
            sum = self.sum(context);
            let few = count.wrapping_mul(4) <= others && sum <= count.wrapping_mul(8);
            let more = u32::from(count.wrapping_mul(2) < others);
            sum = sum.wrapping_add(more).wrapping_add(u32::from(few).wrapping_mul(2));
        }
        let own_part = sum.wrapping_add(6).wrapping_mul(2).wrapping_mul(new.freq.into());
        let all = rest.wrapping_add(sum);
        let reaches = |times: u32| u32::from(own_part >= all.wrapping_mul(times));
        let freq = if own_part < all.wrapping_mul(6) {
            sum = sum.wrapping_add(3);
            1u32.wrapping_add(u32::from(own_part > all)).wrapping_add(reaches(4))
        } else {
            let freq =
                4u32.wrapping_add(reaches(9)).wrapping_add(reaches(12)).wrapping_add(reaches(15));
            sum = sum.wrapping_add(freq);
            freq
        };
        let list = self.link(context.wrapping_add(LIST));
        let at = list.wrapping_add(own.wrapping_mul(STATE));
        self.set_state(at, State { freq: u8::try_from(freq).unwrap_or(1), ..new });
        self.put(context, u16::try_from(own.wrapping_add(1)).unwrap_or(0).to_le_bytes());
        self.set_sum(context, sum);
        Some(())
    }

    /// Changes places with the byte before.
    pub(crate) fn swap(&mut self, at: usize) -> usize {
        let before = at.wrapping_sub(STATE);
        let (own, other) = (self.state(at), self.state(before));
        self.set_state(before, own);
        self.set_state(at, other);
        before
    }

    /// Moves the byte at `at` to `to`, and those between by one place.
    fn move_up(&mut self, at: usize, to: usize) {
        let own = self.state(at);
        let mut place = at;
        while place > to {
            let before = place.wrapping_sub(STATE);
            self.set_state(place, self.state(before));
            place = before;
        }
        self.set_state(to, own);
    }

    /// Halves the counts of the context after one became too large, and puts the bytes in the order of their counts.
    pub(crate) fn halve(&mut self) {
        let context = self.context;
        let (list, count) = (self.list(context), self.count(context));
        self.work = self
            .work
            .saturating_add(u64::try_from(count).unwrap_or(0).saturating_mul(CONTEXT_WORK));
        self.move_up(self.found, list);
        let first = u32::from(self.state(list).freq);
        let mut escape = self.sum(context).wrapping_sub(first);
        // In the longest contexts bytes may be forgotten.
        let more = u32::from(self.fall != 0);
        let mut sum = first.wrapping_add(4).wrapping_add(more) / 2;
        self.set_freq(list, u8::try_from(sum).unwrap_or(u8::MAX));
        let mut at = list;
        let mut left = 1usize;
        for _ in 1..count {
            at = at.wrapping_add(STATE);
            let old = u32::from(self.state(at).freq);
            escape = escape.wrapping_sub(old);
            let freq = u8::try_from(old.wrapping_add(more) / 2).unwrap_or(u8::MAX);
            sum = sum.wrapping_add(freq.into());
            self.set_freq(at, freq);
            left = left.wrapping_add(usize::from(freq != 0));
            let mut to = at;
            while to > list && freq > self.state(to.wrapping_sub(STATE)).freq {
                to = to.wrapping_sub(STATE);
            }
            self.move_up(at, to);
        }
        if left != count {
            escape = escape.wrapping_add(u32::try_from(count.wrapping_sub(left)).unwrap_or(0));
            self.put(context, u16::try_from(left).unwrap_or(0).to_le_bytes());
            let old = size_of(count.div_ceil(2));
            if left == 1 {
                let mut only = self.state(list);
                loop {
                    escape /= 2;
                    only.freq = only.freq.div_ceil(2);
                    if escape <= 1 {
                        break;
                    }
                }
                self.found = context.wrapping_add(ONLY);
                self.set_state(self.found, only);
                self.give_back(list, old);
                return;
            }
            let units = left.div_ceil(2);
            let new = size_of(units);
            if old != new {
                if let Some(to) = self.take_free(new) {
                    self.copy(list, to, units);
                    self.set_link(context.wrapping_add(LIST), to);
                    self.give_back(list, old);
                } else {
                    self.split(list, old, new);
                }
            }
        }
        self.set_sum(context, sum.wrapping_add(escape.div_ceil(2)));
        self.found = self.list(context);
    }

    /// The count of "another byte" in the context, when `masked` bytes are ruled out, and where that is learned.
    pub(crate) fn escape(&mut self, masked: usize) -> (EscapeAt, u32) {
        let count = self.count(self.context);
        if count == 256 {
            return (None, 1);
        }
        let open = count.wrapping_sub(masked);
        let row = self.rows.get(open.wrapping_sub(1)).copied().unwrap_or(0).into();
        let shorter = self.count(self.shorter(self.context));
        let times = u32::try_from(count).unwrap_or(0).wrapping_mul(11);
        let column = usize::from(open < shorter.wrapping_sub(count))
            .wrapping_add(if self.sum(self.context) < times { 2 } else { 0 })
            .wrapping_add(if masked > open { 4 } else { 0 })
            .wrapping_add(self.high_before);
        let at = Some((row, column));
        let Some(own) = self.learned(at) else { return (None, 1) };
        let part = own.sum.wrapping_shr(own.shift.into());
        own.sum = own.sum.wrapping_sub(part);
        (at, u32::from(part).max(1))
    }

    /// What [`Model::escape`] said where it is.
    pub(crate) fn learned(&mut self, at: EscapeAt) -> Option<&mut Escape> {
        let (row, column) = at?;
        self.escapes.get_mut(row)?.get_mut(column)
    }

    /// The chance of the only byte of the context, by what came before.
    pub(crate) fn chance(&mut self) -> Option<&mut u16> {
        self.high_before = if self.state(self.found).symbol >= 0x40 { 8 } else { 0 };
        let only = self.state(self.context.wrapping_add(ONLY));
        let shorter = match self.count(self.shorter(self.context)) {
            0 | 1 => 0,
            2 => 2,
            3..=11 => 4,
            _ => 6,
        };
        let column = usize::from(self.was_likely)
            .wrapping_add(if self.run < 0 { 32 } else { 0 })
            .wrapping_add(shorter)
            .wrapping_add(if only.symbol >= 0x40 { 16 } else { 0 })
            .wrapping_add(self.high_before);
        self.chances.get_mut(usize::from(only.freq).wrapping_sub(1))?.get_mut(column)
    }

    /// The count of "another byte" that a context with one byte begins with when it gets a second, by the chance that
    /// the one had.
    pub(crate) fn remember_escape(&mut self, chance: u32) {
        let at = usize::try_from(chance >> 10).unwrap_or(0);
        self.first_escape = ESCAPES.get(at).copied().unwrap_or(2).into();
    }

    /// After a byte that had the count `freq` was found in a context with several.
    pub(crate) fn count_up(&mut self, at: usize, freq: u8) -> bool {
        self.found = at;
        self.add_to_sum(4);
        let freq = freq.wrapping_add(4);
        self.set_freq(at, freq);
        u32::from(freq) > MOST_FREQ
    }
}
