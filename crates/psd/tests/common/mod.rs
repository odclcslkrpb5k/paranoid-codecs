//! Photoshop files as the tests make them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]

/// What a file is made of.
#[derive(Clone)]
pub(crate) struct File {
    pub(crate) large: bool,
    pub(crate) mode: u16,
    pub(crate) depth: u16,
    pub(crate) size: (u32, u32),
    pub(crate) palette: Vec<u8>,
    /// Numbers, and what they are.
    pub(crate) resources: Vec<(u16, Vec<u8>)>,
    /// How many layers it says it has.
    pub(crate) layers: i16,
    /// In the block that those of 16 and 32 bits are in.
    pub(crate) apart: bool,
    pub(crate) packed: bool,
    /// Each channel's rows, one after the other, as they are stored when not packed.
    pub(crate) channels: Vec<Vec<u8>>,
}

pub(crate) const PLAIN: File = File {
    large: false,
    mode: 3,
    depth: 8,
    size: (0, 0),
    palette: Vec::new(),
    resources: Vec::new(),
    layers: 0,
    apart: false,
    packed: false,
    channels: Vec::new(),
};

fn long(v: usize) -> [u8; 4] {
    u32::try_from(v).unwrap().to_be_bytes()
}

/// `PackBits`: runs of three and more, others as they are.
fn pack(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut plain: Vec<u8> = Vec::new();
    let mut rest = row;
    let flush = |plain: &mut Vec<u8>, out: &mut Vec<u8>| {
        for part in plain.chunks(128) {
            out.push(u8::try_from(part.len() - 1).unwrap());
            out.extend(part);
        }
        plain.clear();
    };
    while let Some(&first) = rest.first() {
        let same = rest.iter().take(128).take_while(|&&v| v == first).count();
        let (run, after) = rest.split_at(same);
        if same > 2 {
            flush(&mut plain, &mut out);
            out.extend([u8::try_from(257 - same).unwrap(), first]);
        } else {
            plain.extend(run);
        }
        rest = after;
    }
    flush(&mut plain, &mut out);
    out
}

impl File {
    fn part(&self, wide: bool, inside: &[u8]) -> Vec<u8> {
        let zeros: &[u8] = if wide && self.large { &[0; 4] } else { &[] };
        [zeros, &long(inside.len()), inside].concat()
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = b"8BPS".to_vec();
        out.extend([0, if self.large { 2 } else { 1 }, 0, 0, 0, 0, 0, 0]);
        out.extend(u16::try_from(self.channels.len()).unwrap().to_be_bytes());
        out.extend([self.size.1.to_be_bytes(), self.size.0.to_be_bytes()].concat());
        out.extend([self.depth.to_be_bytes(), self.mode.to_be_bytes()].concat());
        out.extend(self.part(false, &self.palette));
        let mut resources = Vec::new();
        for (number, inside) in &self.resources {
            // (With a name of three letters, which makes four bytes; and a byte after an odd length.)
            resources.extend([&b"8BIM"[..], &number.to_be_bytes(), b"\x03abc"].concat());
            resources.extend(self.part(false, inside));
            resources.resize(resources.len().next_multiple_of(2), 0);
        }
        out.extend(self.part(false, &resources));
        let count = [&self.layers.to_be_bytes()[..], &[0; 6]].concat();
        let layers = if self.layers == 0 {
            vec![]
        } else if self.apart {
            let mark = |name: &[u8]| [b"8BIM", name].concat();
            [
                self.part(true, &[]),
                self.part(false, &[1, 2]),
                mark(b"Patt"),
                self.part(false, &[7; 5]),
                vec![0; 3],
                mark(b"Lr16"),
                self.part(true, &count),
            ]
            .concat()
        } else {
            self.part(true, &count)
        };
        out.extend(self.part(true, &layers));
        out.extend([0, self.packed.into()]);
        if !self.packed {
            out.extend(self.channels.concat());
            return out;
        }
        let rows: Vec<Vec<u8>> = self
            .channels
            .iter()
            .flat_map(|all| all.chunks(all.len() / usize::try_from(self.size.1).unwrap()))
            .map(pack)
            .collect();
        for row in &rows {
            let len = long(row.len());
            out.extend(len.iter().skip(if self.large { 0 } else { 2 }));
        }
        out.extend(rows.concat());
        out
    }
}

/// Bytes as good as random, and in places the same for a while.
pub(crate) fn noise(count: usize, seed: u32) -> Vec<u8> {
    let mut v = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut last = 0;
    let next = |i: usize| {
        v ^= v << 13;
        v ^= v >> 17;
        v ^= v << 5;
        if i % 40 < 25 {
            last = v.to_le_bytes()[1];
        }
        last
    };
    (0..count).map(next).collect()
}
