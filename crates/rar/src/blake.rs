//! `BLAKE2sp`, the checksum that RAR 5 has besides CRC-32: eight hashes of `BLAKE2s` (RFC 7693) that take blocks by turns, and
//! one of their results (<https://www.blake2.net/blake2.pdf>, 2.10 and 2.11).

/// What a hash begins with (RFC 7693, 2.6): the first bits behind the point of the square roots of the first eight primes.
const START: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];
/// In which order each of the ten rounds takes the words of a block (RFC 7693, 2.7).
const ORDER: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
/// How many hashes take blocks by turns, and how many bytes a block has.
const LEAVES: usize = 8;
const BLOCK: usize = 64;

type Words = [u32; 4];

/// The same step for four columns at once.
#[inline]
#[expect(clippy::many_single_char_names, reason = "the names of the RFC")]
fn mix([a, b, c, d]: &mut [Words; 4], x: Words, y: Words) {
    fn each(to: &mut Words, from: Words, how: impl Fn(u32, u32) -> u32) {
        for (to, from) in to.iter_mut().zip(from) {
            *to = how(*to, from);
        }
    }
    let add = u32::wrapping_add;
    for (own, far, near) in [(x, 16, 12), (y, 8, 7)] {
        each(a, *b, add);
        each(a, own, add);
        each(d, *a, |d, a| (d ^ a).rotate_right(far));
        each(c, *d, add);
        each(b, *c, |b, c| (b ^ c).rotate_right(near));
    }
}

/// A hash of `BLAKE2s`.
struct Hash {
    state: [Words; 2],
    count: u64,
    /// It is the last of its row.
    is_last: bool,
}

impl Hash {
    /// The leaf `at`, or with `row` 1 the one of their results.
    fn new(at: u32, row: u32, is_last: bool) -> Self {
        // 32 bytes of hash, no key, eight leaves, two rows; then the place; then the row and the size of the inner hashes.
        let about = [0x0208_0020, 0, at, row << 16 | 32 << 24];
        let [a, b, c, d, rest @ ..] = START;
        let mut first = [a, b, c, d];
        for (to, own) in first.iter_mut().zip(about) {
            *to ^= own;
        }
        Self { state: [first, rest], count: 0, is_last }
    }

    /// Takes a block, of which `len` bytes are there and the others 0.
    fn block(&mut self, block: &[u8; BLOCK], len: usize, is_end: bool) {
        self.count = self.count.wrapping_add(u64::try_from(len).unwrap_or(0));
        let mut words = [0u32; 16];
        for (to, from) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *to = u32::from_le_bytes(*from);
        }
        let [low, high] = self.state;
        let [first @ .., own, other, third, fourth] = START;
        let [t0, t1, t2, t3, t4, t5, t6, t7] = self.count.to_le_bytes();
        let ends = |is: bool| if is { u32::MAX } else { 0 };
        let last = [
            own ^ u32::from_le_bytes([t0, t1, t2, t3]),
            other ^ u32::from_le_bytes([t4, t5, t6, t7]),
            third ^ ends(is_end),
            fourth ^ ends(is_end && self.is_last),
        ];
        let mut all = [low, high, first, last];
        for order in &ORDER {
            let word =
                |at: usize| order.get(at).and_then(|own| words.get(*own)).copied().unwrap_or(0);
            let four = |at: [usize; 4]| at.map(word);
            mix(&mut all, four([0, 2, 4, 6]), four([1, 3, 5, 7]));
            let [_, b, c, d] = &mut all;
            b.rotate_left(1);
            c.rotate_left(2);
            d.rotate_left(3);
            mix(&mut all, four([8, 10, 12, 14]), four([9, 11, 13, 15]));
            let [_, b, c, d] = &mut all;
            b.rotate_right(1);
            c.rotate_right(2);
            d.rotate_right(3);
        }
        let (upper, lower) = all.split_at(2);
        for ((to, above), below) in self.state.iter_mut().zip(upper).zip(lower) {
            for ((to, above), below) in to.iter_mut().zip(above).zip(below) {
                *to ^= above ^ below;
            }
        }
    }

    /// Takes blocks that are not all of 64 bytes, and ends.
    fn all<'a>(mut self, blocks: impl Iterator<Item = &'a [u8]>) -> [Words; 2] {
        let mut waits: &[u8] = &[];
        for own in blocks {
            if let Some(whole) = waits.first_chunk() {
                self.block(whole, BLOCK, false);
            }
            waits = own;
        }
        let mut block = [0; BLOCK];
        for (to, from) in block.iter_mut().zip(waits) {
            *to = *from;
        }
        self.block(&block, waits.len(), true);
        self.state
    }
}

/// The hash of `data`.
pub(crate) fn blake2sp(data: &[u8]) -> [u8; 32] {
    let mut inner = [0; 32 * LEAVES];
    for ((to, leaf), at) in
        inner.as_chunks_mut::<32>().0.iter_mut().zip(0..usize::MAX).zip(0..u32::MAX)
    {
        let hash = Hash::new(at, 0, leaf == LEAVES - 1);
        *to = bytes(hash.all(data.chunks(BLOCK).skip(leaf).step_by(LEAVES)));
    }
    bytes(Hash::new(0, 1, true).all(inner.chunks(BLOCK)))
}

fn bytes(state: [Words; 2]) -> [u8; 32] {
    let mut out = [0; 32];
    for (to, from) in out.as_chunks_mut::<4>().0.iter_mut().zip(state.iter().flatten()) {
        *to = from.to_le_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::blake2sp;

    /// What Python's `hashlib.blake2s` makes of it, as eight leaves and a root.
    #[test]
    fn nothing_one_byte_and_a_thousand() {
        let empty = "dd0e891776933f43c7d032b08a917e25741f8aa9a12c12e1cac8801500f2ca4f";
        let one = "a6b9eecc25227ad788c99d3f236debc8da408849e9a5178978727a81457f7239";
        let thousand = "611f1af6610cdaf674ec2c9178f6376ebe234ef50998a3be3f1fa698fb779274";
        let many: Vec<u8> = (0..1000u32).map(|at| u8::try_from(at % 251).unwrap()).collect();
        for (len, wanted) in [(0, empty), (1, one), (1000, thousand)] {
            let wanted: Vec<u8> = wanted
                .as_bytes()
                .chunks(2)
                .map(|own| u8::from_str_radix(str::from_utf8(own).unwrap(), 16).unwrap())
                .collect();
            assert_eq!(blake2sp(&many[..len])[..], wanted);
        }
    }
}
