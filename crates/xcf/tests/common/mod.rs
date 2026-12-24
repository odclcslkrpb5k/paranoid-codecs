//! GIMP's files as the tests make them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]

/// A layer: its pixels as they are stored, a row after the other, and properties besides.
#[derive(Clone)]
pub(crate) struct Layer {
    pub(crate) size: (u32, u32),
    pub(crate) kind: u32,
    pub(crate) properties: Vec<(u32, Vec<u8>)>,
    pub(crate) pixels: Vec<u8>,
    pub(crate) mask: Option<Vec<u8>>,
    /// It has an effect on it (from version 20 on).
    pub(crate) effect: bool,
}

/// What a file is made of.
#[derive(Clone)]
pub(crate) struct File {
    pub(crate) version: u32,
    pub(crate) size: (u32, u32),
    pub(crate) base: u32,
    pub(crate) precision: u32,
    pub(crate) packing: u8,
    pub(crate) properties: Vec<(u32, Vec<u8>)>,
    pub(crate) layers: Vec<Layer>,
}

pub(crate) const PLAIN: File = File {
    version: 11,
    size: (0, 0),
    base: 0,
    precision: 150,
    packing: 0,
    properties: Vec::new(),
    layers: Vec::new(),
};

pub(crate) fn layer(size: (u32, u32), kind: u32, pixels: Vec<u8>) -> Layer {
    Layer { size, kind, properties: vec![], pixels, mask: None, effect: false }
}

/// GIMP's runs: up to 127 of the same, others as they are, more with a length of two bytes.
fn runs(plane: &[u8], out: &mut Vec<u8>) {
    let mut rest = plane;
    while let Some(&first) = rest.first() {
        let same = rest.iter().take_while(|&&v| v == first).count();
        let len =
            if same > 2 { same } else { rest.len().min(if rest.len() > 300 { 200 } else { 100 }) };
        let (own, after) = rest.split_at(len);
        let two = u16::try_from(len).unwrap().to_be_bytes();
        if same > 2 {
            if len <= 127 {
                out.push(u8::try_from(len - 1).unwrap());
            } else {
                out.push(127);
                out.extend(two);
            }
            out.push(first);
        } else {
            if len <= 127 {
                out.push(u8::try_from(256 - len).unwrap());
            } else {
                out.push(128);
                out.extend(two);
            }
            out.extend(own);
        }
        rest = after;
    }
}

/// A zlib stream of blocks that are not packed.
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 1];
    let mut parts = data.chunks(65_535).peekable();
    while let Some(part) = parts.next() {
        let len = u16::try_from(part.len()).unwrap();
        out.push(u8::from(parts.peek().is_none()));
        out.extend([len.to_le_bytes(), (!len).to_le_bytes()].concat());
        out.extend(part);
    }
    out.extend(paranoid_inflate::adler32(data).to_be_bytes());
    out
}

impl File {
    fn place(&self, out: &mut Vec<u8>, at: usize) {
        let eight = u64::try_from(at).unwrap().to_be_bytes();
        out.extend(if self.version >= 11 { &eight[..] } else { &eight[4..] });
    }

    fn properties(out: &mut Vec<u8>, all: &[(u32, Vec<u8>)]) {
        for (number, inside) in all {
            out.extend(number.to_be_bytes());
            out.extend(u32::try_from(inside.len()).unwrap().to_be_bytes());
            out.extend(inside);
        }
        out.extend([0; 8]);
    }

    /// Pixels in tiles; where they begin.
    fn pixels(&self, out: &mut Vec<u8>, (width, height): (u32, u32), pixels: &[u8]) -> usize {
        let wide = usize::try_from(width).unwrap();
        let each = pixels.len() / wide.max(1) / usize::try_from(height).unwrap().max(1);
        let mut places = Vec::new();
        for rows in pixels.chunks((wide * each * 64).max(1)) {
            for left in (0..wide).step_by(64) {
                let own: Vec<u8> = rows
                    .chunks(wide * each)
                    .flat_map(|row| row.iter().skip(left * each).take(64 * each))
                    .copied()
                    .collect();
                places.push(out.len());
                match self.packing {
                    0 => out.extend(own),
                    1 => (0..each).for_each(|i| {
                        let plane: Vec<u8> = own.iter().skip(i).step_by(each).copied().collect();
                        runs(&plane, out);
                    }),
                    _ => out.extend(zlib(&own)),
                }
            }
        }
        let level = out.len();
        out.extend([width.to_be_bytes(), height.to_be_bytes()].concat());
        for &at in &places {
            self.place(out, at);
        }
        self.place(out, 0);
        let start = out.len();
        let each = u32::try_from(each).unwrap().to_be_bytes();
        out.extend([width.to_be_bytes(), height.to_be_bytes(), each].concat());
        self.place(out, level);
        self.place(out, 0);
        start
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = match self.version {
            0 => b"gimp xcf file\0".to_vec(),
            v => format!("gimp xcf v{v:03}\0").into_bytes(),
        };
        let (width, height) = self.size;
        out.extend([width.to_be_bytes(), height.to_be_bytes(), self.base.to_be_bytes()].concat());
        if self.version >= 4 {
            out.extend(self.precision.to_be_bytes());
        }
        let mut own = vec![(17, vec![self.packing])];
        own.extend(self.properties.clone());
        Self::properties(&mut out, &own);
        // Where each layer is, then no channels: written when it is known.
        let list = out.len();
        for _ in 0..self.layers.len() + 2 {
            self.place(&mut out, 0);
        }
        let mut places = Vec::new();
        for layer in &self.layers {
            let pixels = self.pixels(&mut out, layer.size, &layer.pixels);
            let (width, height) = (layer.size.0.to_be_bytes(), layer.size.1.to_be_bytes());
            let mut mask = 0;
            if let Some(own) = &layer.mask {
                let inside = self.pixels(&mut out, layer.size, own);
                mask = out.len();
                out.extend([width, height, [0, 0, 0, 1]].concat());
                out.push(0);
                Self::properties(&mut out, &[(6, vec![0, 0, 0, 255])]);
                self.place(&mut out, inside);
            }
            places.push(out.len());
            out.extend([width, height, layer.kind.to_be_bytes(), [0, 0, 0, 3]].concat());
            out.extend(b"ab\0");
            Self::properties(&mut out, &layer.properties);
            self.place(&mut out, pixels);
            self.place(&mut out, mask);
            if self.version >= 20 {
                self.place(&mut out, usize::from(layer.effect));
                self.place(&mut out, 0);
            }
        }
        let mut found = Vec::new();
        for &at in &places {
            self.place(&mut found, at);
        }
        out.splice(list..list + found.len(), found);
        out
    }
}

/// Bytes without order.
pub(crate) fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut v = seed.wrapping_mul(0x9E37_79B9) | 1;
    let next = || {
        v ^= v << 13;
        v ^= v >> 17;
        v ^= v << 5;
        u8::try_from(v >> 24).unwrap()
    };
    std::iter::repeat_with(next).take(len).collect()
}
