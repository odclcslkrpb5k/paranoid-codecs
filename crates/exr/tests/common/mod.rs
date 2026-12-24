//! `OpenEXR` files as the tests make them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]

/// An attribute: its name, its kind, and what is in it.
pub(crate) type Attribute = (&'static str, &'static str, Vec<u8>);

/// One part, not packed or in runs.
#[derive(Clone)]
pub(crate) struct Part {
    /// From one corner to the other: left, top, right, bottom.
    pub(crate) window: [i32; 4],
    /// Names, and which of a whole number (0), a half and a float they are; and what each sample is.
    pub(crate) channels: Vec<(&'static str, u32, Vec<f32>)>,
    pub(crate) tile: Option<(u32, u32)>,
    pub(crate) runs: bool,
    pub(crate) more: Vec<Attribute>,
}

pub(crate) fn part(window: [i32; 4], channels: Vec<(&'static str, u32, Vec<f32>)>) -> Part {
    Part { window, channels, tile: None, runs: false, more: vec![] }
}

fn corners(window: [i32; 4]) -> Vec<u8> {
    window.map(i32::to_le_bytes).concat()
}

impl Part {
    fn head(&self, pieces: Option<usize>) -> Vec<u8> {
        let mut list = Vec::new();
        for (name, kind, _) in &self.channels {
            list.extend(name.as_bytes());
            list.push(0);
            list.extend([*kind, 0, 1, 1].map(u32::to_le_bytes).concat());
        }
        list.push(0);
        let mut all: Vec<Attribute> = vec![
            ("channels", "chlist", list),
            ("compression", "compression", vec![u8::from(self.runs)]),
            ("dataWindow", "box2i", corners(self.window)),
        ];
        if !self.more.iter().any(|(name, _, _)| *name == "displayWindow") {
            all.push(("displayWindow", "box2i", corners(self.window)));
        }
        if let Some((width, height)) = self.tile {
            let mut own = [width, height].map(u32::to_le_bytes).concat();
            own.push(0);
            all.push(("tiles", "tiledesc", own));
        }
        if let Some(pieces) = pieces {
            let kind = if self.tile.is_some() { "tiledimage" } else { "scanlineimage" };
            all.push(("type", "string", kind.into()));
            all.push(("chunkCount", "int", u32::try_from(pieces).unwrap().to_le_bytes().to_vec()));
        }
        all.extend(self.more.clone());
        let mut out = Vec::new();
        for (name, kind, inside) in all {
            out.extend([name.as_bytes(), b"\0", kind.as_bytes(), b"\0"].concat());
            out.extend(u32::try_from(inside.len()).unwrap().to_le_bytes());
            out.extend(inside);
        }
        out.push(0);
        out
    }

    /// Each piece: what comes before its length, and its data.
    fn pieces(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let [left, top, right, bottom] = self.window;
        let width = usize::try_from(right - left + 1).unwrap();
        let height = usize::try_from(bottom - top + 1).unwrap();
        let tile =
            self.tile.map(|(a, b)| (usize::try_from(a).unwrap(), usize::try_from(b).unwrap()));
        let (wide, high) = tile.unwrap_or((width, 1));
        let mut all = Vec::new();
        for y in (0..height).step_by(high) {
            for x in (0..width).step_by(wide) {
                let mut own = Vec::new();
                for row in y..(y + high).min(height) {
                    for (_, kind, samples) in &self.channels {
                        for &v in samples.iter().skip(row * width + x).take(wide.min(width - x)) {
                            match kind {
                                0 => own.extend(to_whole(v).to_le_bytes()),
                                1 => own.extend(to_half(v).to_le_bytes()),
                                _ => own.extend(v.to_le_bytes()),
                            }
                        }
                    }
                }
                if self.runs {
                    own = packed(&own);
                }
                let number = |v: usize| i32::try_from(v).unwrap();
                let name = if tile.is_some() {
                    [number(x / wide), number(y / high), 0, 0].map(i32::to_le_bytes).concat()
                } else {
                    (top + number(y)).to_le_bytes().to_vec()
                };
                all.push((name, own));
            }
        }
        all
    }
}

fn to_whole(v: f32) -> u32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small numbers"
    )]
    let v = v as u32;
    v
}

/// (Those the tests use are halves of few bits.)
fn to_half(v: f32) -> u16 {
    let bits = v.to_bits();
    if v == 0.0 {
        return 0;
    }
    let sign = u16::try_from(bits >> 31).unwrap() << 15;
    sign | u16::try_from(((bits & 0x7FFF_FFFF) - 0x3800_0000) >> 13).unwrap()
}

/// Bytes at even places first, each as far as it is from the one before, in runs of one.
fn packed(data: &[u8]) -> Vec<u8> {
    let mut own: Vec<u8> = data.iter().step_by(2).copied().collect();
    own.extend(data.iter().skip(1).step_by(2));
    let mut last = 128u8;
    let far: Vec<u8> = own
        .iter()
        .map(|&v| {
            let far = v.wrapping_sub(last).wrapping_add(128);
            last = v;
            far
        })
        .collect();
    let mut out = Vec::new();
    let mut rest = far.as_slice();
    while let Some(&first) = rest.first() {
        let same = rest.iter().take(128).take_while(|&&v| v == first).count();
        let len = if same > 2 { same } else { rest.len().min(5) };
        let (now, after) = rest.split_at(len);
        if same > 2 {
            out.extend([u8::try_from(len - 1).unwrap(), first]);
        } else {
            out.push(u8::try_from(256 - len).unwrap());
            out.extend(now);
        }
        rest = after;
    }
    // (What does not get smaller is stored as it is.)
    if out.len() < data.len() { out } else { data.to_vec() }
}

/// A file of these parts. `backwards`: the last piece comes first.
pub(crate) fn file(parts: &[Part], backwards: bool) -> Vec<u8> {
    let many = parts.len() > 1;
    let tiled = !many && parts.iter().any(|part| part.tile.is_some());
    let flags = 2 | if many { 0x1000 } else { 0 } | if tiled { 0x200 } else { 0u32 };
    let mut out = [0x0131_2F76u32, flags].map(u32::to_le_bytes).concat();
    let pieces: Vec<_> = parts.iter().map(Part::pieces).collect();
    for (part, own) in parts.iter().zip(&pieces) {
        out.extend(part.head(many.then_some(own.len())));
    }
    if many {
        out.push(0);
    }
    let count: usize = pieces.iter().map(Vec::len).sum();
    let mut places = Vec::new();
    let mut rest = Vec::new();
    let start = out.len() + count * 8;
    for (number, own) in (0u32..).zip(&pieces) {
        let mut of = Vec::new();
        let order: Vec<_> =
            if backwards { own.iter().rev().collect() } else { own.iter().collect() };
        for (name, data) in order {
            of.push(u64::try_from(start + rest.len()).unwrap());
            if many {
                rest.extend(number.to_le_bytes());
            }
            rest.extend(name);
            rest.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
            rest.extend(data);
        }
        if backwards {
            of.reverse();
        }
        places.extend(of.into_iter().flat_map(u64::to_le_bytes));
    }
    out.extend(places);
    out.extend(rest);
    out
}
