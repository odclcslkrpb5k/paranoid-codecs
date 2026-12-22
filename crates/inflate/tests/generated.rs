//! Deflate streams from a generator of our own, for what no encoder writes: every length and
//! distance beside codes of every length, at the edges of what the fast loop holds buffered.
//! (Mutation testing, 2026-12-21: with `miniz_oxide`'s streams alone, the fast loop could have run
//! short of bits, or read the wrong extra bits, unseen.)
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: a generator of streams, where a failure is a test failure"
)]

use paranoid_inflate::inflate;

/// More than any stream here decodes to.
const BIG: usize = 1 << 24;

/// A generator of deflate streams of its own (RFC 1951), for what no encoder writes: codes of
/// every length to 15 bits on any symbol, every length and distance with any extra bits. It knows
/// the output it means, so the decoder is checked against that, and `miniz_oxide` as well.
struct Writer {
    out: Vec<u8>,
    acc: u64,
    n: u32,
    state: u64,
    /// The bytes the stream stands for.
    means: Vec<u8>,
}

impl Writer {
    fn new(seed: u64) -> Self {
        Self { out: vec![], acc: 0, n: 0, state: seed * 2 + 1, means: vec![] }
    }

    /// A number below `n` (xorshift64*).
    fn below(&mut self, n: usize) -> usize {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        (self.state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }

    /// `bits` bits of `v`, least significant first.
    fn put(&mut self, v: usize, bits: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// A complete code over `symbols` symbols of `alphabet` (of which `must` is one), no code
    /// longer than `longest`; the deepest leaves split first when `deep`, any otherwise.
    fn lengths(
        &mut self,
        alphabet: usize,
        symbols: usize,
        longest: u8,
        deep: bool,
        must: Option<usize>,
    ) -> Vec<u8> {
        let mut leaves = vec![1u8, 1];
        while leaves.len() < symbols {
            let open: Vec<usize> = (0..leaves.len()).filter(|&i| leaves[i] < longest).collect();
            if open.is_empty() {
                break;
            }
            let at = if deep {
                *open.iter().max_by_key(|&&i| leaves[i]).unwrap()
            } else {
                open[self.below(open.len())]
            };
            leaves[at] += 1;
            leaves.push(leaves[at]);
        }
        let mut lengths = vec![0u8; alphabet];
        if let Some(must) = must {
            lengths[must] = leaves.pop().unwrap();
        }
        while let Some(len) = leaves.pop() {
            let mut at = self.below(alphabet);
            while lengths[at] != 0 {
                at = (at + 1) % alphabet;
            }
            lengths[at] = len;
        }
        lengths
    }

    /// The code of each symbol, its first bit lowest, as the stream holds it.
    fn codes(lengths: &[u8]) -> Vec<usize> {
        let mut next = [0u32; 17];
        for len in 1..=15 {
            let shorter = lengths.iter().filter(|&&l| usize::from(l) == len - 1 && l > 0).count();
            next[len] = (next[len - 1] + shorter as u32) << 1;
        }
        let mut codes = Vec::new();
        for &len in lengths {
            // `next` holds each length's first code; it moves on as they are given out.
            let code = next[usize::from(len)];
            if len > 0 {
                next[usize::from(len)] += 1;
            }
            codes.push((code.reverse_bits() >> (32 - u32::from(len.max(1)))) as usize);
        }
        codes
    }

    /// A dynamic block's header, for 286 literal/length and 30 distance code lengths.
    fn header(&mut self, last: bool, literal: &[u8], distance: &[u8]) {
        self.put(usize::from(last) | 2 << 1, 3);
        self.put(286 - 257, 5);
        self.put(30 - 1, 5);
        self.put(19 - 4, 4);
        // The code-length code: 4 bits for each length 0 to 15, none for the repeats (which come
        // first in the header's order).
        for i in 0..19 {
            self.put(if i < 3 { 0 } else { 4 }, 3);
        }
        for &len in literal.iter().chain(distance) {
            self.put(usize::from(len).reverse_bits() >> (usize::BITS - 4), 4);
        }
    }

    /// A dynamic block of up to `symbols` symbols.
    fn block(&mut self, last: bool, symbols: usize) {
        const LENGTHS: [(usize, u32); 29] = [
            (3, 0),
            (4, 0),
            (5, 0),
            (6, 0),
            (7, 0),
            (8, 0),
            (9, 0),
            (10, 0),
            (11, 1),
            (13, 1),
            (15, 1),
            (17, 1),
            (19, 2),
            (23, 2),
            (27, 2),
            (31, 2),
            (35, 3),
            (43, 3),
            (51, 3),
            (59, 3),
            (67, 4),
            (83, 4),
            (99, 4),
            (115, 4),
            (131, 5),
            (163, 5),
            (195, 5),
            (227, 5),
            (258, 0),
        ];
        // Table 3 of the specification's distances: base and extra bits, by formula.
        let distances: Vec<(usize, u32)> = (0..30usize)
            .map(|s| {
                let extra = (s / 2).saturating_sub(1) as u32;
                let base = if s < 4 { s + 1 } else { ((2 + s % 2) << extra) + 1 };
                (base, extra)
            })
            .collect();
        let (count, longest) = (2 + self.below(285), 9 + self.below(7) as u8);
        let deep = self.below(3) > 0;
        let literal = self.lengths(286, count, longest, deep, Some(256));
        let (count, longest) = (2 + self.below(29), 5 + self.below(11) as u8);
        let deep = self.below(3) > 0;
        let distance = self.lengths(30, count, longest, deep, None);
        self.header(last, &literal, &distance);
        let (literal_codes, distance_codes) = (Self::codes(&literal), Self::codes(&distance));
        let used: Vec<usize> = (0..286).filter(|&s| literal[s] > 0 && s != 256).collect();
        let far: Vec<usize> = (0..30).filter(|&s| distance[s] > 0).collect();
        // Extra bits: any, all zeros, or all ones.
        let fill = self.below(3);
        for _ in 0..symbols {
            let s = used[self.below(used.len())];
            if s < 256 {
                self.put(literal_codes[s], u32::from(literal[s]));
                self.means.push(s as u8);
                continue;
            }
            let (base, extra) = LENGTHS[s - 257];
            let d = far[self.below(far.len())];
            let (from, more) = distances[d];
            let mut pick = |bits: u32| match fill {
                0 => 0,
                1 => (1 << bits) - 1,
                _ => self.below(1 << bits),
            };
            let (length_extra, distance_extra) = (pick(extra), pick(more));
            let (length, back) = (base + length_extra, from + distance_extra);
            if back > self.means.len() {
                continue;
            }
            self.put(literal_codes[s], u32::from(literal[s]));
            self.put(length_extra, extra);
            self.put(distance_codes[d], u32::from(distance[d]));
            self.put(distance_extra, more);
            for _ in 0..length {
                self.means.push(self.means[self.means.len() - back]);
            }
        }
        self.put(literal_codes[256], u32::from(literal[256]));
    }
}

#[test]
fn streams_no_encoder_writes_inflate_to_what_they_mean() {
    for seed in 0..600u64 {
        let mut w = Writer::new(seed);
        // Something to refer back to, far enough for the longest distances now and then.
        if seed % 2 == 0 {
            for _ in 0..=seed % 12 {
                w.put(0, 3);
                let pad = (8 - w.n) % 8;
                w.put(0, pad);
                w.put(4096, 16);
                w.put(!4096 & 0xffff, 16);
                for _ in 0..4096 {
                    let byte = w.below(256);
                    w.put(byte, 8);
                    w.means.push(byte as u8);
                }
            }
        }
        let blocks = 1 + w.below(3);
        for b in 0..blocks {
            // Few symbols end the input inside the fast loop's reach; many keep it running.
            let symbols = [3, 40, 600][w.below(3)];
            w.block(b + 1 == blocks, symbols);
        }
        w.put(0, 7);
        let ours = inflate(&w.out, BIG);
        assert_eq!(ours.problem, None, "seed {seed}");
        assert!(ours.data == w.means, "seed {seed}: the output differs from what the stream means");
        assert!(miniz_oxide::inflate::decompress_to_vec(&w.out).unwrap() == w.means, "seed {seed}");
    }
}

/// A match whose extra bits, distance code and everything after it for 100 bits are zeros: extra
/// bits read wrongly then still make a length that fits, instead of one so long that the fast loop
/// leaves the match to the checked step, which hides the mistake.
#[test]
fn a_match_followed_by_nothing_but_zeros_has_its_own_length() {
    let mut w = Writer::new(1);
    let (mut literal, mut distance) = ([0u8; 286], [0u8; 30]);
    // Codes: 'A' 0; length symbol 265 (11, one extra bit) 10; 'B' 110; the end 111. Distance 1: 0.
    (literal[65], literal[265], literal[256], literal[66]) = (1, 2, 3, 3);
    (distance[0], distance[1]) = (1, 1);
    w.header(true, &literal, &distance);
    // Room enough behind and ahead for the fast loop.
    w.put(0b011, 3);
    w.put(0b01, 2);
    w.put(0, 1);
    w.put(0, 1);
    for _ in 0..100 {
        w.put(0, 1);
    }
    w.put(0b011, 3);
    w.put(0b111, 3);
    w.put(0, 7);
    // Bytes past the stream, so that whole words can be read to its end.
    w.out.extend([0; 16]);
    let expected = [&b"B".repeat(12)[..], &b"A".repeat(100), b"B"].concat();
    // The fast loop runs only with room for a whole match kept in its output.
    let ours = inflate(&w.out, BIG);
    assert_eq!((ours.data, ours.problem), (expected, None));
}
