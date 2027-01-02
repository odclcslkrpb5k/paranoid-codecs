//! Films made by lot, for tests: every kind of band, head and code, by the crate's own tables.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "a test, of small numbers"
)]

use crate::tables::{BLOCKS, END, HEADS, PLACES, TOLD, Turn, Way, runs};

/// Numbers by lot.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, most: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(most)) as u32
    }

    fn is(&mut self, of_100: u32) -> bool {
        self.below(100) < of_100
    }
}

/// Bits, the first of a byte being its lowest.
#[derive(Default)]
pub(crate) struct Out {
    own: Vec<u8>,
    /// How many bits of the last byte are used.
    used: usize,
}

impl Out {
    pub(crate) fn put(&mut self, own: u32, bits: u32) -> &mut Self {
        for at in 0..bits {
            if self.used.is_multiple_of(8) {
                self.own.push(0);
                self.used = 0;
            }
            *self.own.last_mut().unwrap() |= ((own >> at & 1) as u8) << self.used;
            self.used += 1;
        }
        self
    }

    /// Goes on to a whole byte.
    pub(crate) fn whole(&mut self) -> &mut Self {
        self.used = 0;
        self
    }

    pub(crate) fn code(&mut self, rows: &[u8], mut own: u32) {
        for (row, &bits) in (0..).zip(rows) {
            if own < 1 << bits {
                self.put((1 << row) - 1, row);
                if row as usize + 1 < rows.len() {
                    self.put(0, 1);
                }
                for at in (0..bits).rev() {
                    self.put(own >> at & 1, 1);
                }
                return;
            }
            own -= 1 << bits;
        }
        assert!(rows.is_empty(), "no code for it");
    }

    /// 0, 1, -1, 2 and so on, as one number.
    fn signed(&mut self, rows: &[u8], own: i32) {
        self.code(rows, folded(own));
    }

    pub(crate) fn done(self) -> Vec<u8> {
        self.own
    }
}

fn folded(own: i32) -> u32 {
    if own > 0 { own as u32 * 2 - 1 } else { own.unsigned_abs() * 2 }
}

/// How a film is made.
#[derive(Clone, Copy, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "what a test asks for, each by its name")]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    pub(crate) size: (u32, u32),
    /// It is Indeo 4, which has no `C`.
    pub(crate) is_old: bool,
    /// What each picture is: `W` whole, `C` made of the last of these two, `S` and `L` made of the last that is no `L`, `-` none.
    pub(crate) kinds: &'static str,
    /// Light in four bands: not if 0; each block of light has its own head if 2.
    pub(crate) split: u8,
    /// Of 100 heads of blocks how many say nothing; and how many blocks of the others are made of an earlier picture.
    pub(crate) empty: u32,
    pub(crate) moved: u32,
    /// How many values a block has at most, and how large they can be.
    pub(crate) values: u32,
    pub(crate) size_of: u32,
    /// How far motions go, and whether they stay inside.
    pub(crate) far: u32,
    pub(crate) is_inside: bool,
    /// Nothing is stored of the second band.
    pub(crate) skips_second: bool,
    /// Bands have something more in their heads, which nobody knows.
    pub(crate) has_more: bool,
    /// The step of all bands, if it is not by lot.
    pub(crate) step: Option<u32>,
}

/// The plainest film with all kinds.
pub(crate) const PLAINEST: Asked = Asked {
    seed: 1,
    size: (64, 48),
    is_old: false,
    kinds: "WLCCLLCC",
    split: 0,
    empty: 20,
    moved: 70,
    values: 6,
    size_of: 60,
    far: 12,
    is_inside: true,
    skips_second: false,
    has_more: false,
    step: None,
};

/// What a head of a block, or of four, says.
#[derive(Clone, Copy, Default)]
struct Heading {
    is_moved: bool,
    motion: [i32; 2],
    coded: u32,
    step: i32,
}

/// The codes of one of the books that has so many, or of one that is told.
fn book(lot: &mut Lot, known: &[&'static [u8]; 8], most: u32, out: &mut Out) -> Vec<u8> {
    let number = lot.below(8) as usize;
    let has_enough = |own: &[u8]| own.iter().map(|own| 1 << own).sum::<u32>() > most;
    if number < 7 && has_enough(known[number]) {
        out.put(number as u32, 3);
        return known[number].to_vec();
    }
    out.put(7, 3);
    let own = [&[7, 7][..], &[2, 3, 4, 5, 6, 7, 3, 3, 2, 1, 0, 0], &[8], &[5; 8]];
    let own = own[lot.below(4) as usize];
    out.put(own.len() as u32, 4);
    for bits in own {
        out.put((*bits).into(), 4);
    }
    own.to_vec()
}

/// One band of a picture.
#[expect(clippy::struct_excessive_bools, reason = "what holds of a band, each by its name")]
struct Band {
    asked: Asked,
    number: usize,
    way: Way,
    /// The numbers that Indeo 4 has for it, if they are told.
    told: Option<[u32; 3]>,
    /// The sides of a block and of what has a head, and how many of these there are.
    side: usize,
    large: usize,
    count: (usize, usize),
    has_past: bool,
    /// Its blocks end where the picture does.
    is_all_seen: bool,
    /// Blocks with nothing stored have a step too.
    has_all_steps: bool,
    /// Motions are of halves, and those of the first band go so many times as far.
    has_halves: bool,
    first_halves: bool,
    ratio: i32,
    /// How many bands the picture has.
    bands: u32,
}

impl Band {
    /// Values of a block, as so many places after the last, and a number.
    fn block(&self, lot: &mut Lot, steps: &[u16], sum: Option<&mut i32>) -> Vec<(usize, i32)> {
        let (mut all, mut at) = (Vec::new(), 0);
        // (Of these `FFmpeg` takes the first value for all there is of it, and films say that it is how much there is more.)
        let is_odd = match self.way.turn {
            Turn::HaarRows | Turn::HaarColumns => true,
            Turn::SlantRows | Turn::SlantColumns => self.way.is_small,
            Turn::Plain | Turn::Slant | Turn::Haar => false,
        };
        for _ in 0..=lot.below(self.asked.values) {
            // (One that is said to have something has to have it.)
            let run = if lot.is(60) { 0 } else { lot.below(9) as usize };
            let run = if is_odd && all.is_empty() { run + 1 } else { run };
            at += run;
            let Some(&step) = steps.get(at) else { break };
            let most = (self.asked.size_of * 4 / u32::from(step)).clamp(1, self.asked.size_of);
            let mut own = lot.below(most) as i32 + 1;
            if lot.is(50) {
                own = -own;
            }
            all.push((run, own));
            at += 1;
        }
        if let (Some(sum), Some((0, first))) = (sum, all.first_mut()) {
            // (So that what is added up stays near 0.)
            *first = if *sum > 0 { -first.abs() } else { first.abs() };
            let step = i32::from(steps[0]);
            *sum +=
                *first * step + first.signum() * if step < 2 { 0 } else { ((step ^ 1) - 1) / 2 };
        }
        all
    }

    /// A motion that stays inside, if it has to: of what has a head at this place.
    fn motion(&self, lot: &mut Lot, (x, y): (usize, usize)) -> [i32; 2] {
        let far = self.asked.far as i32;
        let own = [0; 2].map(|_: i32| lot.below(far as u32 * 2 + 1) as i32 - far);
        if !self.asked.is_inside {
            return own;
        }
        // (For one of a whole sample more in the smaller colours too.)
        let halves = if self.has_halves { 2 } else { 1 };
        let keep = |own: i32, at: usize, count: usize| {
            let most = (count - 1 - at) * self.large;
            let least = -((at * self.large) as i32) * halves;
            own.max(least).min((most as i32 - 4 * i32::from(most > 0)) * halves)
        };
        [keep(own[0], y, self.count.1), keep(own[1], x, self.count.0)]
    }

    #[expect(clippy::too_many_lines, reason = "a head is written from top to bottom")]
    fn made(&self, lot: &mut Lot, heads: &[u8], first: &mut Vec<Heading>) -> Vec<u8> {
        let asked = self.asked;
        let mut head = Out::default();
        let like = self.number > 0 && first.len() == self.count.0 * self.count.1;
        // (Motions of halves would lead outside where they are taken for whole ones.)
        let as_first = like && (self.has_halves || !self.first_halves) && lot.is(40);
        let has_steps = asked.is_old || lot.is(50);
        let step = asked.step.unwrap_or_else(|| lot.below(32));
        // (Nobody knows what a step below the first is.)
        let is_low = first.iter().any(|own| own.step + (step as i32) < 0);
        let steps_as_first = like && !is_low && lot.is(30);
        let (has_pairs, has_table) = (lot.is(30), lot.is(80));
        let (has_book, has_extra) = (lot.is(80), asked.has_more);
        if asked.is_old {
            head.put((self.number as u32 + 3).saturating_sub(self.bands), 2);
            head.put(if self.number + 3 > self.bands as usize { 0 } else { self.number as u32 }, 4);
            head.put(0, 1).put(0, 1).put(self.has_halves.into(), 2).put(0, 1);
            let size = if self.side < 8 { 2 } else { u32::from(self.large == self.side) };
            head.put(size, 2).put(as_first.into(), 1).put(steps_as_first.into(), 1).put(step, 5);
            head.put(self.told.is_none().into(), 1);
            if let Some([turn, order, table]) = self.told {
                head.put(turn, 5).put(order, 4).put(table, 5);
            }
            head.put(has_book.into(), 1);
        } else {
            let flags = [
                false,
                as_first,
                has_steps,
                steps_as_first,
                has_pairs,
                has_extra,
                has_table,
                has_book,
            ];
            for own in flags {
                head.put(own.into(), 1);
            }
            // (How long it is comes here in the end.)
            head.put(0, 24);
        }
        let old_codes = (asked.is_old && has_book).then(|| book(lot, &BLOCKS, 255, &mut head));
        let table = if has_table { lot.below(8) } else { 8 };
        if asked.is_old {
            head.put(has_table.into(), 1);
            if has_table {
                head.put(table, 3);
            }
            head.put(has_pairs.into(), 1);
        }
        let mut pairs: Vec<[u8; 2]> = Vec::new();
        if has_pairs {
            let count = lot.below(4);
            head.put(count, 8);
            for _ in 0..count {
                let own = [lot.below(256) as u8, lot.below(50) as u8];
                head.put(own[0].into(), 8).put(own[1].into(), 8);
                pairs.push(own);
            }
        }
        if has_table && !asked.is_old {
            head.put(table, 3);
        }
        let codes = match old_codes {
            Some(own) => own,
            None if has_book => book(lot, &BLOCKS, 255, &mut head),
            None => BLOCKS[7].to_vec(),
        };
        if !asked.is_old {
            head.put(0, 1).put(step, 5);
        }
        head.whole();
        if has_extra && !asked.is_old {
            head.put(1, 8).put(0xA5, 8).put(1, 1).put(2, 8).put(0x1234, 16).put(0, 1).whole();
        }
        let mut body = Out::default();
        // (`FFmpeg` keeps only what is to be seen then, and motions can lead to what lies beyond it.)
        if self.has_past && self.is_all_seen && lot.is(8) {
            // (Nothing stored: but it moves with the first.)
            body.put(1, 1);
            if self.number == 0 {
                first.clear();
            }
        } else {
            let own = self.headings(
                lot,
                (heads, step as i32),
                (as_first, has_steps, steps_as_first),
                first,
            );
            let mut blocks = Out::default();
            let mut symbols = runs(table as usize);
            for [one, two] in &pairs {
                symbols.swap((*one).into(), (*two).into());
            }
            self.values(lot, &mut blocks, (&codes, &symbols, step as i32), &own.1);
            let (blocks, own_heads) = (blocks.done(), own.0.done());
            let mut long = own_heads.len() + blocks.len() + 2;
            body.put(0, 1);
            body.put(1, 1);
            if long < 255 {
                body.put(long as u32, 8);
            } else {
                long += 3;
                body.put(255, 8).put(long as u32, 24);
            }
            body.own.extend(own_heads);
            body.own.extend(blocks);
            if self.number == 0 {
                *first = own.1;
            }
        }
        let mut all = head.done();
        all.extend(body.done());
        if asked.is_old {
            return all;
        }
        let long = (all.len() as u32).to_le_bytes();
        all[1..4].copy_from_slice(&long[..3]);
        all
    }

    fn headings(
        &self,
        lot: &mut Lot,
        (heads, step): (&[u8], i32),
        (as_first, has_steps, steps_as_first): (bool, bool, bool),
        first: &[Heading],
    ) -> (Out, Vec<Heading>) {
        let (mut out, mut all) = (Out::default(), Vec::new());
        let mut last = [0; 2];
        for at in 0..self.count.0 * self.count.1 {
            let place = (at % self.count.0, at / self.count.0);
            let like = first.get(at).copied().unwrap_or_default();
            let mut own = Heading { is_moved: self.has_past, ..Heading::default() };
            let is_empty = self.has_past && lot.is(self.asked.empty);
            out.put(is_empty.into(), 1);
            if !is_empty {
                own.is_moved = self.has_past && lot.is(self.asked.moved);
                if as_first {
                    own.is_moved = like.is_moved;
                } else if self.has_past {
                    out.put(own.is_moved.into(), 1);
                }
                let bits = if self.large > self.side { 4 } else { 1 };
                own.coded = lot.below(1 << bits);
                if self.asked.skips_second && self.number == 1 {
                    own.coded = 0;
                }
                out.put(own.coded, bits);
            }
            if steps_as_first && has_steps {
                own.step = like.step;
            } else if has_steps && own.coded > 0 || self.has_all_steps && (is_empty || has_steps) {
                own.step = lot.below(9) as i32 - 4;
                own.step = own.step.max(-step);
                out.signed(heads, own.step);
            }
            if as_first {
                own.motion =
                    like.motion.map(|own| (own.abs() + self.ratio / 2) / self.ratio * own.signum());
            } else if own.is_moved && !is_empty {
                own.motion = self.motion(lot, place);
                for (own, last) in own.motion.iter().zip(&mut last) {
                    out.signed(heads, own - *last);
                    *last = *own;
                }
            }
            all.push(own);
        }
        (out, all)
    }

    fn values(
        &self,
        lot: &mut Lot,
        out: &mut Out,
        (codes, symbols, step): (&[u8], &[[u8; 2]; 256], i32),
        all: &[Heading],
    ) {
        let find =
            |own: [u8; 2]| symbols.iter().position(|found| *found == own).map(|own| own as u32);
        let (end, told) = (find([END, 0]).unwrap(), find([TOLD, 0]).unwrap());
        let mut sum = 0;
        for own in all {
            let mut steps = [0; PLACES];
            self.way.steps(own.is_moved, step + own.step, &mut steps);
            let steps = &steps[..self.way.count()];
            for block in 0..4 {
                if own.coded >> block & 1 == 0 {
                    continue;
                }
                let adds = !own.is_moved && self.way.is_carried;
                for (run, number) in self.block(lot, steps, adds.then_some(&mut sum)) {
                    let number = folded(number);
                    let known = u8::try_from(number).ok().and_then(|own| find([run as u8, own]));
                    if let Some(own) = known.filter(|_| lot.is(90)) {
                        out.code(codes, own);
                        continue;
                    }
                    out.code(codes, told);
                    out.code(codes, run as u32);
                    out.code(codes, number & 63);
                    out.code(codes, number >> 6);
                }
                out.code(codes, end);
            }
        }
    }
}

/// What is told of a band at the head of a film.
fn told(out: &mut Out, [halves, alone, small]: [bool; 3]) {
    out.put(halves.into(), 1).put(alone.into(), 1).put(small.into(), 1).put(0, 3);
}

/// The head of a picture that stands alone, and of those after it.
fn group(out: &mut Out, asked: &Asked, halves: [bool; 5]) {
    out.put(0, 8).put(asked.split.min(1).into(), 2).put(0, 1);
    out.put(15, 4).put(asked.size.1, 13).put(asked.size.0, 13);
    for half in halves.iter().take(if asked.split > 0 { 4 } else { 1 }) {
        told(out, [*half, (asked.split > 1), false]);
    }
    told(out, [halves[4], asked.split != 1, true]);
    out.whole().put(0, 23).put(0, 1).whole();
}

/// What Indeo 4 has before a picture of this kind; `lot` says what of it that need not be there.
fn old_head(out: &mut Out, lot: &mut Lot, asked: &Asked, (kind, number): (u32, u32)) {
    out.put(0x3_FFF8, 18).put(kind, 3).put(0, 2);
    let has = [0; 5].map(|_: u8| lot.is(50));
    for (has, own, bits) in [(has[0], 77, 24), (has[1] && kind < 5, 0xABCD, 32)] {
        out.put(has.into(), 1);
        if has {
            out.put(own, bits);
        }
    }
    if kind >= 5 {
        return;
    }
    out.put(7, 3).put(asked.size.1, 16).put(asked.size.0, 16);
    out.put(has[2].into(), 1);
    if has[2] {
        out.put(15, 4).put(15, 4);
    }
    out.put(0, 2);
    if asked.split > 0 {
        out.put(2, 2).put(0xFF, 8);
    } else {
        out.put(3, 2);
    }
    out.put(3, 2).put(has[3].into(), 1);
    if has[3] {
        out.put(number, 20);
    }
    out.put(has[4].into(), 1);
    if has[4] {
        out.put(99, 8);
    }
}

/// How blocks of a band of Indeo 4 are made, by lot.
fn old_way(lot: &mut Lot, is_small: bool) -> [u32; 3] {
    let mut of = |own: &[u32]| own[lot.below(own.len() as u32) as usize];
    if is_small {
        let tables = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 15, 16, 17, 18, 19, 20, 21];
        return [of(&[10, 11, 13, 14, 15, 16]), of(&[5, 6, 7, 8, 9]), of(&tables)];
    }
    let all: Vec<_> = (0..22).collect();
    [of(&[0, 1, 2, 3, 4, 5, 6]), of(&[0, 1, 2, 3, 4, 12]), of(&all)]
}

/// The samples of a film.
#[expect(clippy::too_many_lines, reason = "a sample is written from top to bottom")]
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut lot = Lot::new(asked.seed);
    let mut samples = Vec::new();
    let mut halves = [false; 5];
    let mut ways = [[0; 3]; 6];
    for (number, kind) in (0..).zip(asked.kinds.chars()) {
        let mut out = Out::default();
        let kind = "WCSL-".find(kind).unwrap() as u32;
        // (There are two of Indeo 4 that stand alone: what blocks are need not be told again in the second.)
        let old = [lot.below(2) * u32::from(number > 0), 2, 2, 4, 5 + lot.below(2)];
        let old = old[kind as usize];
        if asked.is_old {
            old_head(&mut out, &mut lot, &asked, (old, number));
        } else {
            out.put(0x1F, 5).put(kind, 3).put(number, 8);
        }
        if kind == 4 {
            samples.push(out.done());
            continue;
        }
        if kind == 0 {
            halves = [0; 5].map(|_: u8| lot.is(50));
            if !asked.is_old {
                group(&mut out, &asked, halves);
            }
        }
        let has_book = lot.is(70) || asked.far > 20;
        let has_all_steps = lot.is(50);
        if asked.is_old {
            out.put(has_book.into(), 1);
        } else {
            out.put(0x80 | u32::from(has_book) << 6 | u32::from(has_all_steps) << 3, 8);
        }
        let heads = if has_book {
            book(&mut lot, &HEADS, asked.far * 4, &mut out)
        } else {
            HEADS[7].to_vec()
        };
        let mut sample = {
            if asked.is_old {
                // (No codes for all blocks; no step for all; no sum; and something that nobody knows.)
                out.put(0, 2).put(0, 1).put(has_all_steps.into(), 1).put(0, 5).put(0, 2);
                if lot.is(50) {
                    out.put(0x14B, 10);
                } else {
                    out.put(0, 1);
                }
            } else {
                out.put(0, 3);
            }
            out.whole();
            out.done()
        };
        let bands: usize = if asked.split > 0 { 6 } else { 3 };
        let mut first = Vec::new();
        for band in 0..bands {
            let is_colour = band + 2 >= bands;
            let (way, side, by) = match (is_colour, (asked.split > 0)) {
                (true, _) => (Way::COLOURS, 4, 4),
                (false, true) => (Way::light(Some(band as u8)), 8, 2),
                (false, false) => (Way::light(None), 8, 1),
            };
            let is_told = asked.is_old && (old == 0 || lot.is(30));
            if is_told {
                ways[band] = old_way(&mut lot, is_colour);
            }
            let way = if asked.is_old {
                Way::old(ways[band][0] as u8, ways[band][1] as u8, ways[band][2] as u8).unwrap()
            } else {
                way
            };
            let has_four = if asked.is_old {
                !is_colour && asked.split == 0
            } else if is_colour {
                asked.split == 1
            } else {
                asked.split < 2
            };
            let large = if has_four { side * 2 } else { side };
            let count = |own: u32| own.div_ceil(by).div_ceil(large as u32) as usize;
            let own = Band {
                asked,
                number: band,
                way,
                told: is_told.then_some(ways[band]),
                bands: bands as u32,
                side,
                large,
                count: (count(asked.size.0), count(asked.size.1)),
                has_past: kind > 0,
                is_all_seen: [asked.size.0, asked.size.1]
                    .iter()
                    .all(|own| own.div_ceil(by).is_multiple_of(large as u32)),
                has_all_steps: has_all_steps && band == 0,
                has_halves: halves[if is_colour { 4 } else { band }],
                first_halves: halves[0],
                ratio: if !is_colour {
                    1
                } else if asked.split > 0 {
                    2
                } else {
                    4
                },
            };
            sample.extend(own.made(&mut lot, &heads, &mut first));
        }
        samples.push(sample);
    }
    samples
}
