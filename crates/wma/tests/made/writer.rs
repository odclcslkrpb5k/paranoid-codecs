//! Writes streams of WMA Pro in which all that is free is drawn by lot.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

use crate::book::{Code, END, ESCAPE};
use crate::made::{Lot, Stream};
use crate::pro_codes::{AGAIN, DENSE, FACTOR, FOUR, ONE, SPARSE, TWO};

/// What a stream is to be.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) channels: usize,
    pub(crate) speakers: u32,
    pub(crate) rate: u32,
    pub(crate) deep: u16,
    pub(crate) flags: u16,
    /// Lines of a frame: what follows from the rate and the flags.
    pub(crate) long: usize,
    pub(crate) align: usize,
    pub(crate) frames: usize,
    /// Frames in the middle can say that some of their sound is not to be heard.
    pub(crate) has_cuts: bool,
}

/// Bits that a block of a channel has at the most, about: then it ends as soon as it can.
const ENOUGH: usize = 2500;

#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn put(&mut self, own: usize, count: usize) {
        self.0.extend((0..count).rev().map(|at| own >> at & 1 == 1));
    }

    /// The code that stands for this.
    fn code(&mut self, book: &[Code], wanted: [u16; 2]) {
        let number = book.iter().position(|own| own.1 == wanted).unwrap();
        let at: u64 = book[..number].iter().map(|own| 1 << (32 - own.0)).sum();
        let long = book[number].0;
        self.put(usize::try_from(at >> (32 - long)).unwrap(), long.into());
    }
}

struct Writer<'a> {
    plan: &'a Plan,
    lot: &'a mut Lot,
    bits: Bits,
}

impl Writer<'_> {
    fn under(&mut self, count: usize) -> usize {
        usize::try_from(self.lot.next()).unwrap() % count
    }

    /// A bit that is set once in so many times.
    fn once_in(&mut self, count: usize) -> bool {
        let own = self.under(count) == 0;
        self.bits.0.push(own);
        own
    }

    fn any(&mut self, count: usize) -> usize {
        let own = usize::try_from(self.lot.next()).unwrap() & ((1 << count) - 1);
        self.bits.put(own, count);
        own
    }

    fn halved(&self) -> usize {
        usize::from(self.plan.flags >> 3 & 7)
    }

    /// Writes how a frame is divided. The sizes of each channel's blocks, by how often the longest is halved.
    fn parts(&mut self) -> Vec<Vec<usize>> {
        let (long, count, halved) = (self.plan.long, self.plan.channels, self.halved());
        let least = long >> halved;
        let mut parts = vec![Vec::new(); count];
        let mut filled = vec![0; count];
        let is_same = halved == 0 || self.once_in(3);
        let (mut some, mut at) = (count, 0);
        while at < long {
            let is_last = at == long - least;
            let mut has: Vec<bool> = filled.iter().map(|own| *own == at).collect();
            if !(is_same || some == 1 || is_last) {
                let free = has.iter().filter(|own| **own).count();
                let mut left = free;
                let mut is_any = false;
                for own in has.iter_mut().filter(|own| **own) {
                    left -= 1;
                    // (One of them at least.)
                    *own = (left == 0 && !is_any) || self.under(2) == 0;
                    is_any |= *own;
                    self.bits.0.push(*own);
                }
            }
            let size = if is_last { halved } else { self.size(long - at) };
            let own = long >> size;
            at += own;
            for channel in 0..count {
                if has[channel] {
                    parts[channel].push(size);
                    filled[channel] += own;
                } else if filled[channel] <= at {
                    if filled[channel] < at {
                        (some, at) = (0, filled[channel]);
                    }
                    some += 1;
                }
            }
        }
        parts
    }

    /// Writes how long a block is, of those that fit in here.
    fn size(&mut self, room: usize) -> usize {
        let halved = self.halved();
        let least = (0..=halved).find(|own| self.plan.long >> own <= room).unwrap();
        let own = least + self.under(halved + 1 - least);
        let width = usize::try_from(halved.ilog2()).unwrap() + 1;
        if matches!(halved, 2 | 4) {
            self.bits.0.push(own > 0);
            if own > 0 {
                self.bits.put(own - 1, width - 1);
            }
        } else {
            self.bits.put(own, width);
        }
        own
    }

    fn frame(&mut self, number: usize) {
        let (long, count) = (self.plan.long, self.plan.channels);
        let parts = self.parts();
        if count > 1 && self.once_in(4) && self.once_in(2) {
            for _ in 0..count * count {
                self.any(4);
            }
        }
        if self.plan.flags & 0x80 != 0 {
            self.any(8);
        }
        // (`FFmpeg` hands nothing on of the first: it is to be cut off.)
        let width = usize::try_from(long.ilog2()).unwrap() + 1;
        if number == 0 {
            self.bits.put(0b11, 2);
            self.bits.put(long, width);
            self.bits.put(0, 1);
        } else if !self.plan.has_cuts {
            self.bits.put(0, 1);
        } else if self.once_in(6) {
            for _ in 0..2 {
                if self.once_in(2) {
                    let own = self.under(long / 3);
                    self.bits.put(own, width);
                }
            }
        }
        let mut done = vec![0; count];
        let mut numbers = vec![0; count];
        let mut has_factors = vec![false; count];
        while let Some(at) = done.iter().copied().min().filter(|own| *own < long) {
            let first = done.iter().position(|own| *own == at).unwrap();
            let size = parts[first][numbers[first]];
            let members: Vec<usize> = (0..count)
                .filter(|own| done[*own] == at && parts[*own][numbers[*own]] == size)
                .collect();
            self.block(size, &members, &numbers, &mut has_factors);
            for own in members {
                done[own] += long >> size;
                numbers[own] += 1;
            }
        }
    }

    fn block(
        &mut self,
        size: usize,
        members: &[usize],
        numbers: &[usize],
        has_factors: &mut [bool],
    ) {
        if self.once_in(5) {
            let mut own = self.any(2);
            if own == 0 {
                let width = self.any(4).min(7);
                // (Not so many of them.)
                let end = self.bits.0.len();
                self.bits.0.truncate(end - 4);
                self.bits.put(width, 4);
                own = self.any(width) + 1;
            }
            for _ in 0..own {
                self.any(1);
            }
        }
        self.bits.put(0, 1);
        let lines = self.plan.long >> size;
        let bands = bands(lines, self.plan.rate);
        if self.plan.channels > 1 {
            self.groups(members.len(), bands);
        }
        let coded: Vec<bool> = members
            .iter()
            .map(|_| {
                let own = self.under(6) > 0;
                self.bits.0.push(own);
                own
            })
            .collect();
        if !coded.contains(&true) {
            return;
        }
        // (How many lines have codes of several.)
        let is_split = self.once_in(2);
        let mut dense = vec![lines; members.len()];
        if is_split {
            let width = usize::try_from((lines / 4).ilog2()).unwrap() + 1;
            for own in &mut dense {
                *own = self.under(lines / 4 + 1);
                self.bits.put(*own, width);
                *own *= 4;
            }
        }
        // (Not so loud, that numbers that need many bits are not beyond all measure.)
        let own = self.under(24);
        self.bits.put(32 + own, 6);
        if own == 0 {
            let own = self.under(35);
            if own >= 31 {
                self.bits.put(31, 5);
            }
            self.bits.put(own % 31, 5);
        }
        if members.len() > 1 {
            let width = self.any(3).min(4);
            let end = self.bits.0.len();
            self.bits.0.truncate(end - 3);
            self.bits.put(width, 3);
            for _ in members {
                if self.once_in(2) {
                    self.any(width);
                }
            }
        }
        for own in members {
            // (Who has none yet must be told them.)
            if numbers[*own] > 0 {
                let is_told = !has_factors[*own] || self.under(2) == 0;
                self.bits.0.push(is_told);
                if !is_told {
                    continue;
                }
            }
            self.factors(bands, has_factors[*own]);
            has_factors[*own] = true;
        }
        for (is_coded, dense) in coded.into_iter().zip(dense) {
            if is_coded {
                self.values(lines, dense, is_split);
            }
        }
    }

    fn groups(&mut self, count: usize, bands: usize) {
        self.bits.put(0, 1);
        let mut left = count;
        let mut groups = 0;
        while left > 0 && groups < count {
            let mut own = left;
            if left > 2 {
                own = 0;
                for _ in 0..left {
                    own += usize::from(self.once_in(2));
                }
            }
            left -= own;
            groups += 1;
            let is_joined = match own {
                0 | 1 => false,
                2 => {
                    // (A one is followed by a second bit, which is 0 in all that was ever seen.)
                    let is_joined = self.under(3) > 0;
                    self.bits.put(if is_joined { 0 } else { 0b10 }, if is_joined { 1 } else { 2 });
                    is_joined
                }
                _ => {
                    let is_joined = self.under(4) > 0;
                    self.bits.0.push(is_joined);
                    if is_joined {
                        // (`FFmpeg` has no fixed way for more than six.)
                        let is_turned = own > 6 || self.under(2) == 0;
                        self.bits.0.push(is_turned);
                        if is_turned {
                            for _ in 0..own * (own - 1) / 2 {
                                self.any(6);
                            }
                            self.any(own);
                        }
                    }
                    is_joined
                }
            };
            if is_joined && !self.once_in(2) {
                for _ in 0..bands {
                    self.any(1);
                }
            }
        }
    }

    fn factors(&mut self, bands: usize, is_again: bool) {
        if !is_again {
            self.any(2);
            for _ in 0..bands {
                // (Mostly near what the last one was.)
                let own = if self.under(20) == 0 { self.under(121) } else { 50 + self.under(21) };
                self.bits.code(&FACTOR, [u16::try_from(own).unwrap(), 1]);
            }
            return;
        }
        let mut at = 0;
        while at < bands {
            let own = AGAIN[self.under(AGAIN.len())].1;
            if own == END || (own != ESCAPE && at + usize::from(own[0]) >= bands) {
                self.bits.code(&AGAIN, END);
                return;
            }
            self.bits.code(&AGAIN, own);
            if own == ESCAPE {
                self.any(8);
                let skip = self.under((bands - at).min(32));
                self.bits.put(skip, 5);
                at += skip;
            } else {
                at += usize::from(own[0]);
            }
            self.any(1);
            at += 1;
        }
    }

    /// A number that has no code, and how long it is. (Not those of more than 16 bits: beside them nothing else can be compared.)
    fn large(&mut self) -> usize {
        let is_longer = self.once_in(12);
        if is_longer {
            self.bits.put(0, 1);
        }
        self.any(if is_longer { 16 } else { 8 })
    }

    /// Four lines; how many zeros there are at the end, and whether there were too many.
    fn four(&mut self, is_enough: bool, (zeros, most): (usize, usize)) -> (usize, bool) {
        let nibble = |own: u16, by: u32| usize::from(own >> by & 15);
        let mut all = Vec::new();
        let own = if is_enough { [0, 1] } else { FOUR[self.under(FOUR.len())].1 };
        self.bits.code(&FOUR, own);
        if own == ESCAPE {
            for _ in 0..2 {
                let own = if self.under(9) == 0 { ESCAPE } else { TWO[self.under(TWO.len())].1 };
                self.bits.code(&TWO, own);
                if own == ESCAPE {
                    for _ in 0..2 {
                        let own =
                            if self.under(9) == 0 { ESCAPE } else { ONE[self.under(ONE.len())].1 };
                        self.bits.code(&ONE, own);
                        all.push(if own == ESCAPE { 100 + self.large() } else { own[0].into() });
                    }
                } else {
                    all.extend([nibble(own[0], 4), nibble(own[0], 0)]);
                }
            }
        } else {
            all.extend([12, 8, 4, 0].map(|by| nibble(own[0], by)));
        }
        let (mut zeros, mut is_over) = (zeros, false);
        for own in all {
            if own == 0 {
                zeros += 1;
                is_over |= zeros > most;
            } else {
                zeros = 0;
                self.any(1);
            }
        }
        (zeros, is_over)
    }

    fn values(&mut self, lines: usize, dense: usize, is_split: bool) {
        let from = self.bits.0.len();
        let book: &[Code] = if self.once_in(2) { &SPARSE } else { &DENSE };
        let mut at = 0;
        let (mut zeros, mut is_over) = (0, false);
        while at < dense && (is_split || !is_over) {
            let is_enough = self.bits.0.len() - from > ENOUGH;
            let own = self.four(is_enough, (zeros, lines >> 8));
            zeros = own.0;
            is_over |= own.1;
            at += 4;
        }
        while at < lines {
            let is_enough = self.bits.0.len() - from > ENOUGH * 2;
            let own = if is_enough { END } else { book[self.under(book.len())].1 };
            if own == END || (own != ESCAPE && at + usize::from(own[0]) >= lines) {
                self.bits.code(book, END);
                return;
            }
            self.bits.code(book, own);
            if own == ESCAPE {
                self.large();
                let room = lines - at;
                let width = usize::try_from(lines.ilog2()).unwrap();
                match self.under(3) {
                    1 if room > 4 => {
                        self.bits.put(0b10, 2);
                        at += self.any(2) + 1;
                    }
                    2 if room > 4 => {
                        self.bits.put(0b110, 3);
                        let own = self.under(room - 4);
                        self.bits.put(own, width);
                        at += own + 4;
                    }
                    _ => self.bits.put(0, 1),
                }
            } else {
                at += usize::from(own[0]);
            }
            self.any(1);
            at += 1;
        }
    }
}

/// How many bands a block has.
fn bands(lines: usize, rate: u32) -> usize {
    let edges = [
        100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150,
        3700, 4400, 5300, 6400, 7700, 9500, 12_000, 15_500, 20_675, 28_575, 41_375, 63_875,
    ];
    let rate = usize::try_from(rate).unwrap();
    let ends = edges.map(|own| (lines * 2 * own / rate + 2) / 4 * 4);
    let mut all: Vec<usize> =
        ends.into_iter().filter(|own| *own > 0).map(|own| own.min(lines)).collect();
    all.dedup();
    all.len()
}

/// A stream by lot.
pub(crate) fn drawn(lot: &mut Lot, plan: &Plan) -> Stream {
    let (is_told, align) = (plan.flags & 0x40 != 0, plan.align);
    let width = usize::try_from(align.ilog2()).unwrap() + 4;
    let head = 6 + width;
    let room = align * 8 - head;
    let mut packets: Vec<Vec<bool>> = vec![Vec::new()];
    // What each packet has of a frame that began before.
    let mut before = vec![0];
    for number in 0..plan.frames {
        let mut writer = Writer { plan, lot, bits: Bits::default() };
        writer.frame(number);
        let mut own = writer.bits;
        // (Something that nobody knows; where there is no length, zeros and a one.)
        if is_told {
            writer = Writer { plan, lot, bits: own };
            writer.any(1);
            own = writer.bits;
        } else {
            own.put(1, 1 + number % 5);
        }
        let count = own.0.len() + 1 + if is_told { width } else { 0 };
        assert!(count < room && count < 1 << width, "{count} bits in {room}");
        let left = room - packets.last().unwrap().len();
        // Another one begins in this packet.
        own.put(usize::from(count < left), 1);
        let mut all = Bits::default();
        if is_told {
            all.put(count, width);
        }
        all.0.extend(own.0);
        let (now, later) = all.0.split_at(left.min(count));
        packets.last_mut().unwrap().extend(now);
        if count >= left {
            before.push(later.len());
            packets.push(later.to_vec());
        }
    }
    let mut data = Vec::new();
    for (number, (own, before)) in packets.iter().zip(before).enumerate() {
        let mut bits = Bits::default();
        bits.put(number % 16, 4);
        bits.put(0, 2);
        bits.put(before, width);
        bits.0.extend(own);
        bits.0.resize(align * 8, false);
        data.extend(
            bits.0
                .as_chunks::<8>()
                .0
                .iter()
                .map(|own| own.iter().fold(0u8, |all, own| all << 1 | u8::from(*own))),
        );
    }
    let mut extra = vec![0; 18];
    extra[..2].copy_from_slice(&plan.deep.to_le_bytes());
    extra[2..6].copy_from_slice(&plan.speakers.to_le_bytes());
    extra[14..16].copy_from_slice(&plan.flags.to_le_bytes());
    Stream {
        tag: paranoid_wma::PRO,
        channels: plan.channels,
        rate: plan.rate,
        bytes: 24_000,
        align,
        extra,
        data,
    }
}
