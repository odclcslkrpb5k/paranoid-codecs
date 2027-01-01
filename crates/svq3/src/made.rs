//! A small encoder for tests: pictures drawn by lot, of every kind of macroblock there is. It knows what can be told, and not what comes of it.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test, of small numbers"
)]

use crate::tables::{COLOURS, Codes, FINE, FINE_BELOW, PAIRS, PATTERNS, PLAIN};

/// What a film is to be like.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    pub(crate) size: (u32, u32),
    /// What each picture is, as they are stored: `I`, `P` or `B`.
    pub(crate) kinds: &'static str,
    /// Whether motions may be in halves, and in thirds.
    pub(crate) fine: (bool, bool),
    /// Macroblocks may say that the scale changes.
    pub(crate) has_scales: bool,
    pub(crate) is_protected: bool,
    /// How many macroblocks a piece has at most; and whether each says where it begins.
    pub(crate) piece: (u32, bool),
    /// Parts of macroblocks may be 4 samples wide.
    pub(crate) has_narrow: bool,
    /// How many numbers a block has at most, and below what their codes are.
    pub(crate) numbers: (u32, u32),
}

/// One with everything there is, but for what only some have.
pub(crate) const PLAINEST: Asked = Asked {
    seed: 1,
    size: (64, 48),
    kinds: "IPBBPBPIBBPP",
    fine: (true, true),
    has_scales: true,
    is_protected: false,
    piece: (1000, false),
    has_narrow: false,
    numbers: (5, 40),
};

/// Numbers drawn by lot, always the same for a seed.
#[derive(Debug)]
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
}

/// Bits, the first the highest of its byte.
#[derive(Debug, Default)]
struct Out {
    data: Vec<u8>,
    /// How many of the last byte are taken; none if it is full.
    taken: u32,
}

impl Out {
    fn put(&mut self, value: u32, bits: u32) {
        for at in (0..bits).rev() {
            if self.taken == 0 {
                self.data.push(0);
            }
            *self.data.last_mut().unwrap() |= ((value >> at & 1) as u8) << (7 - self.taken);
            self.taken = (self.taken + 1) % 8;
        }
    }

    /// A number from 0 on, as noughts and bits by turns.
    fn woven(&mut self, own: u32) {
        let own = own + 1;
        for at in (0..own.ilog2()).rev() {
            self.put(0, 1);
            self.put(own >> at, 1);
        }
        self.put(1, 1);
    }

    /// One that can be less than 0.
    fn signed(&mut self, own: i32) {
        self.woven(if own > 0 { own.unsigned_abs() * 2 - 1 } else { own.unsigned_abs() * 2 });
    }
}

/// Writes macroblocks.
struct Maker<'a> {
    asked: Asked,
    lot: &'a mut Lot,
    out: Out,
    kind: char,
    scale: i32,
}

impl Maker<'_> {
    /// Some numbers for places `from` to `end`, and that there are no more.
    fn numbers(&mut self, codes: &Codes, from: u32, end: u32) {
        let (most, below) = self.asked.numbers;
        let mut at = from;
        for _ in 0..self.lot.below(most + 1) {
            let own = 1 + self.lot.below(below);
            let code = own.div_ceil(2);
            let noughts = codes
                .first
                .get(code as usize)
                .map_or(code & ((1 << codes.low) - 1), |own| own.0.into());
            if at + noughts < end {
                self.out.woven(own);
                at += noughts + 1;
            }
        }
        self.out.woven(0);
    }

    fn other_scale(&mut self) {
        let to = (self.scale + self.lot.below(7).cast_signed() - 3).clamp(0, 31);
        // (Rarely to any.)
        let to = if self.lot.below(40) == 0 { self.lot.below(32).cast_signed() } else { to };
        self.out.signed(to - self.scale);
        self.scale = to;
    }

    fn colours(&mut self, has: u32) {
        if has > 0 {
            self.numbers(&COLOURS, 0, 4);
            self.numbers(&COLOURS, 0, 4);
        }
        if has == 2 {
            for _ in 0..8 {
                self.numbers(&PLAIN, 1, 16);
            }
        }
    }

    /// Which blocks have numbers, and these.
    fn pattern(&mut self, is_moved: bool) {
        let own = self.lot.below(48);
        self.out.woven(own);
        let own = u32::from(PATTERNS[usize::from(is_moved)][own as usize]);
        if own > 0 && self.asked.has_scales && self.kind != 'I' {
            self.other_scale();
        }
        for block in 0..16 {
            if own >> (block / 4) & 1 == 0 {
                continue;
            }
            if !is_moved && self.scale < i32::from(FINE_BELOW) {
                self.numbers(&FINE, 0, 8);
                self.numbers(&FINE, 0, 8);
            } else {
                self.numbers(&PLAIN, 0, 16);
            }
        }
        self.colours(own >> 4);
    }

    /// One made of what is beside it; whether there is anything on its left, and above.
    fn alone(&mut self, before: u32, has: (bool, bool)) {
        if self.lot.below(2) == 0 {
            self.out.woven(before);
            for pair in 0..8 {
                // (The upper two blocks of each quarter, and the lower two.)
                let left = has.0 || pair / 2 % 2 == 1;
                let above = has.1 || pair % 2 == 1 || pair >= 4;
                let most = |left: bool| match (left, above) {
                    (false, false) => 0,
                    (true, true) => 4,
                    _ => 1,
                };
                let own = loop {
                    let own = self.lot.below(25);
                    let (first, second) = PAIRS[own as usize];
                    if first <= most(left) && second <= most(true) {
                        break own;
                    }
                };
                self.out.woven(own);
            }
            self.pattern(false);
            return;
        }
        let way = loop {
            let way = self.lot.below(4);
            if (way != 1 || has.1) && (way != 2 || has.0) && (way != 3 || has.0 && has.1) {
                break way;
            }
        };
        let (colours, has_more) = (self.lot.below(3), self.lot.below(2));
        self.out.woven(before + 1 + way + colours * 4 + has_more * 12);
        if self.asked.has_scales {
            self.other_scale();
        } else {
            self.out.woven(0);
        }
        self.numbers(&PLAIN, 0, 16);
        if has_more == 1 {
            for _ in 0..16 {
                self.numbers(&PLAIN, 1, 16);
            }
        }
        self.colours(colours);
    }

    fn fineness(&mut self) {
        let (halves, thirds) = self.asked.fine;
        let is_third = self.lot.below(2) == 1;
        if thirds {
            self.out.put(u32::from(is_third != halves), 1);
        }
        if halves && !(thirds && is_third) {
            self.out.put(self.lot.below(2), 1);
        }
    }

    fn motion(&mut self) {
        for _ in 0..2 {
            // (Rarely far out of the picture.)
            let most = if self.lot.below(30) == 0 { 300 } else { 6 };
            let own = self.lot.below(2 * most + 1).cast_signed() - most.cast_signed();
            self.out.signed(own);
        }
    }

    fn macroblock(&mut self, has: (bool, bool)) {
        let others = match self.kind {
            'I' => 0,
            'P' => 8,
            _ => 4,
        };
        if others == 0 || self.lot.below(6) == 0 {
            return self.alone(others, has);
        }
        let own = loop {
            let own = self.lot.below(others);
            if others == 4 || self.asked.has_narrow || (own != 5 && own != 7) {
                break own;
            }
        };
        self.out.woven(own);
        let many = match (others, own) {
            (_, 0) => 0,
            (8, _) => [1, 1, 2, 2, 4, 8, 8, 16][own as usize],
            _ => own.count_ones(),
        };
        if own == 0 && others == 8 {
            return;
        }
        if own > 0 {
            self.fineness();
        }
        for _ in 0..many {
            self.motion();
        }
        self.pattern(true);
    }
}

/// The remainder that CCITT's 16 bit polynomial leaves.
fn remainder(data: &[u8]) -> u16 {
    let mut sum = 0u16;
    for bit in data.iter().flat_map(|own| (0..8).rev().map(move |at| own >> at & 1)) {
        let is_over = (sum >> 15 == 1) != (bit == 1);
        sum = sum << 1 ^ if is_over { 0x1021 } else { 0 };
    }
    sum
}

/// What a protected film has as its mark.
fn mark() -> Vec<u8> {
    (0..1000u32).map(|own| (own * 7 % 251) as u8).collect()
}

/// What is said of a film once.
pub(crate) fn said(asked: Asked) -> Vec<u8> {
    let mut out = Out::default();
    if asked.size == (320, 240) {
        out.put(6, 3);
    } else {
        out.put(7, 3);
        out.put(asked.size.0, 12);
        out.put(asked.size.1, 12);
    }
    out.put(asked.fine.0.into(), 1);
    out.put(asked.fine.1.into(), 1);
    out.put(0b0011, 4);
    out.put(u32::from(!asked.kinds.contains('B')), 1);
    out.put(0, 1);
    // (Two bytes that nobody needs.)
    for _ in 0..2 {
        out.put(1, 1);
        out.put(0xA5, 8);
    }
    out.put(0, 1);
    out.put(asked.is_protected.into(), 1);
    if asked.is_protected {
        for own in [25, 20, 3] {
            out.woven(own);
        }
        out.put(0x155, 10);
        out.woven(9);
        // (Stored, and not packed.)
        let mark = mark();
        let long = (mark.len() as u16).to_le_bytes();
        out.data.extend([0x78, 1, 1]);
        out.data.extend(long);
        out.data.extend(long.map(|own| !own));
        let (mut a, mut b) = (1u32, 0u32);
        for own in &mark {
            a = (a + u32::from(*own)) % 65521;
            b = (b + a) % 65521;
        }
        out.data.extend(mark);
        out.data.extend((b << 16 | a).to_be_bytes());
    }
    let mut all = b"SEQH".to_vec();
    all.extend((out.data.len() as u32).to_be_bytes());
    all.extend(out.data);
    all
}

/// Bits of a piece as they are stored.
fn stored(lot: &mut Lot, asked: Asked, mut own: Vec<u8>) -> Vec<u8> {
    if asked.is_protected {
        let key = remainder(&mark()).to_le_bytes();
        for (at, own) in own.iter_mut().skip(1).take(4).enumerate() {
            *own ^= key[at % 2];
        }
    }
    own.resize(own.len().max(2), 0);
    let least = match own.len() {
        0..=0xFF => 1,
        0x100..=0xFFFF => 2,
        _ => 3,
    };
    let many = least + lot.below(4 - least as u32) as usize;
    let long = (own.len() as u32).to_be_bytes();
    let mut all = vec![(many as u8) << 5 | if asked.piece.1 { 2 } else { 1 }];
    all.extend(&long[4 - many..]);
    all.extend(&own[many - 1..]);
    all.extend(&own[..many - 1]);
    all
}

/// The head of a piece that begins with macroblock `first`.
fn head(lot: &mut Lot, asked: Asked, kind: char, (first, number, scale): (u32, u32, u32)) -> Out {
    let mut out = Out::default();
    out.woven(match kind {
        'I' => 2,
        'P' => 0,
        _ => 1,
    });
    if asked.piece.1 {
        out.put(first, (32 - (blocks(asked) - 1).leading_zeros()).max(6));
    } else {
        out.put(0, 1);
    }
    out.put(number % 256, 8);
    out.put(scale, 5);
    out.put(asked.has_scales.into(), 1);
    out.put(0, if asked.is_protected { 5 } else { 4 });
    if lot.below(2) == 0 {
        // (A byte that nobody needs.)
        out.put(1, 1);
        out.put(0xC3, 8);
    }
    out.put(0, 1);
    out
}

fn blocks(asked: Asked) -> u32 {
    asked.size.0.div_ceil(16) * asked.size.1.div_ceil(16)
}

/// What each picture is, as they are stored, and its number. They begin just before numbers begin again.
fn numbered(asked: Asked) -> Vec<(char, u32)> {
    let kinds: Vec<char> = asked.kinds.chars().collect();
    let mut last = 250;
    let mut all = Vec::new();
    for (at, kind) in kinds.iter().enumerate() {
        let after = kinds[at + 1..].iter().take_while(|own| **own == 'B').count() as u32;
        if *kind == 'B' {
            // (Before the last that is not.)
            all.push((*kind, last - after - 1));
        } else {
            last += after + 1;
            all.push((*kind, last));
        }
    }
    all
}

/// A film whose pictures are each so many pieces, all from the first macroblock on and with these bytes after their head.
pub(crate) fn filled(asked: Asked, bytes: &[u8], count: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut lot = Lot::new(asked.seed);
    let mut samples = Vec::new();
    for (kind, number) in numbered(asked) {
        let mut own = head(&mut lot, asked, kind, (0, number, 12)).data;
        own.extend(bytes);
        samples.push(stored(&mut lot, asked, own).repeat(count));
    }
    (said(asked), samples)
}

/// A film: what is said of it, and its samples.
pub(crate) fn film(asked: Asked) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut lot = Lot::new(asked.seed);
    let (across, all) = (asked.size.0.div_ceil(16), blocks(asked));
    let mut samples = Vec::new();
    for (kind, number) in numbered(asked) {
        let mut sample = Vec::new();
        let mut first = 0;
        while first < all {
            let scale = lot.below(32);
            let out = head(&mut lot, asked, kind, (first, number, scale));
            let end = (first + 1 + lot.below(asked.piece.0)).min(all);
            let end = if asked.piece.0 > all { all } else { end };
            let mut maker = Maker { asked, lot: &mut lot, out, kind, scale: scale.cast_signed() };
            for at in first..end {
                let since = at - first;
                maker.macroblock((at % across > 0 && since > 0, since >= across));
            }
            let own = maker.out.data;
            sample.extend(stored(&mut lot, asked, own));
            first = end;
        }
        samples.push(sample);
    }
    (said(asked), samples)
}
