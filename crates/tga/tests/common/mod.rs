//! TGA files as the tests make them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]

/// Bytes as good as random.
pub(crate) fn noise(count: usize, seed: u32) -> Vec<u8> {
    let mut v = seed.wrapping_mul(0x9E37_79B9) | 1;
    let next = |_| {
        v ^= v << 13;
        v ^= v >> 17;
        v ^= v << 5;
        v.to_le_bytes()[1]
    };
    (0..count).map(next).collect()
}

/// What a file is made of.
#[derive(Clone)]
pub(crate) struct File {
    pub(crate) kind: u8,
    pub(crate) size: (u16, u16),
    pub(crate) bits: u8,
    pub(crate) how: u8,
    /// The first entry's number, bits an entry, and the entries.
    pub(crate) palette: Option<(u16, u8, Vec<u8>)>,
    /// Pixels as they are stored, not packed.
    pub(crate) pixels: Vec<u8>,
}

impl File {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let (first, entry, entries) = self.palette.clone().unwrap_or((0, 0, vec![]));
        let count = entries.len().checked_div(usize::from(entry.div_ceil(8))).unwrap_or(0);
        let mut out = vec![5, u8::from(entry > 0), self.kind];
        out.extend(first.to_le_bytes());
        out.extend(u16::try_from(count).unwrap().to_le_bytes());
        out.extend([entry, 3, 0, 9, 0]);
        out.extend(self.size.0.to_le_bytes());
        out.extend(self.size.1.to_le_bytes());
        out.extend([self.bits, self.how]);
        out.extend(b"name:");
        out.extend(entries);
        if self.kind & 8 == 0 {
            out.extend(&self.pixels);
            return out;
        }
        // Packed: pixels that are the same as runs, others by themselves.
        let per = usize::from(self.bits.div_ceil(8));
        let all: Vec<&[u8]> = self.pixels.chunks(per).collect();
        let mut at = 0;
        while at < all.len() {
            let same = all[at..].iter().take(128).take_while(|&&pixel| pixel == all[at]).count();
            if same > 1 {
                out.push(0x80 | u8::try_from(same - 1).unwrap());
                out.extend(all[at]);
                at += same;
                continue;
            }
            let rest = &all[at..];
            let pairs = rest.windows(2).take(127).take_while(|pair| pair[0] != pair[1]).count();
            let count = if pairs + 1 == rest.len() { rest.len() } else { pairs.max(1) };
            out.push(u8::try_from(count - 1).unwrap());
            out.extend(rest[..count].concat());
            at += count;
        }
        out
    }
}
