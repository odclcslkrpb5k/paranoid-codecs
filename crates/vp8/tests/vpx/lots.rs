//! Frames made by lot: headers that say anything they can, and after them bits by chance, which is all kinds of squares, vectors and numbers, each as
//! often as the probabilities have it.

/// The arithmetic coder of RFC 6386, 7.3.
struct Bits {
    out: Vec<u8>,
    range: u32,
    bottom: u32,
    count: u32,
}

impl Bits {
    fn new() -> Self {
        Self { out: Vec::new(), range: 255, bottom: 0, count: 24 }
    }

    fn carry(&mut self) {
        for own in self.out.iter_mut().rev() {
            *own = own.wrapping_add(1);
            if *own != 0 {
                return;
            }
        }
    }

    fn put(&mut self, prob: u8, is_set: bool) {
        let split = 1 + (((self.range - 1) * u32::from(prob)) >> 8);
        if is_set {
            if self.bottom.checked_add(split).is_none() {
                self.carry();
            }
            self.bottom = self.bottom.wrapping_add(split);
            self.range -= split;
        } else {
            self.range = split;
        }
        while self.range < 128 {
            self.range *= 2;
            if self.bottom >> 31 == 1 {
                self.carry();
            }
            self.bottom <<= 1;
            self.count -= 1;
            if self.count == 0 {
                self.out.push(self.bottom.to_be_bytes()[0]);
                self.bottom &= 0xFF_FFFF;
                self.count = 8;
            }
        }
    }

    fn number(&mut self, own: u32, bits: u32) {
        for bit in (0..bits).rev() {
            self.put(128, own >> bit & 1 == 1);
        }
    }

    fn flag(&mut self, own: bool) -> bool {
        self.put(128, own);
        own
    }
}

/// Numbers by chance, always the same.
pub(crate) struct Lot(u32);

impl Lot {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed * 7919 + 1)
    }

    pub(crate) fn below(&mut self, most: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 4) % most
    }

    /// Whether something is so that is so once in as many times.
    pub(crate) fn once(&mut self, times: u32) -> bool {
        self.below(times) == 0
    }

    /// A number with a sign that is there, or not.
    fn maybe(&mut self, bits: &mut Bits, most: u32, long: u32) {
        let is_there = !self.once(3);
        if bits.flag(is_there) {
            bits.number(self.below(most), long);
            let is_below = self.once(2);
            bits.flag(is_below);
        }
    }
}

/// What films have that `libvpx` was not seen to use here.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    pub(crate) hidden: usize,
    pub(crate) old_parts: usize,
    pub(crate) later: usize,
    pub(crate) swapped: usize,
    pub(crate) passing: usize,
}

/// What a frame says of its four parts (9.3).
fn parts(lot: &mut Lot, bits: &mut Bits, seen: &mut Seen) {
    let has_parts = !lot.once(3);
    if bits.flag(has_parts) {
        let is_told = lot.once(2);
        seen.old_parts += usize::from(!is_told);
        bits.flag(is_told);
        let is_new = !lot.once(3);
        if bits.flag(is_new) {
            let is_absolute = lot.once(2);
            bits.flag(is_absolute);
            for _ in 0..4 {
                lot.maybe(bits, 128, 7);
            }
            for _ in 0..4 {
                lot.maybe(bits, 64, 6);
            }
        }
        if is_told {
            for _ in 0..3 {
                let is_there = !lot.once(4);
                if bits.flag(is_there) {
                    bits.number(lot.below(256), 8);
                }
            }
        }
    }
}

/// Which chances are given anew (13.4).
fn chances(lot: &mut Lot, bits: &mut Bits, key: bool) {
    // Chances: which are likely to change is in the specification, so that what is by chance here is the change of nearly none, or of some.
    let some = lot.below(2) * 40;
    for (at, change) in changes().into_iter().enumerate() {
        // (Three in a row that lead to large numbers are always as unlikely as can be: such numbers times a coarse step pass 16 bits, and what is then
        // is said nowhere.)
        let is_large = [3, 6, 8].contains(&(at % 11));
        let is_new = if is_large { key } else { some > 0 && lot.once(some) };
        bits.put(change, is_new);
        if is_new {
            bits.number(if is_large { 255 } else { lot.below(255) + 1 }, 8);
        }
    }
}

/// What is only said of a frame that is made of others: how likely each kind of square is, and each part of a vector (9.10, 16.2, 17.2).
fn others(lot: &mut Lot, bits: &mut Bits) {
    for _ in 0..3 {
        bits.number(lot.below(256), 8);
    }
    for count in [4, 3] {
        let is_new = lot.once(2);
        if bits.flag(is_new) {
            for _ in 0..count {
                bits.number(lot.below(256), 8);
            }
        }
    }
    for change in VECTOR_CHANGES.as_flattened() {
        let is_new = lot.once(8);
        bits.put(*change, is_new);
        if is_new {
            bits.number(lot.below(128), 7);
        }
    }
}

/// One frame of a film of this version and size, each part of which has so many bytes for every square of the frame.
pub(crate) fn frame(
    lot: &mut Lot,
    key: bool,
    version: u32,
    size: (u32, u32),
    seen: &mut Seen,
    each: u32,
) -> Vec<u8> {
    let mut bits = Bits::new();
    if key {
        // (Colours of the only kind; and whether samples have to be held.)
        bits.number(0, 1);
        bits.number(lot.below(2), 1);
    }
    parts(lot, &mut bits, seen);
    let is_simple = lot.once(4);
    bits.flag(is_simple);
    bits.number(if lot.once(5) { 0 } else { lot.below(64) }, 6);
    bits.number(lot.below(8), 3);
    let has_changes = !lot.once(3);
    if bits.flag(has_changes) {
        let is_new = !lot.once(3);
        if bits.flag(is_new) {
            for _ in 0..8 {
                lot.maybe(&mut bits, 64, 6);
            }
        }
    }
    let parts = lot.below(4);
    bits.number(parts, 2);
    bits.number(lot.below(128), 7);
    for _ in 0..5 {
        lot.maybe(&mut bits, 16, 4);
    }
    let stays = !lot.once(3);
    seen.passing += usize::from(!stays);
    if key {
        bits.flag(stays);
    } else {
        let (golden, is_other) = (lot.once(5), lot.once(5));
        bits.flag(golden);
        bits.flag(is_other);
        let to_golden = lot.below(3);
        let to_other = lot.below(3);
        if !golden {
            bits.number(to_golden, 2);
        }
        if !is_other {
            bits.number(to_other, 2);
        }
        seen.swapped += usize::from(!golden && to_golden == 2 && !is_other && to_other == 2);
        let later = [lot.once(2), lot.once(2)];
        seen.later += usize::from(later != [false; 2]);
        bits.flag(later[0]);
        bits.flag(later[1]);
        bits.flag(stays);
        let is_last = !lot.once(4);
        bits.flag(is_last);
    }
    chances(lot, &mut bits, key);
    let is_told = !lot.once(4);
    if bits.flag(is_told) {
        bits.number(lot.below(256), 8);
    }
    if !key {
        others(lot, &mut bits);
    }
    let squares = size.0.div_ceil(16) * size.1.div_ceil(16);
    // (More than all squares can need: a small block's vector is some 30 decisions.)
    for _ in 0..squares * 700 {
        let own = lot.once(2);
        bits.flag(own);
    }
    let first = bits.out;
    let shows = !lot.once(6);
    seen.hidden += usize::from(!shows);
    let tag = u32::from(!key)
        | version << 1
        | u32::from(shows) << 4
        | u32::try_from(first.len()).unwrap() << 5;
    let mut out = tag.to_le_bytes()[..3].to_vec();
    if key {
        out.extend([0x9D, 1, 0x2A]);
        let two = |own: u32| u16::try_from(own).unwrap().to_le_bytes();
        out.extend([two(size.0), two(size.1)].as_flattened());
    }
    out.extend(first);
    let long = squares * each;
    for _ in 1..1 << parts {
        out.extend(&long.to_le_bytes()[..3]);
    }
    for _ in 0..1 << parts {
        // (No coder begins with 255.)
        out.push(u8::try_from(lot.below(255)).unwrap());
        out.extend((1..long).map(|_| lot.below(256).to_le_bytes()[0]));
    }
    out
}

/// How likely each of the 1,056 chances of numbers is to be given anew, of 256 (RFC 6386, 13.4): 255 but for these, by their places in all of them.
/// (Written down here again, as a test that took them from the crate would find nothing wrong with them.)
const ODD: [(usize, u8); 158] = [
    (33, 176),
    (34, 246),
    (44, 223),
    (45, 241),
    (46, 252),
    (55, 249),
    (56, 253),
    (57, 253),
    (67, 244),
    (68, 252),
    (77, 234),
    (78, 254),
    (79, 254),
    (88, 253),
    (100, 246),
    (101, 254),
    (110, 239),
    (111, 253),
    (112, 254),
    (121, 254),
    (123, 254),
    (133, 248),
    (134, 254),
    (143, 251),
    (145, 254),
    (166, 253),
    (167, 254),
    (176, 251),
    (177, 254),
    (178, 254),
    (187, 254),
    (189, 254),
    (199, 254),
    (200, 253),
    (202, 254),
    (209, 250),
    (211, 254),
    (213, 254),
    (220, 254),
    (264, 217),
    (275, 225),
    (276, 252),
    (277, 241),
    (278, 253),
    (281, 254),
    (286, 234),
    (287, 250),
    (288, 241),
    (289, 250),
    (290, 253),
    (292, 253),
    (293, 254),
    (298, 254),
    (308, 223),
    (309, 254),
    (310, 254),
    (319, 238),
    (320, 253),
    (321, 254),
    (322, 254),
    (331, 248),
    (332, 254),
    (341, 249),
    (342, 254),
    (364, 253),
    (374, 247),
    (375, 254),
    (397, 253),
    (398, 254),
    (407, 252),
    (430, 254),
    (431, 254),
    (440, 253),
    (463, 254),
    (464, 253),
    (473, 250),
    (484, 254),
    (528, 186),
    (529, 251),
    (530, 250),
    (539, 234),
    (540, 251),
    (541, 244),
    (542, 254),
    (550, 251),
    (551, 251),
    (552, 243),
    (553, 253),
    (554, 254),
    (556, 254),
    (562, 253),
    (563, 254),
    (572, 236),
    (573, 253),
    (574, 254),
    (583, 251),
    (584, 253),
    (585, 253),
    (586, 254),
    (587, 254),
    (595, 254),
    (596, 254),
    (605, 254),
    (606, 254),
    (607, 254),
    (628, 254),
    (638, 254),
    (639, 254),
    (649, 254),
    (671, 254),
    (792, 248),
    (803, 250),
    (804, 254),
    (805, 252),
    (806, 254),
    (814, 248),
    (815, 254),
    (816, 249),
    (817, 253),
    (826, 253),
    (827, 253),
    (836, 246),
    (837, 253),
    (838, 253),
    (847, 252),
    (848, 254),
    (849, 251),
    (850, 254),
    (851, 254),
    (859, 254),
    (860, 252),
    (869, 248),
    (870, 254),
    (871, 253),
    (880, 253),
    (882, 254),
    (883, 254),
    (892, 251),
    (893, 254),
    (902, 245),
    (903, 251),
    (904, 254),
    (913, 253),
    (914, 253),
    (915, 254),
    (925, 251),
    (926, 253),
    (935, 252),
    (936, 253),
    (937, 254),
    (947, 254),
    (958, 252),
    (968, 249),
    (970, 254),
    (981, 254),
    (992, 253),
    (1001, 250),
    (1034, 254),
];

fn changes() -> [u8; 1056] {
    let mut all = [255; 1056];
    for (at, own) in ODD {
        all[at] = own;
    }
    all
}

/// The same of vectors' (17.2).
const VECTOR_CHANGES: [[u8; 19]; 2] = [
    [237, 246, 253, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 250, 250, 252, 254, 254],
    [231, 243, 245, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 251, 251, 254, 254, 254],
];
