//! Films by lot: a frame's first bytes say which kind it is, and all that comes then is bits by lot. As each is read with how likely it is, all there can be
//! comes, and about as often as in a film.
#![allow(dead_code, reason = "each test file takes what it needs")]

/// Numbers by lot, the same each time.
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, most: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % most
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Kind {
    /// 6, 7 or 8.
    pub(crate) version: u8,
    /// It has no smoothing, and its numbers are always apart.
    pub(crate) is_simple: bool,
    /// The numbers of blocks are on their own.
    pub(crate) is_apart: bool,
    /// Its squares may have rows of two fields.
    pub(crate) has_fields: bool,
    /// How many squares there are across and down.
    pub(crate) squares: (u8, u8),
    /// The least of how fine it is, of 64.
    pub(crate) fine: usize,
    /// How many bytes there are of each part.
    pub(crate) long: usize,
}

/// Reads what a frame says at first, as sections 7.3 and 9 have it.
struct Bits<'a> {
    data: &'a [u8],
    value: u32,
    range: u32,
    left: u32,
}

impl Bits<'_> {
    fn flag(&mut self) -> bool {
        let split = 1 + (((self.range - 1) * 128) >> 8);
        let is_set = self.value >= split << 8;
        if is_set {
            self.value -= split << 8;
            self.range -= split;
        } else {
            self.range = split;
        }
        while self.range < 128 {
            (self.value, self.range, self.left) = (self.value << 1, self.range << 1, self.left - 1);
            if self.left == 0 {
                self.value |= u32::from(self.data[0]);
                (self.data, self.left) = (&self.data[1..], 8);
            }
        }
        is_set
    }

    fn number(&mut self, bits: u32) -> u32 {
        (0..bits).fold(0, |own, _| own << 1 | u32::from(self.flag()))
    }
}

/// Whether the longest vector for four samples is 0, which `FFmpeg` reads in another way; and whether numbers are codes of whole bits.
fn says(data: &[u8], is_key: bool, kind: Kind) -> (bool, bool) {
    let value = u32::from(u16::from_be_bytes([data[0], data[1]]));
    let mut bits = Bits { data: &data[2..], value, range: 255, left: 8 };
    let mut tells = !kind.is_simple;
    if is_key {
        bits.number(2);
    } else {
        bits.flag();
        if tells {
            if bits.flag() {
                bits.flag();
            }
            tells = kind.version > 7 && bits.flag();
        }
    }
    let mut is_none = false;
    if tells {
        if bits.flag() {
            bits.number(5);
            is_none = bits.number(3) == 0;
        } else {
            bits.flag();
        }
        if kind.version > 7 {
            bits.number(4);
        }
    }
    (is_none, bits.flag())
}

/// A frame. (Numbers among all else are never codes of whole bits: there would be no telling where they are.) Those with large numbers are fine: with large steps besides, sums would go past 16 bits, where `FFmpeg` is not even as itself on other processors, and no
/// encoder goes. Coarse ones have squares of all kinds and no numbers.
pub(crate) fn frame(lot: &mut Lot, is_key: bool, kind: Kind) -> Vec<u8> {
    let is_apart = kind.is_apart || kind.is_simple;
    let is_empty = is_apart && !is_key && lot.below(2) == 0;
    let least = if is_empty { 0 } else { kind.fine };
    let fine = u8::try_from(least + lot.below(64 - least)).unwrap();
    let mut own = vec![u8::from(!is_key) << 7 | fine << 1 | u8::from(kind.is_apart)];
    if is_key {
        let profile = if kind.is_simple { 0 } else { 6 };
        own.push(kind.version << 3 | profile | u8::from(kind.has_fields));
    }
    let head = own.len() + if is_key { 4 } else { 0 } + 2;
    if is_apart {
        own.extend(u16::try_from(head + kind.long).unwrap().to_be_bytes());
    }
    if is_key {
        let (wide, high) = kind.squares;
        own.extend([high, wide, high, wide]);
    }
    // (No writer begins with 255: what is read has to be below the range, and where it is not, readers differ.)
    let mut lots = |count: usize| -> Vec<u8> {
        (0..count)
            .map(|at| u8::try_from(lot.below(if at == 0 { 255 } else { 256 })).unwrap())
            .collect()
    };
    let first = loop {
        let first = lots(kind.long.max(16));
        let (is_none, is_coded) = says(&first, is_key, kind);
        if is_none || (is_coded && (is_empty || !is_apart)) {
            continue;
        }
        break first;
    };
    own.extend(&first[..kind.long]);
    if is_apart {
        own.extend(if is_empty { vec![0; kind.long] } else { lots(kind.long) });
    }
    own
}

/// A film that begins anew at each picture whose number `every` divides.
pub(crate) fn film(seed: u64, kind: Kind, count: usize, every: usize) -> Vec<Vec<u8>> {
    let mut lot = Lot(seed);
    (0..count).map(|at| frame(&mut lot, at % every == 0, kind)).collect()
}
