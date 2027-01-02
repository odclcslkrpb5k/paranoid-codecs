//! An image made to be slow: many parts, whose codes lie all over the memory.

/// Bits, the lowest first.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    held: u64,
    count: u32,
}

impl Writer {
    fn put(&mut self, value: u32, count: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// A code for `all` symbols, of which the first have these lengths. (The lengths 8 and 1 to 10 are themselves
    /// coded: the code of each has 3 or 4 bits.)
    fn code(&mut self, lengths: &[usize], all: usize) {
        /// Symbols of the code for lengths: the lengths 1 to 10, and 18 for a run of zeros.
        const USED: [usize; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 18];
        /// The order in which the lengths of that code stand (RFC 9649, 3.7.2.1.2).
        const ORDER: [usize; 19] =
            [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        // Five of three bits and six of four fill a code.
        let bits_of = |place: usize| if place < 5 { 3u32 } else { 4 };
        self.put(0, 1);
        self.put(15, 4);
        for symbol in ORDER {
            self.put(USED.iter().position(|&u| u == symbol).map_or(0, bits_of), 3);
        }
        self.put(0, 1);
        let mut say = |length: usize| {
            let place = USED.iter().position(|&u| u == length).unwrap() as u32;
            let (code, bits) = if place < 5 { (place, 3) } else { (10 + place - 5, 4) };
            self.put(code.reverse_bits() >> (32 - bits), bits);
        };
        for &length in lengths {
            say(length);
        }
        let mut left = all - lengths.len();
        while left > 0 {
            // (Runs are of 11 to 138; what is left must not be less than 11.)
            let run = if left > 138 { left.min(138).min(left - 11) } else { left };
            let (code, bits) = (15u32, 4);
            self.put(code, bits);
            self.put(run as u32 - 11, 7);
            left -= run;
        }
    }

    /// A code of one symbol, 0.
    fn one(&mut self) {
        self.put(0b0001, 4);
    }
}

/// An image of `side` by `side` whose every 4 by 4 pixels have codes of their own, out of so many, each with four tables
/// of 1024 entries, one as likely as another.
pub(crate) fn scattered(side: u32, groups: u32) -> Vec<u8> {
    let mut noise = 0x9E37_79B9u32;
    let mut next = || {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        noise >> 8
    };
    let mut w = Writer::default();
    w.put(0x2F, 8);
    w.put((side - 1) | (side - 1) << 14, 28);
    // Version, no transform, no cache of colours; but parts, of 4 by 4.
    w.put(0, 4);
    w.put(0, 2);
    w.put(1, 1);
    w.put(0, 3);
    // Their image: no cache; green and red of 8 bits each, the rest nothing.
    w.put(0, 1);
    w.code(&[8; 256], 280);
    w.code(&[8; 256], 256);
    (0..3).for_each(|_| w.one());
    for i in 0..(side / 4).pow(2) {
        // (The last group must be named, as the greatest says how many there are.)
        let group = if i == 0 { groups - 1 } else { next() % groups };
        w.put((group & 0xFF).reverse_bits() >> 24, 8);
        w.put((group >> 8).reverse_bits() >> 24, 8);
    }
    for _ in 0..groups {
        let lengths = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10];
        for all in [280, 256, 256, 256] {
            w.code(&lengths, all);
        }
        w.one();
    }
    // Any bits are pixels: some 8 each, and enough for 10 in each of four colours.
    (0..side * side / 4 * 5).for_each(|_| w.put(next() & 0xFFFF, 16));
    w.out.resize(w.out.len().next_multiple_of(2), 0);
    let mut file = b"RIFF".to_vec();
    file.extend((w.out.len() as u32 + 12).to_le_bytes());
    file.extend(b"WEBPVP8L");
    file.extend((w.out.len() as u32).to_le_bytes());
    file.extend(w.out);
    file
}
