//! Streams that the tests make: all of it by lot, and all of it is what a decoder can be given.
#![expect(clippy::arithmetic_side_effects, reason = "tests stop where a number does not fit")]

use crate::sums;

/// Numbers by lot: those of a seed are always the same.
pub(crate) struct Lot(pub(crate) u32);

impl Lot {
    pub(crate) fn up_to(&mut self, most: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let own = (u64::from(self.0 >> 4) * (u64::from(most) + 1)) >> 28;
        u32::try_from(own).unwrap()
    }

    pub(crate) fn one_of(&mut self, count: u32) -> bool {
        self.up_to(count - 1) == 0
    }

    fn signed(&mut self, bits: u32) -> i32 {
        if bits == 0 {
            return 0;
        }
        let half = 1i64 << (bits - 1);
        let own = i64::from(self.up_to(u32::try_from(2 * half - 1).unwrap())) - half;
        i32::try_from(own).unwrap()
    }
}

/// Bits, the first of a byte being its highest.
#[derive(Clone, Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    count: usize,
}

impl Writer {
    pub(crate) fn put(&mut self, own: u32, bits: u32) {
        for bit in (0..bits).rev() {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |=
                u8::try_from(own.unbounded_shr(bit) & 1).unwrap() << (7 - self.count % 8);
            self.count += 1;
        }
    }

    fn signed(&mut self, own: i32, bits: u32) {
        self.put(own.cast_unsigned(), bits);
    }

    pub(crate) fn flag(&mut self, own: bool) {
        self.put(own.into(), 1);
    }

    fn align(&mut self, bits: usize) {
        while !self.count.is_multiple_of(bits) {
            self.put(0, 1);
        }
    }
}

fn small(own: usize) -> u32 {
    u32::try_from(own).unwrap()
}

/// What a stream says of itself.
#[derive(Clone, Debug)]
pub(crate) struct Whole {
    pub(crate) is_old: bool,
    /// The number of its rate: 0 is 48000, 1 is twice that, and 8 is 44100.
    pub(crate) rate: u32,
    /// Its channels: a number for MLP, and bits for `TrueHD`.
    pub(crate) channels: u32,
    /// The number of how many bits a sample has, of MLP.
    pub(crate) depth: u32,
    /// Which substreams are for six and for eight channels.
    pub(crate) which: u32,
    /// How many times two bytes come after the head.
    pub(crate) more: Option<u32>,
}

impl Whole {
    pub(crate) fn samples(&self) -> usize {
        40 << (self.rate & 7)
    }

    fn head(&self, parts: usize) -> Vec<u8> {
        let mut to = Writer::default();
        to.put(0xF872_6FBA | u32::from(self.is_old), 32);
        if self.is_old {
            to.put(self.depth, 4);
            to.put(self.depth, 4);
            to.put(self.rate, 4);
            to.put(15, 4);
            to.put(0, 11);
            to.put(self.channels, 5);
        } else {
            to.put(self.rate, 4);
            to.put(0, 8);
            to.put(self.channels & 31, 5);
            to.put(0, 2);
            to.put(self.channels, 13);
        }
        to.put(0xB752, 16);
        to.put(0, 32);
        to.put(0x8800, 16);
        to.put(small(parts), 4);
        to.put(0, 4);
        to.put(self.which, 8);
        to.put(0, 56);
        to.put(0, 7);
        to.flag(self.more.is_some());
        if let Some(more) = self.more {
            to.put(more, 4);
            to.put(0, 12 + 16 * more);
        }
        let sum = sums::head(&to.bytes);
        to.put(sum, 16);
        to.bytes
    }

    /// An access unit of some substreams, some with a sum.
    pub(crate) fn unit(
        &self,
        parts: &[(Vec<u8>, bool)],
        is_start: bool,
        has_more: bool,
    ) -> Vec<u8> {
        let mut table = Writer::default();
        let mut end = 0;
        let mut body = Vec::new();
        for (own, has_sum) in parts {
            body.extend_from_slice(own);
            if *has_sum {
                body.extend([sums::odd(own) ^ 0xA9, u8::try_from(sums::bytes(own)).unwrap()]);
            }
            end = body.len();
            table.flag(has_more);
            table.flag(!is_start);
            table.flag(*has_sum);
            table.put(0, 1);
            table.put(small(end / 2), 12);
            if has_more {
                table.put(0x1234, 16);
            }
        }
        assert!(end < 8192);
        let head = if is_start { self.head(parts.len()) } else { Vec::new() };
        let size = 4 + head.len() + table.bytes.len() + body.len();
        let [high, low] = u16::try_from(size / 2).unwrap().to_be_bytes();
        let mut all = vec![high, low, 0, 0];
        let odd = sums::odd(&all) ^ sums::odd(&table.bytes);
        all[0] |= ((odd >> 4 ^ odd) & 15 ^ 15) << 4;
        all.extend(head);
        all.extend(table.bytes);
        all.extend(body);
        all
    }
}

#[derive(Clone, Debug, Default)]
struct Channel {
    past: (u32, u32),
    errors: (u32, u32),
    kind: u32,
    long: u32,
    zeros: u32,
}

/// What a substream is to be.
#[expect(clippy::struct_excessive_bools, reason = "what a stream says are bits")]
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) count: usize,
    pub(crate) order: Vec<u32>,
    pub(crate) has_table: bool,
    pub(crate) has_sizes: bool,
    /// Nothing but what is told: as many bits as noise is made more by.
    pub(crate) noise_only: Option<(u32, u32)>,
    /// After a start nothing is weighed that came before it: one can begin there. (Without this it is only right for who heard that.)
    pub(crate) is_open: bool,
    is_first: bool,
    said: u32,
    block: usize,
    channels: Vec<Channel>,
    steps: Vec<bool>,
    /// How often steps and weights of each channel may still change in this unit.
    left: Vec<u32>,
}

impl Part {
    pub(crate) fn new(span: (usize, usize), count: usize, has_table: bool) -> Self {
        Self {
            first: span.0,
            last: span.1,
            count,
            order: (0..small(count)).collect(),
            has_table,
            has_sizes: false,
            noise_only: None,
            is_open: false,
            is_first: false,
            said: 0,
            block: 0,
            channels: vec![Channel::default(); 8],
            steps: Vec::new(),
            left: Vec::new(),
        }
    }

    /// Its bytes for an access unit.
    pub(crate) fn unit(&mut self, lot: &mut Lot, samples: usize, is_start: bool) -> Vec<u8> {
        let mut to = Writer::default();
        self.left = vec![1; 17];
        let mut rest = samples;
        let mut is_new = is_start;
        while rest > 0 {
            let has_settings = is_new || lot.one_of(3) || self.block > rest;
            to.flag(has_settings);
            if has_settings {
                to.flag(is_new);
                if is_new {
                    self.begin(&mut to, lot);
                }
                self.settings(&mut to, lot, rest);
            }
            self.is_first = false;
            is_new = false;
            self.numbers(&mut to, lot);
            rest -= self.block;
            to.flag(rest == 0);
        }
        to.align(16);
        to.bytes
    }

    fn begin(&mut self, to: &mut Writer, lot: &mut Lot) {
        let from = to.count;
        to.put(0x31EA >> 1, 13);
        to.flag(self.has_table);
        to.put(0, 16);
        to.put(small(self.first), 4);
        to.put(small(self.last), 4);
        to.put(small(self.count - 1), 4);
        to.put(lot.up_to(8), 4);
        to.put(self.noise_only.map_or_else(|| lot.up_to((1 << 23) - 1), |own| own.0), 23);
        to.put(0, 19);
        to.flag(self.has_sizes);
        to.put(0, 8);
        to.put(0, 16);
        self.order.iter().for_each(|own| to.put(*own, 6));
        let sum = sums::anew(&to.bytes, from, to.count);
        to.put(sum, 8);
        self.said = 0xFF;
        self.is_first = true;
        self.block = 8;
        self.steps.clear();
        for own in &mut self.channels {
            *own = Channel { long: 24, ..Channel::default() };
        }
    }

    fn settings(&mut self, to: &mut Writer, lot: &mut Lot, rest: usize) {
        if self.said & 1 != 0 {
            let own = lot.one_of(6) && self.noise_only.is_none();
            to.flag(own);
            if own {
                // (Blocks have to be of another size at the end, and channels may have to be stored otherwise.)
                self.said = lot.up_to(255) | 0x80;
                to.put(self.said, 8);
            }
        }
        let is_size = self.block > rest || lot.one_of(2) || self.noise_only.is_some();
        to.flag(is_size);
        if is_size {
            let own = 8 * (1 + usize::try_from(lot.up_to(small(rest / 8 - 1))).unwrap());
            self.block = if self.noise_only.is_some() { rest } else { own };
            to.put(small(self.block), 9);
        }
        if self.said & 0x40 != 0 {
            let own = self.left[16] > 0 && (lot.one_of(2) || self.noise_only.is_some());
            to.flag(own);
            if own {
                self.left[16] -= 1;
                self.write_steps(to, lot);
            }
        }
        if self.said & 0x20 != 0 {
            let own = lot.one_of(4) && self.noise_only.is_none();
            to.flag(own);
            if own {
                (0..self.count).for_each(|_| to.put(lot.up_to(4), 4));
            }
        }
        if self.said & 0x10 != 0 {
            let own = lot.one_of(3) && self.noise_only.is_none();
            to.flag(own);
            if own {
                for own in self.channels.iter_mut().take(self.last + 1) {
                    let most = if own.kind > 0 { own.long.min(6) } else { 6 };
                    own.zeros = lot.up_to(most);
                    to.put(own.zeros, 4);
                }
            }
        }
        for at in self.first..=self.last {
            let own = lot.one_of(2) || self.noise_only.is_some() || self.channels[at].long > 20;
            to.flag(own);
            if own {
                self.write_channel(to, lot, at);
            }
        }
    }

    fn write_steps(&mut self, to: &mut Writer, lot: &mut Lot) {
        let extra = if self.has_table { 0 } else { 2 };
        if let Some((_, more)) = self.noise_only {
            self.steps = vec![false];
            to.put(1, 4);
            to.put(0, 4);
            to.put(0, 4);
            to.flag(false);
            (0..self.count).for_each(|_| to.flag(false));
            to.put(more, 4);
            return;
        }
        self.steps = (0..lot.up_to(6)).map(|_| lot.one_of(3)).collect();
        to.put(small(self.steps.len()), 4);
        for has_bits in &self.steps {
            to.put(lot.up_to(small(self.count - 1)), 4);
            let point = lot.up_to(14);
            to.put(point, 4);
            to.flag(*has_bits);
            for _ in 0..self.count + extra {
                let own = lot.one_of(2);
                to.flag(own);
                if own {
                    to.signed(lot.signed(point + 2), point + 2);
                }
            }
            if self.has_table {
                to.put(if lot.one_of(2) { lot.up_to(12) } else { 0 }, 4);
            }
        }
    }

    fn write_channel(&mut self, to: &mut Writer, lot: &mut Lot, at: usize) {
        let own = &mut self.channels[at];
        for (bit, kind, most) in [(8, 0, 8), (4, 1, 4)] {
            if self.said & bit == 0 {
                continue;
            }
            let other = if kind == 0 { own.errors } else { own.past };
            let left = &mut self.left[at * 2 + kind];
            let is_free = self.noise_only.is_none() && !(self.is_open && self.is_first);
            let has = *left > 0 && lot.one_of(2) && is_free;
            to.flag(has);
            if !has {
                continue;
            }
            *left -= 1;
            let count = lot.up_to(most.min(8 - other.0));
            to.put(count, 4);
            if count == 0 {
                *(if kind == 0 { &mut own.past.0 } else { &mut own.errors.0 }) = 0;
                continue;
            }
            // (Both have the same point.)
            let less = if other.0 > 0 { other.1 } else { 10 + lot.up_to(5) };
            *(if kind == 0 { &mut own.past } else { &mut own.errors }) = (count, less);
            to.put(less, 4);
            let long = 1 + lot.up_to(less.min(12) - 1);
            let more = lot.up_to((16 - long).min(7).min(less.saturating_sub(long)));
            to.put(long, 5);
            to.put(more, 3);
            (0..count).for_each(|_| to.signed(lot.signed(long), long));
            let has = kind == 1 && lot.one_of(2);
            to.flag(has);
            if has {
                let long = lot.up_to(15);
                to.put(long, 4);
                to.put(lot.up_to(6), 4);
                (0..count).for_each(|_| to.signed(lot.signed(long), long));
            }
        }
        if self.said & 2 != 0 {
            let has = lot.one_of(3) || self.noise_only.is_some();
            to.flag(has);
            if has {
                to.signed(if self.noise_only.is_some() { 0 } else { lot.signed(15) }, 15);
            }
        }
        own.kind = if self.noise_only.is_some() { 0 } else { lot.up_to(3) };
        own.long = if self.noise_only.is_some() { 0 } else { own.zeros.max(1) + lot.up_to(10) };
        to.put(own.kind, 2);
        to.put(own.long, 5);
    }

    fn numbers(&self, to: &mut Writer, lot: &mut Lot) {
        let sizes = to.clone();
        if self.has_sizes {
            to.put(0, 16);
        }
        for _ in 0..self.block {
            for _ in self.steps.iter().filter(|own| **own) {
                to.put(lot.up_to(1), 1);
            }
            for own in &self.channels[self.first..=self.last] {
                if own.kind > 0 {
                    code(to, lot, own.kind);
                }
                let long = own.long.saturating_sub(own.zeros);
                if long > 0 {
                    to.put(lot.up_to((1 << long) - 1), long);
                }
            }
        }
        if self.has_sizes {
            // (How many bits there are from where the number begins.)
            let count = to.count - sizes.count;
            let own = to.clone();
            *to = sizes;
            to.put(small(count), 16);
            for at in to.count..own.count {
                to.put(u32::from(own.bytes[at / 8] >> (7 - at % 8) & 1), 1);
            }
            to.put(0, 8);
        }
    }
}

/// Writes a code of a kind, mostly one of those in the middle.
fn code(to: &mut Writer, lot: &mut Lot, kind: u32) {
    if lot.one_of(3) {
        to.put(lot.up_to(1), 2);
        to.put(1, 1 + lot.up_to(6));
    } else {
        to.put(1, 1);
        to.put(lot.up_to((1 << (3 - kind)) - 1), 3 - kind);
    }
}
