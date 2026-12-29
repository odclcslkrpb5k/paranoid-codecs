//! Films out of nothing, with every tool there is: whatever is allowed is drawn by lot, macroblock by macroblock. The codes are
//! those of the decoder's own tables, the other way round: a mistake in them is one that another decoder does not make.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "a test: small numbers, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test takes some of it")]

pub(crate) mod real;
#[path = "../../src/tables.rs"]
mod tables;

use std::collections::BTreeMap;
use std::sync::OnceLock;
use tables::{
    Code, INTER, INTER_MORE, INTRA, INTRA_MORE, KINDS, KINDS_INTRA, MOTIONS, More, PATTERNS, SIZES,
    Step, TWO_WAY, TWO_WAY_BITS,
};

/// Numbers drawn by lot, always the same for a seed.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, end: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) % u64::from(end.max(1))) as u32
    }

    pub(crate) fn once_in(&mut self, times: u32) -> bool {
        self.below(times) == 0
    }

    fn within(&mut self, from: i32, to: i32) -> i32 {
        from + self.below((to - from + 1) as u32) as i32
    }
}

#[derive(Default)]
struct Out {
    data: Vec<u8>,
    last: u64,
    bits: u32,
}

impl Out {
    fn put(&mut self, value: u32, bits: u32) {
        self.last = self.last << bits | u64::from(value) & ((1 << bits) - 1);
        self.bits += bits;
        while self.bits >= 8 {
            self.bits -= 8;
            self.data.push((self.last >> self.bits) as u8);
        }
    }

    fn flag(&mut self, own: bool) {
        self.put(own.into(), 1);
    }

    /// 0, and then 1s to the end of the byte: a byte of them if it is at its end.
    fn fill(&mut self) {
        let long = 8 - self.bits;
        self.put((1 << (long - 1)) - 1, long);
    }

    fn start(&mut self, kind: u8) {
        self.data.extend([0, 0, 1, kind]);
    }
}

type Row = (u32, u32);

/// The code of each value of a table.
fn codes(table: &[Code]) -> BTreeMap<i8, Row> {
    let bits = table.len().ilog2();
    let mut all = BTreeMap::new();
    for (at, own) in table.iter().enumerate().filter(|own| own.1.long > 0) {
        let long = u32::from(own.long);
        all.entry(own.value).or_insert((at as u32 >> (bits - long), long));
    }
    all
}

/// Whether it is the last, the zeros before it, and the number.
type Event = (bool, u8, u8);

fn events(table: &[Step]) -> BTreeMap<Event, Row> {
    let bits = table.len().ilog2();
    let mut all = BTreeMap::new();
    for (at, own) in table.iter().enumerate().filter(|own| own.1.long > 0) {
        let long = u32::from(own.long);
        let row = (at as u32 >> (bits - long), long);
        all.entry((own.is_last, own.run, own.level)).or_insert(row);
    }
    all
}

struct Books {
    kinds: BTreeMap<i8, Row>,
    kinds_intra: BTreeMap<i8, Row>,
    patterns: BTreeMap<i8, Row>,
    motions: BTreeMap<i8, Row>,
    sizes: [BTreeMap<i8, Row>; 2],
    /// Of blocks of pictures made of others, and of those made of nothing else.
    steps: [BTreeMap<Event, Row>; 2],
    two_way: [BTreeMap<Event, Row>; 2],
}

fn books() -> &'static Books {
    static ALL: OnceLock<Books> = OnceLock::new();
    ALL.get_or_init(|| {
        let two_way = |is_intra: bool| {
            let of = |own: &(u16, u8, [(u8, u8, u8); 2])| {
                let long = u32::from(own.1);
                let (last, run, level) = own.2[usize::from(!is_intra)];
                ((last == 1, run, level), (u32::from(own.0) >> (TWO_WAY_BITS - long), long))
            };
            TWO_WAY.iter().map(of).collect()
        };
        Books {
            kinds: codes(&KINDS),
            kinds_intra: codes(&KINDS_INTRA),
            patterns: codes(&PATTERNS),
            motions: codes(&MOTIONS),
            sizes: SIZES.each_ref().map(|own| codes(own)),
            steps: [events(&INTER), events(&INTRA)],
            two_way: [two_way(false), two_way(true)],
        }
    })
}

/// What a film is to be like.
#[derive(Clone, Copy, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "each is a flag of the format")]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    /// In samples.
    pub(crate) size: (u32, u32),
    /// Its pictures as they are stored: I, P, S and B; and N, of which only that is said that there is none.
    pub(crate) kinds: &'static str,
    pub(crate) has_fields: bool,
    pub(crate) is_quarter: bool,
    /// How many corners tell where a picture S goes, and how finely.
    pub(crate) warp: (u32, u32),
    /// None, those of the standard, or others.
    pub(crate) weights: u32,
    /// Packets, with what comes first told first, and with codes that can be read from both ends.
    pub(crate) has_packets: bool,
    pub(crate) is_apart: bool,
    pub(crate) is_two_way: bool,
    /// Of how many macroblocks one has nothing told of it; 0 for hardly any.
    pub(crate) skips: u32,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            seed: 1,
            size: (96, 64),
            kinds: "IPBBP",
            has_fields: false,
            is_quarter: false,
            warp: (1, 0),
            weights: 0,
            has_packets: false,
            is_apart: false,
            is_two_way: false,
            skips: 6,
        }
    }
}

/// How many bits tell the time of a picture, of 25 a second.
const TIME_BITS: u32 = 5;

fn headers(out: &mut Out, asked: &Asked, lot: &mut Lot) {
    let (width, height) = asked.size;
    out.start(0x00);
    out.start(0x20);
    // An advanced film, of the 5th version; square pixels, 4:2:0, and pictures not in their order.
    out.put(0, 1);
    out.put(17, 8);
    out.put(0b1010_1001, 8);
    out.put(1, 4);
    out.put(0b1_0100, 5);
    out.put(0b001, 3);
    out.put(25, 16);
    out.put(0b10, 2);
    out.put(1, 1);
    out.put(width, 13);
    out.put(1, 1);
    out.put(height, 13);
    out.put(1, 1);
    out.flag(asked.has_fields);
    out.put(1, 1);
    if asked.kinds.contains('S') {
        out.put(2, 2);
        out.put(asked.warp.0, 6);
        out.put(asked.warp.1, 2);
        out.put(0, 1);
    } else {
        out.put(0, 2);
    }
    out.put(0, 1);
    out.flag(asked.weights > 0);
    if asked.weights > 0 {
        for is_inter in [false, true] {
            out.flag(asked.weights > 1);
            if asked.weights > 1 {
                // (All, or some and a 0: the last is that of all others then.)
                let most = if is_inter { 20 } else { 64 };
                for at in 0..most {
                    out.put(if at == 0 { 8 } else { 9 + lot.below(40) }, 8);
                }
                if most < 64 {
                    out.put(0, 8);
                }
            }
        }
    }
    out.flag(asked.is_quarter);
    out.put(1, 1);
    out.flag(!asked.has_packets);
    out.flag(asked.is_apart);
    if asked.is_apart {
        out.flag(asked.is_two_way);
    }
    out.put(0, 3);
    out.fill();
}

/// A picture as it is written.
struct Maker<'a> {
    asked: &'a Asked,
    lot: &'a mut Lot,
    out: Out,
    kind: char,
    scale: i32,
    reach: [u32; 2],
    /// From which scale on first numbers have the codes of others.
    until: i32,
    /// Of the last picture others are made of: of which macroblocks nothing was told, and which have fields.
    was: &'a mut Vec<(bool, bool)>,
    was_forward: bool,
    header_again: Vec<(u32, u32)>,
    /// The last macroblock of a packet that is not the last.
    last: usize,
}

/// What of a macroblock is written later, if things are told apart.
#[derive(Clone, Copy, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is a flag of the format")]
struct Later {
    is_skipped: bool,
    is_intra: bool,
    colours: u32,
    has_scale: bool,
    light: u32,
    scale: i32,
    firsts: bool,
}

impl Maker<'_> {
    fn row(&mut self, own: Row) {
        self.out.put(own.0, own.1);
    }

    fn corner(&mut self) -> Vec<(u32, u32)> {
        let mut all = Vec::new();
        for _ in 0..self.asked.warp.0 {
            for _ in 0..2 {
                // (`FFmpeg` 8.0.1 takes motions beside a turned macroblock for one less than they are, if it is turned by halves the other way.)
                let least = if self.asked.warp == (1, 0) { 1 } else { -20 };
                let own = self.lot.within(least, 20);
                let size = own.unsigned_abs().checked_ilog2().map_or(0, |own| own + 1);
                all.push(match size {
                    0 => (0, 2),
                    1..=5 => (size + 1, 3),
                    _ => (0b1110, 4),
                });
                if size > 0 {
                    all.push(size_of(own, size));
                }
                all.push((1, 1));
            }
        }
        all
    }

    fn motion(&mut self, reach: u32) {
        for _ in 0..2 {
            let own =
                if self.lot.once_in(3) { self.lot.within(-32, 32) } else { self.lot.within(-3, 3) };
            // (Beside fields a motion can be foretold that is farther than any may go, and goes round then: not so in `FFmpeg` 8.0.1 if it is
            // as foretold.)
            let own = if own == 0 && self.asked.has_fields { 1 } else { own };
            self.row(books().motions[&(own as i8)]);
            if own != 0 && reach > 1 {
                let rest = self.lot.below(1 << (reach - 1));
                self.out.put(rest, reach - 1);
            }
        }
    }

    fn change_scale(&mut self) {
        let which = self.lot.below(4);
        self.out.put(which, 2);
        self.scale = (self.scale + [-1, -2, 1, 2][which as usize]).clamp(1, 31);
    }

    /// The first number of a block.
    fn first(&mut self, block: usize) {
        // (Small, so that their sum stays between black and white, as all films' does: beyond that decoders differ. The finer the scale, the larger.)
        let most = (12 / self.scale).max(2);
        let own = self.lot.within(-most, most);
        let size = own.unsigned_abs().checked_ilog2().map_or(0, |own| own + 1);
        self.row(books().sizes[usize::from(block > 3)][&(size as i8)]);
        if size > 0 {
            self.row(size_of(own, size));
        }
        if size > 8 {
            self.out.put(1, 1);
        }
    }

    /// The numbers of a block from some place on.
    fn block(&mut self, is_intra: bool, start: u32) {
        let mut at = start;
        // (With weights, and foretold from blocks beside them, large ones add up to more than there may be, and `FFmpeg` 8.0.1 does not
        // stop there.)
        let most = if is_intra && self.asked.weights > 0 { 40 } else { 160 };
        let most = (most / self.scale).max(2);
        loop {
            let run = if self.lot.once_in(3) { self.lot.below(12) } else { 0 };
            let run = if at + run > 62 { 0 } else { run };
            at += run + 1;
            let is_last = at > 62 || self.lot.once_in(6);
            let largest = if self.lot.once_in(4) { most } else { 3.min(most) };
            // (The first of all is how bright it is: see [`Self::first`].)
            let largest = if is_intra && at == 1 { (12 / self.scale).max(2) } else { largest };
            let level = self.lot.within(1, largest);
            let is_less = self.lot.once_in(2);
            self.step(is_intra, (is_last, run as u8, level), is_less);
            if is_last {
                return;
            }
        }
    }

    fn step(&mut self, is_intra: bool, (is_last, run, level): (bool, u8, i32), is_less: bool) {
        let which = usize::from(is_intra);
        let small = u8::try_from(level).ok();
        if self.asked.is_two_way && self.kind != 'B' {
            let row = small.and_then(|own| books().two_way[which].get(&(is_last, run, own)));
            if let Some(row) = row {
                self.row(*row);
            } else {
                self.out.put(1, 5);
                self.out.flag(is_last);
                self.out.put(run.into(), 6);
                self.out.put(1, 1);
                self.out.put(level as u32, 11);
                self.out.put(0b1_0000, 5);
            }
            self.out.flag(is_less);
            return;
        }
        let table = &books().steps[which];
        let more: &More = if is_intra { &INTRA_MORE } else { &INTER_MORE };
        let last = usize::from(is_last);
        let small = small.unwrap_or(0);
        if let Some(row) = table.get(&(is_last, run, small)) {
            self.row(*row);
            self.out.flag(is_less);
            return;
        }
        self.out.put(0b11, 7);
        let less = small.wrapping_sub(more.level[last][usize::from(run)]);
        let fewer = run.wrapping_sub(more.run[last][usize::from(small.min(63))]);
        if let Some(row) = table.get(&(is_last, run, less)).filter(|_| small > 0) {
            self.out.put(0, 1);
            self.row(*row);
            self.out.flag(is_less);
        } else if let Some(row) = table.get(&(is_last, fewer, small)).filter(|_| small > 0) {
            self.out.put(0b10, 2);
            self.row(*row);
            self.out.flag(is_less);
        } else {
            self.out.put(0b11, 2);
            self.out.flag(is_last);
            self.out.put(run.into(), 6);
            self.out.put(1, 1);
            let level = if is_less { -level } else { level };
            self.out.put(level as u32 & 0xFFF, 12);
            self.out.put(1, 1);
        }
    }

    fn blocks(&mut self, own: &Later) {
        let pattern = own.light << 2 | own.colours;
        let scale = std::mem::replace(&mut self.scale, own.scale);
        for block in 0..6 {
            let has_first = own.is_intra && own.firsts;
            if has_first && !self.asked_apart() {
                self.first(block);
            }
            if pattern >> (5 - block) & 1 == 1 {
                self.block(own.is_intra, has_first.into());
            }
        }
        self.scale = scale;
    }

    fn asked_apart(&self) -> bool {
        self.asked.is_apart && self.kind != 'B'
    }

    /// Whether pictures S and P tell a macroblock as this: 0 one motion, 1 with a scale, 2 four, 3 made of nothing else, 4 with a scale.
    fn forward(&mut self, at: usize) -> Later {
        self.was[at] = (false, false);
        if at == self.last {
            // (Not of four motions before a packet: `FFmpeg` 8.0.1 forgets the last of them, which a picture between two needs.)
            self.was[at].0 = self.kind == 'P';
            self.out.put(1, 1);
            return Later { is_skipped: true, scale: self.scale, ..Later::default() };
        }
        while self.lot.once_in(30) {
            self.out.put(0, 1);
            self.row(books().kinds[&-1]);
        }
        let is_skipped = self.lot.once_in(if self.asked.skips > 0 { self.asked.skips } else { 50 });
        self.out.flag(is_skipped);
        if is_skipped {
            self.was[at].0 = self.kind == 'P';
            return Later { is_skipped, scale: self.scale, ..Later::default() };
        }
        let kind = self.lot.below(5);
        let mut own = Later {
            is_intra: kind > 2,
            colours: self.lot.below(4),
            has_scale: kind == 1 || kind == 4,
            light: self.lot.below(16),
            ..Later::default()
        };
        self.row(books().kinds[&((kind * 4 + own.colours) as i8)]);
        let is_warped = self.kind == 'S' && kind < 2 && self.lot.once_in(2);
        if self.kind == 'S' && kind < 2 {
            self.out.flag(is_warped);
        }
        if !self.asked_apart() {
            own.firsts = own.is_intra && self.scale < self.until;
            self.rest(&own);
            own.scale = self.scale;
        }
        let mut times = if kind == 2 { 4 } else { 1 };
        if self.asked.has_fields {
            if own.is_intra || own.light + own.colours > 0 {
                let by_field = self.lot.once_in(2);
                self.out.flag(by_field);
            }
            if kind < 2 && !is_warped {
                let has_fields = self.lot.once_in(2);
                self.out.flag(has_fields);
                if has_fields {
                    let refs = self.lot.below(4);
                    self.out.put(refs, 2);
                    self.was[at].1 = true;
                    times = 2;
                }
            }
        }
        if !own.is_intra && !is_warped {
            for _ in 0..times {
                self.motion(self.reach[0]);
            }
        }
        own
    }

    /// Which blocks of brightness there are, and the scale.
    fn rest(&mut self, own: &Later) {
        if own.is_intra {
            let has_edges = self.lot.once_in(2);
            self.out.flag(has_edges);
        }
        let light = if own.is_intra { own.light } else { own.light ^ 15 };
        self.row(books().patterns[&(light as i8)]);
        if own.has_scale {
            self.change_scale();
        }
    }

    fn alone(&mut self) -> Later {
        while self.lot.once_in(30) {
            self.row(books().kinds_intra[&-1]);
        }
        let mut own = Later {
            is_intra: true,
            colours: self.lot.below(4),
            has_scale: self.lot.once_in(4),
            light: self.lot.below(16),
            firsts: self.scale < self.until,
            ..Later::default()
        };
        let kind = if own.has_scale { 16 } else { 12 };
        self.row(books().kinds_intra[&(kind + own.colours as i8)]);
        if self.asked_apart() {
            if own.has_scale {
                self.change_scale();
            }
            if own.firsts {
                (0..6).for_each(|block| self.first(block));
            }
        } else {
            self.rest(&own);
            if self.asked.has_fields {
                let by_field = self.lot.once_in(2);
                self.out.flag(by_field);
            }
        }
        own.scale = self.scale;
        own
    }

    fn between(&mut self, at: usize) {
        if self.was_forward && self.was[at].0 {
            return;
        }
        // (`FFmpeg` loses the motions of fields here.)
        let direct = !self.was[at].1;
        if direct && self.lot.once_in(if self.asked.skips > 0 { self.asked.skips } else { 50 }) {
            self.out.put(1, 1);
            return;
        }
        let kind = if direct { self.lot.below(4) } else { 1 + self.lot.below(3) };
        let pattern = if self.lot.once_in(3) { 0 } else { 1 + self.lot.below(63) };
        self.out.put(0, 1);
        self.out.flag(pattern == 0);
        self.out.put(1, kind + 1);
        if pattern > 0 {
            self.out.put(pattern, 6);
            if kind > 0 {
                let way = self.lot.below(3);
                self.row([(0, 1), (0b10, 2), (0b11, 2)][way as usize]);
                self.scale = (self.scale + [0, -2, 2][way as usize]).clamp(1, 31);
            }
        }
        let has = [kind == 1 || kind == 3, kind == 1 || kind == 2];
        let mut times = 1;
        if self.asked.has_fields {
            if pattern > 0 {
                let by_field = self.lot.once_in(2);
                self.out.flag(by_field);
            }
            if kind > 0 {
                // (With quarters `FFmpeg` 8.0.1 foretells the second motion wrong: `fields_between` has films of its own that show it.)
                let has_fields = !self.asked.is_quarter && self.lot.once_in(2);
                self.out.flag(has_fields);
                if has_fields {
                    times = 2;
                    for _ in has.iter().filter(|own| **own) {
                        let refs = self.lot.below(4);
                        self.out.put(refs, 2);
                    }
                }
            }
        }
        if kind == 0 {
            self.motion(1);
        } else {
            for (dir, _) in has.iter().enumerate().filter(|own| *own.1) {
                (0..times).for_each(|_| self.motion(self.reach[dir]));
            }
        }
        let own = Later {
            light: pattern >> 2,
            colours: pattern & 3,
            scale: self.scale,
            ..Later::default()
        };
        self.blocks(&own);
    }

    /// The head of a packet that begins with some macroblock.
    fn packet(&mut self, at: usize, all: usize) {
        self.out.fill();
        let [forward, backward] = self.reach;
        let zeros = match self.kind {
            'I' => 16,
            'B' => forward.max(backward).max(2) + 15,
            _ => forward + 15,
        };
        self.out.put(1, zeros + 1);
        self.out.put(at as u32, (all as u32 - 1).max(1).ilog2() + 1);
        self.scale = self.lot.within(1, 31);
        self.out.put(self.scale as u32, 5);
        let again = self.lot.once_in(2);
        self.out.flag(again);
        if again {
            for own in self.header_again.clone() {
                self.row(own);
            }
        }
    }

    fn all(&mut self) {
        let (width, height) = self.asked.size;
        let all = (width.div_ceil(16) * height.div_ceil(16)) as usize;
        let mut first = 0;
        while first < all {
            let mut end = all;
            if self.asked.has_packets {
                end = (first + 1 + self.lot.below(14) as usize).min(all);
            }
            if first > 0 {
                self.packet(first, all);
            }
            self.last = if end < all { end - 1 } else { all };
            if self.asked_apart() {
                self.apart(first, end);
            } else {
                for at in first..end {
                    let own = match self.kind {
                        'I' => self.alone(),
                        'B' => {
                            self.between(at);
                            continue;
                        }
                        _ => self.forward(at),
                    };
                    if !own.is_skipped {
                        self.blocks(&own);
                    }
                }
            }
            first = end;
        }
        self.out.fill();
    }

    fn apart(&mut self, first: usize, end: usize) {
        let is_alone = self.kind == 'I';
        let mut all: Vec<Later> =
            (first..end).map(|at| if is_alone { self.alone() } else { self.forward(at) }).collect();
        if is_alone {
            self.out.put(0b110_1011_0000_0000_0001, 19);
        } else {
            self.out.put(0b1_1111_0000_0000_0001, 17);
        }
        for own in all.iter_mut().filter(|own| !own.is_skipped) {
            if is_alone {
                self.rest(&Later { has_scale: false, ..*own });
            } else {
                own.firsts = own.is_intra && self.scale < self.until;
                self.rest(own);
                own.scale = self.scale;
                if own.firsts {
                    (0..6).for_each(|block| self.first(block));
                }
            }
        }
        for own in all.iter().filter(|own| !own.is_skipped) {
            self.blocks(own);
        }
    }
}

/// A number as so many bits: one less than 0 with all of them turned over.
fn size_of(own: i32, size: u32) -> Row {
    let own = if own < 0 { own + (1 << size) - 1 } else { own };
    (own as u32, size)
}

/// The pictures of a film as they are stored, each with the headers before it.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut lot = Lot::new(asked.seed);
    let (width, height) = asked.size;
    let mut was = vec![(false, false); (width.div_ceil(16) * height.div_ceil(16)) as usize];
    let mut was_forward = false;
    let mut all = Vec::new();
    let mut seen = 0;
    let kinds: Vec<char> = asked.kinds.chars().collect();
    // The second of the last picture others are made of, and of the one before.
    let mut seconds = [0, 0];
    for (at, &kind) in kinds.iter().enumerate() {
        let mut out = Out::default();
        if at == 0 {
            headers(&mut out, &asked, &mut lot);
        }
        // Those between two are stored after both, and seen before the second.
        let place = if kind == 'B' {
            seen += 1;
            seen - 1
        } else {
            let between = kinds[at + 1..].iter().take_while(|own| **own == 'B').count();
            seen = at;
            at + between
        };
        let mut again = Vec::new();
        out.start(0xB6);
        out.put("IPBS".find(if kind == 'N' { 'P' } else { kind }).unwrap() as u32, 2);
        let second = place as u32 / 25;
        let from = if kind == 'B' { seconds[1] } else { seconds[0] };
        if kind != 'B' {
            seconds = [second, seconds[0]];
        }
        for _ in from..second {
            again.push((1, 1));
        }
        again.push((0b01, 2));
        again.push((place as u32 % 25, TIME_BITS));
        again.push((1, 1));
        for &(own, bits) in &again {
            out.put(own, bits);
        }
        out.flag(kind != 'N');
        if kind == 'N' {
            out.fill();
            all.push(out.data);
            continue;
        }
        let until = if asked.is_apart { 0 } else { lot.below(8) };
        let reach = [1 + lot.below(3), 1 + lot.below(3)];
        let scale = lot.within(1, 31);
        let header = (lot.once_in(2), lot.once_in(2), lot.once_in(2));
        let mut whole = Maker {
            asked: &asked,
            lot: &mut lot,
            out,
            kind,
            scale,
            reach,
            until: [32, 13, 15, 17, 19, 21, 23, 0][until as usize],
            last: 0,
            was: &mut was,
            was_forward,
            header_again: again,
        };
        if matches!(kind, 'P' | 'S') {
            whole.out.flag(header.0);
        }
        whole.out.put(until, 3);
        if asked.has_fields {
            whole.out.flag(header.1);
            whole.out.flag(header.2);
        }
        let corners = if kind == 'S' { whole.corner() } else { Vec::new() };
        whole.header_again.push(("IPBS".find(kind).unwrap() as u32, 2));
        whole.header_again.push((until, 3));
        whole.header_again.extend(&corners);
        for own in corners {
            whole.row(own);
        }
        whole.out.put(scale as u32, 5);
        let vectors = match kind {
            'I' => 0,
            'B' => 2,
            _ => 1,
        };
        for reach in reach.iter().take(vectors) {
            whole.out.put(*reach, 3);
            whole.header_again.push((*reach, 3));
        }
        if kind == 'I' {
            whole.was.fill((false, false));
        }
        whole.all();
        all.push(whole.out.data);
        if kind != 'B' {
            was_forward = kind == 'P';
        }
    }
    all
}
