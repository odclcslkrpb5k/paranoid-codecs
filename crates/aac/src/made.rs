//! Streams made by lot, for tests. Codes are taken from bits by lot with the decoder's own tables: were one of them wrong, `FFmpeg` would
//! read something else.
#![expect(
    clippy::arithmetic_side_effects,
    reason = "a test: small made streams, where a failure is a test failure"
)]

use crate::bands::{HIGH_BANDS, Header, NOISE_BANDS, Pitch, Tables};
use crate::bits::Bits;
use crate::books::{Book, Books};
use crate::channel::{Info, NOISE, SAME, Sequence, UPSIDE};
use crate::codes;
use crate::config::Kind;
use crate::numbers::{Bands, RATES};
use crate::shape::{Filter, sizes};
use crate::told::{LevelBooks, Pairs, Times};
use std::process::Command;

/// Numbers by lot, the same each time (Knuth's MMIX).
#[derive(Clone, Copy)]
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % end
    }

    /// Once in so many times.
    fn once(&mut self, of: usize) -> bool {
        self.below(of) == 0
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| u8::try_from(self.below(256)).unwrap())
    }
}

/// Bits that are written, the first the highest.
#[derive(Clone, Default)]
pub(crate) struct Pen {
    bits: Vec<bool>,
}

impl Pen {
    pub(crate) fn put(&mut self, own: usize, long: usize) {
        self.bits.extend((0..long).rev().map(|at| own >> at & 1 == 1));
    }

    fn flag(&mut self, own: bool) -> bool {
        self.bits.push(own);
        own
    }

    pub(crate) fn align(&mut self) {
        while !self.bits.len().is_multiple_of(8) {
            self.bits.push(false);
        }
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let one = |own: &[bool]| {
            own.iter().zip(0..).fold(0, |all, (own, at)| all | u8::from(*own) << (7 - at))
        };
        self.bits.chunks(8).map(one).collect()
    }

    /// Bits by lot, as many as `read` takes: other ones until it finds that they are good.
    fn some<T>(&mut self, lot: &mut Lot, mut read: impl FnMut(&mut Bits<'_>) -> Option<T>) -> T {
        for _ in 0..100_000 {
            let bytes: [u8; 64] = lot.bytes();
            let mut bits = Bits::new(&bytes);
            if let Some(own) = read(&mut bits) {
                let all = (0..bits.at).map(|at| bytes[at / 8] >> (7 - at % 8) & 1 == 1);
                self.bits.extend(all);
                return own;
            }
        }
        panic!("nothing is good enough");
    }

    /// A code of which `is_good` holds.
    fn code(&mut self, lot: &mut Lot, book: &Book, is_good: impl Fn(i32) -> bool) -> i32 {
        self.some(lot, |bits| Some(i32::from(book.read(bits))).filter(|own| is_good(*own)))
    }

    /// A step that leads from a number to one within bounds, which is returned.
    fn step(
        &mut self,
        lot: &mut Lot,
        (book, middle, by): (&Book, i32, i32),
        from: i32,
        (low, high): (i32, i32),
    ) -> i32 {
        let to = |own: i32| from + (own - middle) * by;
        to(self.code(lot, book, |own| (low..=high).contains(&to(own))))
    }
}

/// What a stream is like.
#[expect(clippy::struct_excessive_bools, reason = "a test: what a stream has or has not")]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Form {
    /// 1 is Main, 2 LC and 4 LTP.
    pub(crate) object: usize,
    /// A number of [`RATES`].
    pub(crate) rate: usize,
    /// The number that stands for them, or 0 for those that the frames tell themselves.
    pub(crate) channels: usize,
    pub(crate) has_high: bool,
    pub(crate) has_sides: bool,
    pub(crate) has_noise: bool,
    pub(crate) is_shorter: bool,
    /// Whether it is as in broadcasts (LOAS), or as in files named `.aac`.
    pub(crate) is_wrapped: bool,
}

pub(crate) const PLAIN: Form = Form {
    object: 2,
    rate: 4,
    channels: 2,
    has_high: false,
    has_sides: false,
    has_noise: false,
    is_shorter: false,
    is_wrapped: false,
};

/// What high sounds of a channel were told last.
#[derive(Clone)]
struct Last {
    levels: [i32; HIGH_BANDS],
    noise: [i32; NOISE_BANDS],
    end: usize,
    is_told: bool,
    /// What the levels were told in: steps for each doubling, and whether they were balances.
    form: (i32, bool),
}

const NONE: Last = Last {
    levels: [0; HIGH_BANDS],
    noise: [0; NOISE_BANDS],
    end: 0,
    is_told: false,
    form: (0, false),
};

/// An element of a frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    One,
    Pair,
    Coupler,
    Low,
}

#[derive(Clone)]
pub(crate) struct Maker {
    pub(crate) form: Form,
    pub(crate) lot: Lot,
    books: Books,
    levels: LevelBooks,
    bands: [Bands; 2],
    /// What is told of high sounds of each element, as bits too.
    high: Option<(Pen, Header, Tables)>,
    lasts: Vec<[Last; 2]>,
    sides: [Book; 2],
    /// Of how many parts each thing was told last.
    parts: [Option<usize>; 2],
    likes: [Book; 2],
    frames: usize,
    /// Whether short blocks have to follow, in both channels of each element.
    are_steps: [[bool; 2]; 8],
    at: usize,
    is_pair: bool,
}

impl Maker {
    pub(crate) fn new(form: Form, seed: u64) -> Self {
        let samples = if form.is_shorter { 960 } else { 1024 };
        Self {
            form,
            lot: Lot(seed),
            books: Books::new(),
            levels: LevelBooks::new(),
            bands: [false, true].map(|own| Bands::new(RATES[form.rate], samples, own)),
            high: None,
            lasts: vec![[NONE; 2]; 5],
            parts: [None; 2],
            sides: [codes::SIDE_BAND, codes::SIDE_TIME].map(Book::new),
            likes: [codes::LIKE_BAND, codes::LIKE_TIME].map(Book::new),
            frames: 0,
            are_steps: [[false; 2]; 8],
            at: 0,
            is_pair: false,
        }
    }

    fn kind(&self) -> Kind {
        match self.form.object {
            1 => Kind::Main,
            2 => Kind::Plain,
            _ => Kind::Later,
        }
    }

    /// The elements of a frame, with their numbers.
    fn parts(&self) -> Vec<(Part, usize)> {
        use Part::{Coupler, Low, One, Pair};
        match self.form.channels {
            0 => vec![(One, 0), (Coupler, 0), (Pair, 0), (Coupler, 1), (Pair, 1), (Low, 0)],
            1 => vec![(One, 0)],
            2 => vec![(Pair, 0)],
            3 => vec![(One, 0), (Pair, 0)],
            4 => vec![(One, 0), (Pair, 0), (One, 1)],
            5 => vec![(One, 0), (Pair, 0), (Pair, 1)],
            _ => vec![(One, 0), (Pair, 0), (Pair, 1), (Low, 0)],
        }
    }

    /// A frame without a head.
    pub(crate) fn block(&mut self) -> Pen {
        let mut pen = Pen::default();
        if self.form.channels == 0 && self.frames.is_multiple_of(4) {
            pen.put(5, 3);
            self.tell_channels(&mut pen);
        }
        for (at, (part, tag)) in self.parts().into_iter().enumerate() {
            if self.lot.once(8) {
                // (Bytes for something else.)
                let count = self.lot.below(5);
                // (Where they are wrapped `FFmpeg` has them begin with a byte of the wrapping, not of the frame.)
                let is_aligned = !self.form.is_wrapped;
                pen.put(4 << 5 | usize::from(is_aligned), 8);
                pen.put(count, 8);
                if is_aligned {
                    pen.align();
                }
                (0..count).for_each(|own| pen.put(own, 8));
            }
            (self.at, self.is_pair) = (at, part == Part::Pair);
            let sort = match part {
                Part::One => 0,
                Part::Pair => 1,
                Part::Coupler => 2,
                Part::Low => 3,
            };
            pen.put(sort << 4 | tag, 7);
            match part {
                Part::One | Part::Low => {
                    self.channel(&mut pen, None, 0, part == Part::Low);
                }
                Part::Pair => self.pair(&mut pen),
                Part::Coupler => self.coupler(&mut pen, tag == 1),
            }
            if self.form.has_high && matches!(part, Part::One | Part::Pair) {
                self.fill(&mut pen, at, part == Part::Pair);
            }
        }
        pen.put(7, 3);
        pen.align();
        self.frames += 1;
        pen
    }

    /// 5.1, with two channels that are added to others.
    fn tell_channels(&self, pen: &mut Pen) {
        pen.put(0, 4);
        pen.put(self.form.object - 1, 2);
        pen.put(self.form.rate, 4);
        // (How many there are before, beside and behind who listens, for low sounds, of data, and to be added.)
        for own in [(2, 4), (0, 4), (1, 4), (1, 2), (0, 3), (2, 4)] {
            pen.put(own.0, own.1);
        }
        pen.put(0, 3);
        // (One, a pair, and another behind; the one for low sounds; and whether those to be added are cut into blocks by themselves.)
        for own in [(0, 5), (1 << 4, 5), (1 << 4 | 1, 5), (0, 4), (0, 5), (1 << 4 | 1, 5)] {
            pen.put(own.0, own.1);
        }
        pen.align();
        pen.put(2, 8);
        pen.put(0x4142, 16);
    }

    /// How a channel is cut into blocks: long ones and short ones have others between them.
    fn info(&mut self, pen: &mut Pen, is_common: bool, side: usize, is_long: bool) -> Info {
        let (kind, bands) = (self.kind(), self.bands);
        let was = self.are_steps[self.at][side];
        let is_apart = self.is_pair && !is_common;
        // (High sounds made of nothing are last digits made loud, of which every decoder has its own.)
        let is_full = self.form.has_high;
        let own = pen.some(&mut self.lot, |bits| {
            // (The first bit is always 0.)
            let before = *bits;
            let is_zero = !bits.clone().flag();
            let own = Info::read(bits, kind, &bands, is_common)?;
            let is_good = was == matches!(own.sequence, Sequence::Short | Sequence::Stop);
            // (`FFmpeg` foretells bands that a frame does not have, if one before it had them foretold: so all have them.)
            let is_good =
                is_good && (kind != Kind::Main || own.is_short() || own.bands >= bands[0].foretold);
            // (And where a pair has nothing in common, it takes the first's word on what came some time before for the second's.)
            let mut told = before;
            told.skip(10);
            let is_good =
                is_good && !(is_apart && kind == Kind::Later && !own.is_short() && told.flag());
            let all = bands[usize::from(own.is_short())].count;
            let is_good = is_good && !(is_full && own.bands < all * 3 / 4);
            (is_zero && is_good && !(is_long && own.sequence != Sequence::Long)).then_some(own)
        });
        self.are_steps[self.at][side] = matches!(own.sequence, Sequence::Short | Sequence::Start);
        own
    }

    fn pair(&mut self, pen: &mut Pen) {
        let [left, right] = self.are_steps[self.at];
        if !pen.flag(!self.lot.once(5) && left == right) {
            self.channel(pen, None, 0, false);
            self.channel(pen, None, 1, false);
            return;
        }
        let info = self.info(pen, true, 0, false);
        self.are_steps[self.at][1] = self.are_steps[self.at][0];
        // (Which bands have a middle and a side: none, those told, or all.)
        let shared = self.lot.below(3);
        pen.put(shared, 2);
        if shared == 1 {
            let count = info.groups().count() * info.bands;
            (0..count).for_each(|_| _ = pen.flag(self.lot.once(2)));
        }
        self.channel(pen, Some(info), 0, false);
        self.channel(pen, Some(info), 1, false);
    }

    /// One channel, and which of its bands have something.
    fn channel(
        &mut self,
        pen: &mut Pen,
        common: Option<Info>,
        side: usize,
        is_low: bool,
    ) -> Vec<u8> {
        let first = 110 + self.lot.below(20);
        pen.put(first, 8);
        let info = common.unwrap_or_else(|| self.info(pen, false, side, is_low));
        let (width, most) = if info.is_short() { (3, 7) } else { (5, 31) };
        let is_second = side == 1 && common.is_some();
        let mut kinds = Vec::new();
        for _ in info.groups() {
            let mut left = info.bands;
            while left > 0 {
                let kind = match self.lot.below(16) {
                    0 | 12 if self.form.has_high => 5,
                    12 => 0,
                    13 if !self.form.has_noise => 1,
                    14.. if !is_second => 11,
                    own => u8::try_from(own).unwrap(),
                };
                let count = 1 + self.lot.below(left.min(if info.is_short() { 8 } else { 40 }));
                left -= count;
                pen.put(kind.into(), 4);
                (0..count / most).for_each(|_| pen.put(most, width));
                pen.put(count % most, width);
                kinds.extend(std::iter::repeat_n(kind, count));
            }
        }
        self.factors(pen, &kinds, i32::try_from(first).unwrap());
        // (Waves that are larger than they are stored.)
        let has_waves =
            kinds.iter().take(20).all(|own| (1..=11).contains(own)) && kinds.len() >= 20;
        if pen.flag(!info.is_short() && has_waves) {
            // (All of them are in bands that have waves.)
            let long = self.bands[0];
            let kinds = &kinds;
            pen.some(&mut self.lot, |bits| {
                let count = bits.count(2);
                let mut at = Some(bits.count(6)).filter(|own| *own < info.bands)?;
                at = long.start(at);
                for _ in 0..=count {
                    at += bits.count(5);
                    bits.skip(4);
                    let band = (0..info.bands).find(|own| long.of(*own).contains(&at))?;
                    if !(1..=11).contains(&kinds[band]) {
                        return None;
                    }
                }
                Some(())
            });
        }
        if pen.flag(self.lot.once(3)) {
            let long = self.bands[usize::from(info.is_short())];
            let is_main = self.form.object == 1;
            for _ in 0..if info.is_short() { 8 } else { 1 } {
                pen.some(&mut self.lot, |bits| {
                    let mut own = [Filter::default(); 3];
                    Filter::read(&mut own, bits, sizes(info.is_short(), is_main), long.count)?;
                    // (Not such as make the least difference large: every decoder has other last digits.)
                    let mut waves: [f32; 1024] =
                        std::array::from_fn(|at| if at % 64 == 32 { 1.0 } else { 0.0 });
                    let waves = &mut waves[..long.waves];
                    for own in own {
                        own.apply(waves, &long, long.count, false);
                    }
                    waves.iter().all(|own| own.abs() < 3.0).then_some(())
                });
            }
        }
        pen.flag(false);
        self.waves(pen, &info, &kinds);
        kinds
    }

    fn factors(&mut self, pen: &mut Pen, kinds: &[u8], first: i32) {
        let (mut factor, mut side, mut noise) = (first, 0, None);
        let book = (&self.books.steps, 60, 1);
        for kind in kinds {
            match *kind {
                0 => {}
                NOISE => {
                    noise = Some(match noise {
                        None => {
                            // (As loud as other bands: 256 and 90 are what 0 stands for.)
                            let own = 60 + self.lot.below(40);
                            let own = i32::try_from(own).unwrap();
                            pen.put(usize::try_from(own - first + 256 + 90).unwrap(), 9);
                            own
                        }
                        Some(own) => pen.step(&mut self.lot, book, own, (60, 100)),
                    });
                }
                UPSIDE | SAME => side = pen.step(&mut self.lot, book, side, (-20, 40)),
                _ => factor = pen.step(&mut self.lot, book, factor, (90, 135)),
            }
        }
    }

    fn waves(&mut self, pen: &mut Pen, info: &Info, kinds: &[u8]) {
        let bands = self.bands[usize::from(info.is_short())];
        for (group, _, count) in info.groups() {
            for band in 0..info.bands {
                let kind = kinds[group * info.bands + band];
                if !(1..=11).contains(&kind) {
                    continue;
                }
                let book = &self.books.waves[usize::from(kind) - 1];
                let each = if kind < 5 { 4 } else { 2 };
                let size = if kind < 5 {
                    2
                } else if kind < 11 {
                    4
                } else {
                    5
                };
                for _ in 0..count * bands.of(band).len() / each {
                    let all = pen.code(&mut self.lot, book, |_| true);
                    if matches!(kind, 1 | 2 | 5 | 6) {
                        continue;
                    }
                    let all = (0..each).map(|at| all >> (at * size) & ((1 << size) - 1));
                    let all: Vec<i32> = all.collect();
                    for _ in all.iter().filter(|own| **own != 0) {
                        pen.flag(self.lot.once(2));
                    }
                    for _ in all.iter().filter(|own| kind == 11 && **own == 16) {
                        let ones = if self.lot.once(50) { self.lot.below(9) } else { 0 };
                        (0..ones).for_each(|_| _ = pen.flag(true));
                        pen.flag(false);
                        pen.put(self.lot.below(1 << (ones + 4)), ones + 4);
                    }
                }
            }
        }
    }

    /// A channel that is added to the first one and to both pairs.
    fn coupler(&mut self, pen: &mut Pen, is_sound: bool) {
        pen.flag(is_sound);
        pen.put(2, 3);
        pen.put(0, 5);
        let mut lists = 1;
        for pair in 0..2 {
            pen.put(1 << 4 | pair, 5);
            // (Both sides alike, the second, the first, or each by itself.)
            let own = self.lot.below(4);
            pen.put(own, 2);
            lists += if own == 3 { 2 } else { 1 };
        }
        // (After the others' noise is shaped; and what comes as sound always is.)
        pen.flag(is_sound || self.lot.once(2));
        let has_signs = pen.flag(self.lot.once(2));
        pen.put(self.lot.below(4), 2);
        let kinds = self.channel(pen, None, 0, false);
        let book = (&self.books.steps, 60, 1);
        let bounds = if has_signs { (-12, 40) } else { (-6, 20) };
        for _ in 1..lists {
            if is_sound || pen.flag(self.lot.once(2)) {
                pen.step(&mut self.lot, book, 0, (-6, 20));
                continue;
            }
            let mut own = 0;
            for _ in kinds.iter().filter(|own| **own != 0) {
                own = pen.step(&mut self.lot, book, own, bounds);
            }
        }
    }

    /// The high sounds of the element before.
    fn fill(&mut self, pen: &mut Pen, at: usize, is_pair: bool) {
        let is_new = self.high.is_none() || at == 0 && self.lot.once(12);
        if is_new {
            let rate = RATES[self.form.rate] * 2;
            let mut own = Pen::default();
            let (header, tables) = own.some(&mut self.lot, |bits| {
                let header = Header::read(bits);
                let tables = Tables::new(&header, Pitch { rate, ..Pitch::default() })?;
                // (Where low bands are too few to make the last two high ones of, `FFmpeg` has some more of them silent, and the
                // standard's own decoder does not.)
                let mut ends = tables.patches.iter().filter(|own| own.count > 0);
                let is_whole =
                    ends.next_back().is_some_and(|own| own.to + own.count == tables.fine.last());
                is_whole.then_some((header, tables))
            });
            self.high = Some((own, header, tables));
            // (When the last ones end stays.)
            self.lasts.iter_mut().flatten().for_each(|own| own.is_told = false);
        }
        let (header, _, _) = self.high.as_ref().unwrap();
        let mut own = Pen::default();
        // (With a sum, which nobody looks at, or without.)
        if self.lot.once(2) {
            own.put(13, 4);
        } else {
            own.put(14 << 10 | 0x155, 14);
        }
        if own.flag(!self.lasts[at][0].is_told || self.lot.once(4)) {
            own.bits.extend(&header.bits);
        }
        self.high_sounds(&mut own, at, is_pair);
        if own.flag(!is_pair && self.form.has_sides) {
            let mut sides = Pen::default();
            sides.put(2, 2);
            self.sides(&mut sides);
            sides.align();
            let bytes = sides.bits.len() / 8;
            own.put(bytes.min(15), 4);
            if bytes >= 15 {
                own.put(bytes - 15, 8);
            }
            own.bits.extend(sides.bits);
        }
        own.align();
        let bytes = own.bits.len() / 8;
        pen.put(6, 3);
        pen.put(bytes.min(15), 4);
        if bytes >= 15 {
            pen.put(bytes - 14, 8);
        }
        pen.bits.extend(own.bits);
    }

    fn high_sounds(&mut self, pen: &mut Pen, at: usize, is_pair: bool) {
        let (_, header, tables) = self.high.clone().unwrap();
        let all = if self.form.is_shorter { 15 } else { 16 };
        let mut lasts = self.lasts[at].clone();
        pen.flag(false);
        let is_both = is_pair && pen.flag(self.lot.once(2) && lasts[0].end == lasts[1].end);
        let mut times = Vec::new();
        for own in &mut lasts[..if is_pair && !is_both { 2 } else { 1 }] {
            // (Each frame begins where the last one ended.)
            let from = own.end;
            times.push(pen.some(&mut self.lot, |bits| {
                Times::read(bits, all).filter(|own| own.first() == from)
            }));
        }
        if is_both {
            times.push(times[0]);
        }
        // (Whether levels are told by those before them or by those below them; first those of the first channel.)
        let mut in_time = Vec::new();
        let mut forms = Vec::new();
        for (side, (times, last)) in times.iter().zip(&mut lasts).enumerate() {
            let is_balance = is_both && side == 1;
            let steps = if header.is_coarse && !times.is_one { 1 } else { 2 };
            // (By those before only if they were such.)
            let is_same = last.is_told && last.form.1 == is_balance;
            for (count, is_same) in
                [(times.count, is_same && last.form.0 == steps), (times.noises(), is_same)]
            {
                let own = (0..count).map(|at| pen.flag((at > 0 || is_same) && self.lot.once(2)));
                in_time.push(own.collect::<Vec<_>>());
            }
            forms.push((steps, is_balance));
        }
        for _ in 0..if is_pair && !is_both { 2 } else { 1 } {
            pen.put(self.lot.below(1 << (2 * tables.noise.count)), 2 * tables.noise.count);
        }
        let order: &[(usize, bool)] = if !is_pair {
            &[(0, false), (0, true)]
        } else if is_both {
            &[(0, false), (0, true), (1, false), (1, true)]
        } else {
            &[(0, false), (1, false), (0, true), (1, true)]
        };
        for (side, is_noise) in order.iter().copied() {
            let by = if is_both && side == 1 { 2 } else { 1 };
            let own = (&in_time[side * 2 + usize::from(is_noise)][..], by);
            let last = &mut lasts[side];
            if is_noise {
                self.noise(pen, &tables, own, last);
            } else {
                let is_coarse = header.is_coarse && !times[side].is_one;
                self.levels(pen, &tables, (&times[side], is_coarse), own, last);
            }
        }
        for ((times, last), form) in times.iter().zip(&mut lasts).zip(forms) {
            (last.end, last.is_told, last.form) = (times.last() - all, true, form);
            if pen.flag(self.lot.once(4)) {
                (0..tables.fine.count).for_each(|_| _ = pen.flag(self.lot.once(6)));
            }
        }
        self.lasts[at] = lasts;
    }

    fn levels(
        &mut self,
        pen: &mut Pen,
        tables: &Tables,
        (times, is_coarse): (&Times, bool),
        (in_time, by): (&[bool], i32),
        last: &mut Last,
    ) {
        let books = if is_coarse { &self.levels.coarse } else { &self.levels.fine };
        let Pairs { time, band: up, middle } = &books[usize::from(by == 2)];
        let steps = if is_coarse { 1 } else { 2 };
        // (Balances go from 0 to 24 steps of 3 dB; levels up to where all of them together are about as loud as can be.)
        let most = if by == 2 { 24 * steps } else { 20 * steps };
        for ((_, _, is_fine, _), in_time) in times.spans().zip(in_time) {
            let bands = tables.steps(is_fine);
            let mut before = 0;
            for (band, range) in bands.bands() {
                let first = if is_fine { band } else { tables.fine.find(range.start) };
                let end = if is_fine { band } else { tables.fine.find(range.end - 1) };
                before = if *in_time {
                    let from = last.levels[first];
                    pen.step(&mut self.lot, (time, *middle, by), from, (0, most))
                } else if band == 0 {
                    let own = self.lot.below(usize::try_from(most / by).unwrap() + 1);
                    let size = if is_coarse { 6 } else { 7 };
                    pen.put(own, if by == 2 { size - 1 } else { size });
                    i32::try_from(own).unwrap() * by
                } else {
                    pen.step(&mut self.lot, (up, *middle, by), before, (0, most))
                };
                last.levels[first..=end].fill(before);
            }
        }
    }

    fn noise(
        &mut self,
        pen: &mut Pen,
        tables: &Tables,
        (in_time, by): (&[bool], i32),
        last: &mut Last,
    ) {
        let Pairs { time, band: up, middle } = &self.levels.noise[usize::from(by == 2)];
        let most = if by == 2 { 24 } else { 30 };
        for in_time in in_time {
            let mut before = 0;
            for (band, last) in last.noise.iter_mut().enumerate().take(tables.noise.count) {
                before = if *in_time {
                    pen.step(&mut self.lot, (time, *middle, by), *last, (0, most))
                } else if band == 0 {
                    let own = self.lot.below(usize::try_from(most / by).unwrap() + 1);
                    pen.put(own, 5);
                    i32::try_from(own).unwrap() * by
                } else {
                    pen.step(&mut self.lot, (up, *middle, by), before, (0, most))
                };
                *last = before;
            }
        }
    }

    /// Two sides of one: with 10 or 20 parts, told anew in each frame.
    fn sides(&mut self, pen: &mut Pen) {
        let slots: usize = if self.form.is_shorter { 30 } else { 32 };
        pen.flag(true);
        let mut parts = [None; 2];
        for own in &mut parts {
            if pen.flag(!self.lot.once(5)) {
                let number = self.lot.below(2);
                pen.put(number, 3);
                *own = Some([10, 20][number]);
            }
        }
        pen.flag(false);
        let count = if pen.flag(self.lot.once(2)) {
            let count = 1 + self.lot.below(4);
            pen.put(count - 1, 2);
            // (Each span ends after the one before, and the last can end before the frame does.)
            for at in 1..=count {
                pen.put(at * slots / count - 1 - self.lot.below(3), 5);
            }
            count
        } else {
            // (Nothing is told only if what goes on is told of as many parts.)
            let is_same =
                parts.iter().zip(&self.parts).all(|(own, last)| own.is_none() || own == last);
            let own = if is_same { self.lot.below(4) } else { 1 + self.lot.below(3) };
            pen.put(own, 2);
            [0, 1, 2, 4][own]
        };
        self.parts = parts;
        let books = [(&self.sides, 14, (-7, 7)), (&self.likes, 7, (0, 7))];
        for (parts, (books, middle, bounds)) in parts.into_iter().zip(books) {
            let Some(parts) = parts else { continue };
            let mut last = vec![0; parts];
            for span in 0..count {
                let in_time = pen.flag(span > 0 && self.lot.once(2));
                let mut before = 0;
                for own in &mut last {
                    let from = if in_time { *own } else { before };
                    let book = (&books[usize::from(in_time)], middle, 1);
                    *own = pen.step(&mut self.lot, book, from, bounds);
                    before = *own;
                }
            }
        }
    }

    /// A head around some of them.
    pub(crate) fn head(&self, all: &[Pen]) -> Vec<u8> {
        let bytes = 7 + all.iter().map(|own| own.bits.len() / 8).sum::<usize>();
        let mut pen = Pen::default();
        pen.put(0xFFF1, 16);
        pen.put(self.form.object - 1, 2);
        pen.put(self.form.rate, 4);
        pen.put(self.form.channels, 1 + 3);
        pen.put(0, 4);
        pen.put(bytes, 13);
        pen.put(0x7FF, 11);
        pen.put(all.len() - 1, 2);
        for own in all {
            pen.bits.extend(&own.bits);
        }
        pen.bytes()
    }

    /// What a film's file says of such a stream.
    pub(crate) fn config(&self) -> Pen {
        let mut pen = Pen::default();
        pen.put(self.form.object, 5);
        pen.put(self.form.rate, 4);
        pen.put(self.form.channels, 4);
        pen.flag(self.form.is_shorter);
        pen.put(0, 2);
        pen
    }

    /// Frames as of broadcasts (LOAS).
    pub(crate) fn wrapped(&self, all: &[Pen], has_config: bool) -> Vec<u8> {
        let mut own = Pen::default();
        if !own.flag(!has_config) {
            // (Version 0, all of the same time, so many frames, of one stream; how long they are is told; and nothing else is there.)
            own.put(1, 2);
            own.put(all.len() - 1, 6);
            own.put(0, 7);
            own.bits.extend(self.config().bits);
            own.put(0, 3);
            own.put(0xFF, 8);
            own.put(0, 2);
        }
        for one in all {
            let bytes = one.bits.len() / 8;
            (0..bytes / 255).for_each(|_| own.put(255, 8));
            own.put(bytes % 255, 8);
            own.bits.extend(&one.bits);
        }
        own.align();
        let mut pen = Pen::default();
        pen.put(0x2B7, 11);
        pen.put(own.bits.len() / 8, 13);
        pen.bits.extend(own.bits);
        pen.bytes()
    }
}

/// What `FFmpeg` makes of a stream of a format.
pub(crate) fn theirs(name: &str, format: &str, stream: &[u8]) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("aac-{}-{name}", std::process::id()));
    std::fs::write(&path, stream).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-v", "error", "-flags2", "+skip_manual", "-f", format, "-i"])
        .arg(&path)
        .args(["-f", "f32le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let said = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success() && said.is_empty(), "{said}");
    own.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}
