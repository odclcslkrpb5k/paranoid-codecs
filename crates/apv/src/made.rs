//! A small encoder for tests: of arbitrary numbers of waves, by the codes of RFC 9924, 7.2.

#![expect(clippy::arithmetic_side_effects, reason = "a test, of small numbers")]

/// Bits, one after the other.
#[derive(Default)]
pub(crate) struct Writer {
    own: Vec<u8>,
    used: usize,
}

impl Writer {
    pub(crate) fn bits(&mut self, own: u32, count: u32) {
        for at in (0..count).rev() {
            if self.used.is_multiple_of(8) {
                self.own.push(0);
            }
            let bit = u8::try_from(own >> at & 1).unwrap();
            *self.own.last_mut().unwrap() |= bit << (7 - self.used % 8);
            self.used += 1;
        }
    }

    /// As figure 27 has it.
    pub(crate) fn code(&mut self, own: u32, k: u32) {
        let first = 1 << k;
        if own < first {
            self.bits(1, 1);
            self.bits(own, k);
        } else if own < 2 * first {
            self.bits(0, 2);
            self.bits(own - first, k);
        } else {
            self.bits(1, 2);
            let (mut own, mut k) = (own - 2 * first, k);
            while own >= 1 << k {
                self.bits(0, 1);
                own -= 1 << k;
                k += 1;
            }
            self.bits(1, 1);
            self.bits(own, k);
        }
    }

    pub(crate) fn end(self) -> Vec<u8> {
        self.own
    }
}

/// Numbers by lot.
pub(crate) struct Lot(pub(crate) u32);

impl Lot {
    pub(crate) fn below(&mut self, most: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (self.0 >> 8) % most
    }
}

/// How a frame is made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct How {
    pub(crate) size: (u32, u32),
    /// As the standard numbers them: 0, 2, 3 and 4.
    pub(crate) kind: u32,
    pub(crate) depth: u32,
    /// The size of tiles, in pieces of 16 samples.
    pub(crate) tile: (u32, u32),
    pub(crate) has_matrix: bool,
    /// The length of tiles is told in the header too.
    pub(crate) is_told_twice: bool,
    /// How many bytes that mean nothing each tile ends with.
    pub(crate) tail: usize,
    /// How many waves a block has about, and how much of each.
    pub(crate) waves: (u32, u32),
}

/// Blocks of waves by lot, as a tile has them for one plane.
fn blocks(lot: &mut Lot, count: u32, (few, most): (u32, u32)) -> Vec<u8> {
    let mut to = Writer::default();
    let (mut before, mut off, mut first_level) = (0i32, 20u32, 0u32);
    for _ in 0..count {
        let next =
            i32::try_from(lot.below(8 * most + 1)).unwrap() - i32::try_from(4 * most).unwrap();
        let by = next - before;
        to.code(by.unsigned_abs(), (off >> 1).min(5));
        if by != 0 {
            to.bits(u32::from(by < 0), 1);
        }
        (before, off) = (next, by.unsigned_abs());
        let (mut at, mut run, mut level, mut is_first) = (1, 0u32, first_level, true);
        let here = if few == 0 { 0 } else { lot.below(2 * few + 1) };
        for left in (0..here).rev() {
            let next = lot.below(((64 - at) / (left + 1)).max(1)).min(63 - at);
            to.code(next, (run >> 2).min(2));
            run = next;
            let own = lot.below(most) + 1;
            to.code(own - 1, (level >> 2).min(4));
            to.bits(lot.below(2), 1);
            level = own;
            if is_first {
                (first_level, is_first) = (own, false);
            }
            at += run + 1;
            if at == 64 {
                break;
            }
        }
        if at < 64 {
            to.code(64 - at, (run >> 2).min(2));
        }
    }
    to.end()
}

/// A frame of numbers by lot, as a unit has it after its first four bytes.
pub(crate) fn frame(lot: &mut Lot, how: How) -> Vec<u8> {
    let planes = if how.kind == 0 { 1 } else { how.kind.max(3) };
    let pieces = (how.size.0.div_ceil(16), how.size.1.div_ceil(16));
    let (across, down) = (pieces.0.div_ceil(how.tile.0), pieces.1.div_ceil(how.tile.1));
    let mut tiles = Vec::new();
    for number in 0..across * down {
        let wide = (pieces.0 - number % across * how.tile.0).min(how.tile.0);
        let high = (pieces.1 - number / across * how.tile.1).min(how.tile.1);
        let parts: Vec<Vec<u8>> = (0..planes)
            .map(|plane| {
                let each = if plane > 0 && how.kind == 2 { 2 } else { 4 };
                blocks(lot, wide * high * each, how.waves)
            })
            .collect();
        let head = 4 + 5 * planes + 1;
        let mut own = Writer::default();
        own.bits(head, 16);
        own.bits(number, 16);
        for part in &parts {
            own.bits(part.len().try_into().unwrap(), 32);
        }
        for _ in 0..planes {
            own.bits(lot.below(51 + 6 * (how.depth - 8) - 20), 8);
        }
        own.bits(0, 8);
        let mut own = own.end();
        own.extend(parts.concat());
        own.extend((0..how.tail).map(|_| 0xAB));
        tiles.push(own);
    }
    let mut to = Writer::default();
    let profile = match (how.kind, how.depth) {
        (0, _) => 99,
        (2, 10) => 33,
        (2, _) => 44,
        (3, 10) => 55,
        (3, _) => 66,
        (_, 10) => 77,
        _ => 88,
    };
    for (own, bits) in [(profile, 8), (123, 8), (2, 3), (0, 5), (how.size.0, 24), (how.size.1, 24)]
    {
        to.bits(own, bits);
    }
    for (own, bits) in [(how.kind, 4), (how.depth - 8, 4), (40, 8), (0, 8), (0, 8)] {
        to.bits(own, bits);
    }
    for (own, bits) in [(1, 1), (9, 8), (16, 8), (9, 8), (1, 1)] {
        to.bits(own, bits);
    }
    to.bits(u32::from(how.has_matrix), 1);
    if how.has_matrix {
        for _ in 0..planes * 64 {
            // (Not much larger than 16: where numbers become too large, `FFmpeg` has others than the reference decoder and we.)
            to.bits(8 + lot.below(24), 8);
        }
    }
    to.bits(how.tile.0, 20);
    to.bits(how.tile.1, 20);
    to.bits(u32::from(how.is_told_twice), 1);
    if how.is_told_twice {
        for own in &tiles {
            to.bits(own.len().try_into().unwrap(), 32);
        }
    }
    to.bits(0, 8);
    let mut to = to.end();
    for own in tiles {
        to.extend(u32::try_from(own.len()).unwrap().to_be_bytes());
        to.extend(own);
    }
    to
}

/// A sample of units, with its length before it: what each is, its group, and what is in it.
pub(crate) fn sample(units: &[(u8, u16, &[u8])]) -> Vec<u8> {
    let mut own = b"aPv1".to_vec();
    for (what, group, data) in units {
        own.extend(u32::try_from(data.len() + 4).unwrap().to_be_bytes());
        own.push(*what);
        own.extend(group.to_be_bytes());
        own.push(0);
        own.extend(*data);
    }
    let mut to = u32::try_from(own.len()).unwrap().to_be_bytes().to_vec();
    to.extend(own);
    to
}
