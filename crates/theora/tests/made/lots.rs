//! Films made by lot: heads that say anything they can, and frames with all kinds of blocks, vectors and numbers.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

/// Numbers by chance, always the same.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u32) -> Self {
        Self((u64::from(seed) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    pub(crate) fn below(&mut self, most: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from(self.0 >> 33).unwrap() % most
    }

    /// Once in so many times.
    fn once(&mut self, of: u32) -> bool {
        self.below(of) == 0
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[usize::try_from(self.below(u32::try_from(of.len()).unwrap())).unwrap()]
    }

    fn mixed<T>(&mut self, own: &mut [T]) {
        for at in (1..own.len()).rev() {
            let other = self.below(u32::try_from(at).unwrap() + 1);
            own.swap(at, usize::try_from(other).unwrap());
        }
    }
}

/// What is written, bit by bit.
#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    count: usize,
}

impl Writer {
    fn put(&mut self, own: u32, count: u32) {
        for at in (0..count).rev() {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= u8::from(own >> at & 1 == 1) << (7 - self.count % 8);
            self.count += 1;
        }
    }

    fn flag(&mut self, own: bool) {
        self.put(own.into(), 1);
    }

    /// Flags by how many are alike: by the least of each length, and how many bits say how much longer it is.
    fn runs(&mut self, own: &[bool], codes: &[(u32, u32)]) {
        let mut rest = own;
        let mut is_told = true;
        while let Some(first) = rest.first() {
            let long = rest.iter().take_while(|own| *own == first).count();
            if is_told {
                self.flag(*first);
            }
            is_told = false;
            let last = codes.len() - 1;
            let count = u32::try_from(long).unwrap();
            let at = codes.iter().rposition(|own| own.0 <= count).unwrap();
            for _ in 0..at {
                self.flag(true);
            }
            if at < last {
                self.flag(false);
            }
            self.put(count - codes[at].0, codes[at].1);
            rest = &rest[long..];
        }
    }
}

/// See `LONG` and `SHORT` of the decoder, which are as tables 7.7 and 7.11 of the specification.
const LONG: [(u32, u32); 7] = [(1, 0), (2, 1), (4, 1), (6, 2), (10, 3), (18, 4), (34, 12)];
const SHORT: [(u32, u32); 6] = [(1, 1), (3, 1), (5, 1), (7, 2), (11, 2), (15, 4)];

/// How a film is made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kind {
    /// Its frames in units of 16 by 16.
    pub(crate) squares: (u32, u32),
    /// 0, 2 or 3: colours at half the columns and rows, half the columns, or all.
    pub(crate) colours: u32,
    /// Of so many numbers of a block one is the last; if 0, all blocks have all of theirs, each with a code of its own.
    pub(crate) many: u32,
}

/// A code of a book: its bits, and how many.
type Code = (u32, u32);

pub(crate) struct Maker {
    lot: Lot,
    kind: Kind,
    books: Vec<[Code; 32]>,
}

/// A block, where it is told: its plane, and the square of 16 by 16 it is of.
#[derive(Clone, Copy)]
struct Block {
    plane: u32,
    square: (u32, u32),
    /// Which of the four of its square, from the lowest left on in rows.
    part: usize,
}

/// Columns and rows of the blocks of a square of 4 by 4, as they are told.
#[rustfmt::skip]
const CURVE: [(u32, u32); 16] = [
    (0, 0), (1, 0), (1, 1), (0, 1), (0, 2), (0, 3), (1, 3), (1, 2),
    (2, 2), (2, 3), (3, 3), (3, 2), (3, 1), (2, 1), (2, 0), (3, 0),
];

/// See `KINDS` of the decoder: table 7.19.
const KINDS: [[u32; 8]; 6] = [
    [3, 4, 2, 0, 1, 5, 6, 7],
    [3, 4, 0, 2, 1, 5, 6, 7],
    [3, 2, 4, 0, 1, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 3, 4, 2, 1, 5, 6, 7],
    [0, 5, 3, 4, 2, 1, 6, 7],
];

impl Maker {
    /// A film's maker, and the three packets of its head.
    pub(crate) fn new(seed: u32, kind: Kind) -> (Self, Vec<Vec<u8>>) {
        let mut own = Self { lot: Lot::new(seed), kind, books: Vec::new() };
        let packets = vec![own.first(), b"\x81theora\0\0\0\0\0\0\0\0".to_vec(), own.third()];
        (own, packets)
    }

    fn first(&mut self) -> Vec<u8> {
        let mut to = Writer::default();
        let (wide, high) = self.kind.squares;
        // (Offsets are even, as others are not shown to the sample by all.)
        let (left, under) = (self.lot.below(4) * 2, self.lot.below(4) * 2);
        let less = [self.lot.below(4), self.lot.below(4)];
        for (own, count) in [(3, 8), (2, 8), (1, 8), (wide, 16), (high, 16)] {
            to.put(own, count);
        }
        for (own, count) in [
            (wide * 16 - left - less[0], 24),
            (high * 16 - under - less[1], 24),
            (left, 8),
            (under, 8),
            (25, 32),
            (1, 32),
            (1, 24),
            (1, 24),
            (0, 8),
            (0, 24),
            (0, 6),
            (6, 5),
            (self.kind.colours, 2),
            (0, 3),
        ] {
            to.put(own, count);
        }
        [&b"\x80theora"[..], &to.bytes].concat()
    }

    fn third(&mut self) -> Vec<u8> {
        /// How many bits number a table: there are 5.
        const WHICH: u32 = 3;
        let mut to = Writer::default();
        let lot = &mut self.lot;
        let long = lot.below(8);
        to.put(long, 3);
        for _ in 0..64 {
            to.put(lot.below(1 << long), long);
        }
        for _ in 0..2 {
            // (No coarser: where products pass 16 bits `FFmpeg` is not as the specification, 7.9.4, and `libtheora`.)
            let long = 1 + lot.below(6);
            to.put(long - 1, 4);
            for _ in 0..64 {
                to.put(lot.below(1 << long), long);
            }
        }
        to.put(4, 9);
        for _ in 0..5 {
            let most = lot.one(&[8, 40, 100]);
            for _ in 0..64 {
                to.put(lot.below(most), 8);
            }
        }
        for kind in 0..6 {
            if kind > 0 {
                let is_new = lot.once(2);
                to.flag(is_new);
                if !is_new {
                    if kind >= 3 {
                        to.put(lot.below(2), 1);
                    }
                    continue;
                }
            }
            let mut from = 0;
            to.put(lot.below(5), WHICH);
            while from < 63 {
                let left = 62 - from;
                let mut more = if lot.once(3) { left } else { lot.below(left + 1) };
                // (`FFmpeg` 8.0 reads a bit too much for the next where 63 less what is behind it is a power of two: neither the
                // specification, 6.4.2, nor `libtheora` does.)
                while more < left && (left - more).is_power_of_two() {
                    more += 1;
                }
                to.put(more, 32 - left.leading_zeros());
                to.put(lot.below(5), WHICH);
                from += more + 1;
            }
        }
        for _ in 0..80 {
            // A tree: ends are parted, until there is one for each of 32.
            let mut ends: Vec<Code> = vec![(0, 0)];
            while ends.len() < 32 {
                let at = usize::try_from(lot.below(u32::try_from(ends.len()).unwrap())).unwrap();
                // (Some as deep as can be.)
                let at = if lot.once(2) { ends.len() - 1 } else { at };
                if ends[at].1 < 32 {
                    let (own, long) = ends.remove(at);
                    ends.push((own << 1, long + 1));
                    ends.push((own << 1 | 1, long + 1));
                }
            }
            ends.sort_by_key(|own| own.0 << (32 - own.1));
            let mut whats: Vec<u32> = (0..32).collect();
            lot.mixed(&mut whats);
            let mut book = [(0, 0); 32];
            let mut last = 0;
            for (end, what) in ends.iter().zip(whats) {
                // From the last branch down to this end.
                let from = if last == 0 { 0 } else { (end.0 << (32 - end.1)).trailing_zeros() };
                let from = if last == 0 { 0 } else { 32 - from };
                to.put(0, end.1 - from);
                to.flag(true);
                to.put(what, 5);
                book[usize::try_from(what).unwrap()] = *end;
                last = end.1;
            }
            self.books.push(book);
        }
        [&b"\x82theora"[..], &to.bytes].concat()
    }

    /// All blocks as they are told, by squares of 4 by 4.
    fn blocks(&self) -> Vec<Vec<Block>> {
        let mut all = Vec::new();
        for plane in 0..3 {
            let across = if plane > 0 && self.kind.colours < 3 { 1 } else { 2 };
            let down = if plane > 0 && self.kind.colours == 0 { 1 } else { 2 };
            let (wide, high) = (self.kind.squares.0 * across, self.kind.squares.1 * down);
            for row in (0..high).step_by(4) {
                for column in (0..wide).step_by(4) {
                    let place = CURVE.map(|own| (column + own.0, row + own.1));
                    let there = place.iter().filter(|own| own.0 < wide && own.1 < high);
                    let block = |(x, y): &(u32, u32)| Block {
                        plane,
                        square: (x / across, y / down),
                        part: usize::try_from(y % down * 2 + x % across).unwrap(),
                    };
                    all.push(there.map(block).collect());
                }
            }
        }
        all
    }

    pub(crate) fn frame(&mut self, is_key: bool) -> Vec<u8> {
        let mut to = Writer::default();
        to.flag(false);
        to.flag(!is_key);
        let degrees = 1 + self.lot.below(3);
        for at in 0..degrees {
            to.put(self.lot.below(64), 6);
            if at < 2 {
                to.flag(at + 1 < degrees);
            }
        }
        let groups = self.blocks();
        let told: Vec<Block> = if is_key {
            to.put(0, 3);
            groups.into_iter().flatten().collect()
        } else {
            self.moved(&mut to, &groups)
        };
        // Which degree each has.
        let mut kinds: Vec<u32> = told.iter().map(|_| self.lot.below(degrees)).collect();
        for at in 0..degrees - 1 {
            let more: Vec<bool> = kinds.iter().map(|own| *own > at).collect();
            to.runs(&more, &LONG);
            kinds.retain(|own| *own > at);
        }
        self.numbers(&mut to, &told);
        to.bytes
    }

    /// Of a frame that is made of others: which blocks are told, and how squares are made. Returns those blocks.
    fn moved(&mut self, to: &mut Writer, groups: &[Vec<Block>]) -> Vec<Block> {
        let share = self.lot.one(&[2, 4, 9]);
        // (2 for those of which some are told.)
        let kinds: Vec<u32> = groups.iter().map(|_| self.lot.below(share).min(2)).collect();
        to.runs(&kinds.iter().map(|own| *own == 2).collect::<Vec<_>>(), &LONG);
        let whole = kinds.iter().filter(|own| **own < 2).map(|own| *own == 1);
        to.runs(&whole.collect::<Vec<_>>(), &LONG);
        let (mut flags, mut told) = (Vec::new(), Vec::new());
        for (group, kind) in groups.iter().zip(&kinds) {
            let mut own = false;
            for block in group {
                // (No run may be longer than 30.)
                let is_long = flags.iter().rev().take_while(|flag| **flag == own).count() >= 30;
                own ^= self.lot.once(3) || is_long;
                if *kind == 2 {
                    flags.push(own);
                }
                if *kind == 1 || (*kind == 2 && own) {
                    told.push(*block);
                }
            }
        }
        to.runs(&flags, &SHORT);
        self.squares(to, &told);
        told
    }

    fn squares(&mut self, to: &mut Writer, told: &[Block]) {
        // Which of the four of each square are told, by squares as they are told.
        let (wide, high) = self.kind.squares;
        let mut squares = Vec::new();
        for row in (0..high).step_by(2) {
            for column in (0..wide).step_by(2) {
                for (x, y) in [(0, 0), (0, 1), (1, 1), (1, 0)] {
                    let own = (column + x, row + y);
                    let mut four = [false; 4];
                    for block in told.iter().filter(|block| block.plane == 0 && block.square == own)
                    {
                        four[block.part] = true;
                    }
                    if four.contains(&true) {
                        squares.push((four, self.lot.below(8)));
                    }
                }
            }
        }
        let which = self.lot.below(8);
        to.put(which, 3);
        let mut kinds = [0, 1, 2, 3, 4, 5, 6, 7];
        if which == 0 {
            self.lot.mixed(&mut kinds);
            for kind in 0..8 {
                let at = kinds.iter().position(|own| *own == kind).unwrap();
                to.put(u32::try_from(at).unwrap(), 3);
            }
        } else if which < 7 {
            kinds = KINDS[usize::try_from(which).unwrap() - 1];
        }
        for (_, kind) in &squares {
            if which == 7 {
                to.put(*kind, 3);
            } else {
                let at = kinds.iter().position(|own| own == kind).unwrap();
                (0..at).for_each(|_| to.flag(true));
                if at < 7 {
                    to.flag(false);
                }
            }
        }
        let is_plain = self.lot.once(2);
        to.flag(is_plain);
        for (four, kind) in &squares {
            let count = match kind {
                2 | 6 => 1,
                7 => four.iter().filter(|own| **own).count(),
                _ => 0,
            };
            for _ in 0..count * 2 {
                self.part(to, is_plain);
            }
        }
    }

    /// Half of a vector.
    fn part(&mut self, to: &mut Writer, is_plain: bool) {
        let most = self.lot.one(&[2, 4, 32]);
        let own = self.lot.below(most);
        if is_plain {
            to.put(own, 5);
        } else {
            match own {
                0 => return to.put(0, 3),
                1 => return to.put(1 + self.lot.below(2), 3),
                2 | 3 => to.put(own + 1, 3),
                _ => {
                    let long = own.ilog2();
                    to.put(long + 3, 3);
                    to.put(own - (1 << long), long);
                }
            }
        }
        to.put(self.lot.below(2), 1);
    }

    /// The numbers of blocks: all kinds of codes, as far as there is room for what they say.
    fn numbers(&mut self, to: &mut Writer, told: &[Block]) {
        let mut next = vec![0u32; told.len()];
        let (mut left, mut ends) = (u32::try_from(told.len()).unwrap(), 0);
        let mut which = [0; 2];
        for place in 0..64 {
            if place < 2 {
                which = [self.lot.below(16), self.lot.below(16)];
                for own in which {
                    to.put(own, 4);
                }
            }
            let group = match place {
                0 => 0,
                1..6 => 1,
                6..15 => 2,
                15..28 => 3,
                _ => 4,
            };
            for (next, block) in next.iter_mut().zip(told).filter(|own| *own.0 == place) {
                if ends == 0 {
                    let book = group * 16 + which[usize::from(block.plane > 0)];
                    let book = self.books[usize::try_from(book).unwrap()];
                    let (code, more, far) = self.code(place, left);
                    let own = book[usize::try_from(code).unwrap()];
                    to.put(own.0, own.1);
                    for own in more {
                        to.put(own.0, own.1);
                    }
                    if code < 7 {
                        ends = far;
                    } else {
                        *next += far;
                        if *next == 64 {
                            left -= 1;
                        }
                        continue;
                    }
                }
                (ends, left, *next) = (ends - 1, left - 1, 64);
            }
        }
    }

    /// A code, what follows it, and how many blocks it ends or how many places it goes on.
    fn code(&mut self, place: u32, left: u32) -> (u32, Vec<Code>, u32) {
        /// For each code that ends blocks but the last: how many bits follow, and the least it stands for.
        const ENDS: [(u32, u32); 6] = [(0, 1), (0, 2), (0, 3), (2, 4), (3, 8), (4, 16)];
        /// For codes of zeros and a number: how many bits say how many zeros, and the least.
        const ZEROS: [(u32, u32); 9] =
            [(0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (2, 6), (3, 10), (0, 1), (1, 2)];
        if self.kind.many == 0 {
            return (9, Vec::new(), 1);
        }
        loop {
            let code = if self.lot.once(self.kind.many) {
                self.lot.below(7)
            } else {
                7 + self.lot.below(25)
            };
            let sign = (self.lot.below(2), 1);
            let mut some = |long: u32| (self.lot.below(1 << long), long);
            let (more, far) = match code {
                0..=5 => {
                    let (long, least) = ENDS[usize::try_from(code).unwrap()];
                    let more = some(long);
                    (vec![more], least + more.0)
                }
                // (0 is for all that are left.)
                6 if left < 4096 && sign.0 == 0 => (vec![(0, 12)], left),
                6 => {
                    let more = some(12);
                    let own = if more.0 == 0 { left } else { more.0 };
                    (vec![more], own)
                }
                7 | 8 => {
                    let more = some(if code == 7 { 3 } else { 6 });
                    (vec![more], more.0 + 1)
                }
                9..=12 => (Vec::new(), 1),
                13..=16 => (vec![sign], 1),
                // (Large ones are rare: all that is above 16 bits is up to each decoder.)
                17..=22 => {
                    let long = [1, 2, 3, 4, 5, 9][usize::try_from(code).unwrap() - 17];
                    let more = some(long);
                    if code > 18 && place > 0 && more.0 % 16 > 0 {
                        continue;
                    }
                    (vec![sign, if code == 22 { (more.0 % 64, long) } else { more }], 1)
                }
                _ => {
                    let (long, least) = ZEROS[usize::try_from(code).unwrap() - 23];
                    let (size, zeros) = (some(1), some(long));
                    let sized = if code > 29 { vec![sign, size, zeros] } else { vec![sign, zeros] };
                    (sized, least + zeros.0 + 1)
                }
            };
            let most = if code < 7 { left } else { 64 - place };
            if far <= most {
                return (code, more, far);
            }
        }
    }
}
