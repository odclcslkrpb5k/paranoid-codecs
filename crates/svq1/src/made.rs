//! Films made by lot, for tests: every kind of picture and block, by the crate's own tables.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test, of small numbers"
)]

use crate::tables::{ADDED, ALONE, CHANGE, LIGHT, MOTION};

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
}

/// How a film is made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    pub(crate) size: (u32, u32),
    /// What each picture is: `I`, `P` or `B`.
    pub(crate) kinds: &'static str,
    /// Of how many blocks one is cut, from 0 to 100; and how many have nothing.
    pub(crate) cut: u32,
    pub(crate) empty: u32,
    /// How many vectors a block has at most.
    pub(crate) vectors: u32,
    /// How far motions go beyond what is expected, in halves of samples.
    pub(crate) far: u32,
    /// Heads have more in them than they need.
    pub(crate) has_more: bool,
}

/// The plainest film with all kinds.
pub(crate) const PLAINEST: Asked = Asked {
    seed: 1,
    size: (64, 48),
    kinds: "IPPBPBBPIPBP",
    cut: 60,
    empty: 20,
    vectors: 6,
    far: 8,
    has_more: false,
};

/// Bits, the first the highest of its byte.
#[derive(Default)]
struct Out {
    own: Vec<u8>,
    used: usize,
}

impl Out {
    fn put(&mut self, own: u32, count: u32) {
        for at in (0..count).rev() {
            if self.used.is_multiple_of(8) {
                self.own.push(0);
            }
            let last = self.own.len() - 1;
            self.own[last] |= ((own >> at & 1) as u8) << (7 - self.used % 8);
            self.used += 1;
        }
    }

    /// The code of a number in a table where each goes on to where the next begins; `first` is where the first does, of 24 bits.
    fn code(&mut self, table: &[(u8, i16)], first: u32, wanted: i16) {
        let mut start = first;
        for (long, own) in table {
            if *own == wanted {
                return self.put(start >> (24 - long), (*long).into());
            }
            start += 1 << (24 - long);
        }
    }

    /// A tree of blocks, each size after the larger one.
    fn blocks(&mut self, lot: &mut Lot, asked: Asked, is_added: bool) {
        let mut count = 1;
        for size in (0..6usize).rev() {
            let mut more = 0;
            for _ in 0..count {
                if size > 0 {
                    let is_cut = lot.below(100) < asked.cut;
                    self.put(is_cut.into(), 1);
                    if is_cut {
                        more += 2;
                        continue;
                    }
                }
                let most = if size < 4 { asked.vectors } else { 0 };
                let own = if lot.below(100) < asked.empty { -1 } else { lot.below(most + 1) as i8 };
                let all = if is_added { &ADDED } else { &ALONE };
                let code = all[size].iter().find(|code| code.1 > 0 && code.2 == own);
                let (bits, long, _) = *code.unwrap_or(&(0, 0, 0));
                self.put(bits.into(), long.into());
                if own < 0 {
                    continue;
                }
                if is_added {
                    let most = if lot.below(20) == 0 { 256 } else { 24 };
                    self.code(&CHANGE, 0, lot.below(2 * most) as i16 - most as i16);
                } else {
                    self.code(&LIGHT, 0, lot.below(256) as i16);
                }
                for _ in 0..own {
                    self.put(lot.below(16), 4);
                }
            }
            count = more;
        }
    }

    fn motion(&mut self, lot: &mut Lot, far: u32) {
        for _ in 0..2 {
            let own = lot.below(far + 1);
            if own == 0 {
                self.put(1, 1);
            } else {
                self.code(&MOTION, 2 << 12, own as i16);
                self.put(lot.below(2), 1);
            }
        }
    }

    fn head(&mut self, lot: &mut Lot, asked: Asked, (number, kind): (u32, char)) {
        self.put(0x20, 22);
        self.put(number & 255, 8);
        self.put(u32::from(kind != 'I') + u32::from(kind == 'B'), 2);
        if kind == 'I' {
            self.put(lot.below(32), 5);
            if asked.size == (176, 144) {
                self.put(2, 3);
            } else {
                self.put(7, 3);
                self.put(asked.size.0, 12);
                self.put(asked.size.1, 12);
            }
        }
        self.put(asked.has_more.into(), 1);
        if asked.has_more {
            self.put(lot.below(4) << 2, 4);
        }
        self.put(asked.has_more.into(), 1);
        if asked.has_more {
            self.put(lot.below(256), 8);
            for _ in 0..lot.below(4) {
                self.put(1, 1);
                self.put(lot.below(256), 8);
            }
            self.put(0, 1);
        }
    }
}

/// The samples of a film.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut lot = Lot::new(asked.seed);
    let of = |side: u32| side.div_ceil(16);
    let (wide, high) = asked.size;
    let half = (wide.div_ceil(4), high.div_ceil(4));
    let all = [of(wide) * of(high), of(half.0) * of(half.1), of(half.0) * of(half.1)];
    let mut samples = Vec::new();
    for (number, kind) in (0..).zip(asked.kinds.chars()) {
        let mut out = Out::default();
        out.head(&mut lot, asked, (number, kind));
        for _ in 0..all.iter().sum() {
            if kind == 'I' {
                out.blocks(&mut lot, asked, false);
                continue;
            }
            match lot.below(8) {
                0 => out.put(1, 1),
                1 => {
                    out.put(0, 3);
                    out.blocks(&mut lot, asked, false);
                }
                2..=4 => {
                    out.put(1, 2);
                    out.motion(&mut lot, asked.far);
                    out.blocks(&mut lot, asked, true);
                }
                _ => {
                    out.put(1, 3);
                    for _ in 0..4 {
                        out.motion(&mut lot, asked.far);
                    }
                    out.blocks(&mut lot, asked, true);
                }
            }
        }
        // (Real films have some bytes more.)
        out.put(0, 32);
        samples.push(out.own);
    }
    samples
}
