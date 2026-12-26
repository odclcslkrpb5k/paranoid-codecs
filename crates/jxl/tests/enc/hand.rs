//! Headers written here, bit by bit, before the samples of a file `cjxl` made: for all that the format has and `cjxl` never says.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: files made by hand, where a failure is a test failure"
)]

/// A file of one frame in one part, as bits: where that part begins, and what comes before it.
pub(crate) struct Taken {
    /// All before the frame's table of parts, and that table's one bit that nothing has another order.
    head: Vec<u8>,
    pub(crate) bits: Vec<bool>,
}

impl Taken {
    /// Finds the part's length, which is the last thing before it: 2 bits that say of how many it is, and those.
    pub(crate) fn of(file: &[u8]) -> Self {
        assert_eq!(file[..2], [0xFF, 0x0A]);
        let found = (2..40).find_map(|at| {
            let all =
                file[at..at + 4].iter().rev().fold(0usize, |v, &own| v << 8 | usize::from(own));
            let (long, len) = match all & 3 {
                0 => (2, all >> 2 & 0x3FF),
                1 => (2, 1024 + (all >> 2 & 0x3FFF)),
                2 => (3, 17_408 + (all >> 2 & 0x3F_FFFF)),
                _ => return None,
            };
            (at + long + len == file.len()).then_some((at, long))
        });
        let (at, long) = found.unwrap();
        let bits = file[at + long..].iter().flat_map(|v| (0..8).map(move |i| v >> i & 1 == 1));
        Self { head: file[..at].to_vec(), bits: bits.collect() }
    }

    /// The file with other bits in the place of one.
    pub(crate) fn with(&self, at: usize, other: &[bool]) -> Vec<u8> {
        let bits = [&self.bits[..at], other, &self.bits[at + 1..]].concat();
        let part = bytes(&bits);
        let len = part.len() - 1024;
        assert!(len < 1 << 14);
        let said = u16::try_from(len << 2 | 1).unwrap().to_le_bytes();
        [&self.head[..], &said, &part].concat()
    }
}

/// Bits, the first the lowest of the first byte.
pub(crate) fn bytes(bits: &[bool]) -> Vec<u8> {
    let byte = |own: &[bool]| own.iter().rev().fold(0, |v, &bit| v << 1 | u8::from(bit));
    bits.chunks(8).map(byte).collect()
}

pub(crate) fn number(v: u32, count: u32) -> Vec<bool> {
    (0..count).map(|i| v >> i & 1 == 1).collect()
}

/// `F16`s, the nearest to 0 of those there are.
pub(crate) fn halves(all: &[f32]) -> Vec<bool> {
    let half = |v: f32| {
        let bits = v.to_bits();
        let exponent = if v == 0.0 { 0 } else { (bits >> 23 & 255) - 112 };
        assert!(exponent < 31, "{v}");
        number(bits >> 31 << 15 | exponent << 10 | bits >> 13 & 1023, 16)
    };
    all.iter().flat_map(|&v| half(v)).collect()
}

/// Weights by distance, for each of the three colours.
pub(crate) fn distances(all: [&[f32]; 3]) -> Vec<bool> {
    let count = u32::try_from(all[0].len() - 1).unwrap();
    [number(count, 4), halves(&all.concat())].concat()
}

/// One of four ways to say a number, with so many bits.
fn way(which: u32, v: u32, count: u32) -> Vec<bool> {
    [number(which, 2), number(v, count)].concat()
}

/// A width and a height, of 512 at most.
pub(crate) fn sides((width, height): (u32, u32)) -> Vec<bool> {
    [vec![false], way(0, height - 1, 9), number(0, 3), way(0, width - 1, 9)].concat()
}

/// What is said of a picture. Its colours are sRGB, and its samples of 8 bits, unless it says otherwise.
#[derive(Clone)]
pub(crate) struct Head {
    pub(crate) size: (u32, u32),
    /// As Exif has it.
    pub(crate) orientation: u32,
    /// The size it is meant to be shown at, that of a preview, and the clock: each is a bit, and what it says if that is set.
    pub(crate) shown: Vec<bool>,
    pub(crate) preview: Vec<bool>,
    pub(crate) clock: Vec<bool>,
    pub(crate) depth: Vec<bool>,
    pub(crate) extras: Vec<Vec<bool>>,
    /// How bright it is, and how to come back from XYB; a bit alone is the usual way.
    pub(crate) tone: Vec<bool>,
    pub(crate) back: Vec<bool>,
}

impl Head {
    pub(crate) fn of(size: (u32, u32)) -> Self {
        Self {
            size,
            orientation: 1,
            shown: vec![false],
            preview: vec![false],
            clock: vec![false],
            depth: number(0, 3),
            extras: Vec::new(),
            tone: vec![true],
            back: vec![true],
        }
    }

    fn bits(&self) -> Vec<bool> {
        let count = u32::try_from(self.extras.len()).unwrap();
        assert!(count < 2);
        [
            number(0x0AFF, 16),
            sides(self.size),
            // Not all is as usual; and there is more than the kind of samples.
            vec![false, true],
            number(self.orientation - 1, 3),
            self.shown.clone(),
            self.preview.clone(),
            self.clock.clone(),
            self.depth.clone(),
            vec![true],
            number(count, 2),
            self.extras.concat(),
            // Stored as XYB; and sRGB.
            vec![true, true],
            self.tone.clone(),
            number(0, 2),
            self.back.clone(),
        ]
        .concat()
    }
}

/// How a frame is blended, by the format's numbers: the way, whether alpha is kept from 0 to 1, and with which of those kept.
pub(crate) type Mix = (u32, bool, u32);

/// What is said of a frame.
#[derive(Clone)]
#[expect(clippy::struct_excessive_bools, reason = "each is one bit of the format")]
pub(crate) struct Frame {
    /// 0 is a picture, and 3 one that is kept without being shown.
    pub(crate) kind: u32,
    pub(crate) modular: bool,
    /// 1, 2, 4 or 8 by 0, 1, 2 or 3.
    pub(crate) upsampling: u32,
    /// How much finer X and B are.
    pub(crate) scales: (u32, u32),
    /// Where it begins, and its size.
    pub(crate) place: Option<((i32, i32), (u32, u32))>,
    /// For the colours, and for each extra channel.
    pub(crate) mixes: Vec<Mix>,
    /// For how many ticks it is seen, if there is a clock.
    pub(crate) duration: Option<u32>,
    pub(crate) last: bool,
    pub(crate) save: u32,
    /// Kept before its colours are made, for pieces to be taken of it.
    pub(crate) before: bool,
    /// Whether there are pieces of others in it; they are said first in its part.
    pub(crate) pieces: bool,
    pub(crate) name: &'static str,
    pub(crate) filter: Vec<bool>,
    pub(crate) extensions: Vec<bool>,
}

impl Frame {
    /// The only one there is, of a picture with so many extra channels.
    pub(crate) fn only(extras: usize) -> Self {
        Self {
            kind: 0,
            modular: false,
            upsampling: 0,
            scales: (3, 2),
            place: None,
            mixes: vec![(0, false, 0); extras + 1],
            duration: None,
            last: true,
            save: 0,
            before: false,
            pieces: false,
            name: "",
            filter: vec![true],
            extensions: number(0, 2),
        }
    }

    fn bits(&self, whole: (u32, u32)) -> Vec<bool> {
        let extras = self.mixes.len() - 1;
        let mut all = [vec![false], number(self.kind, 2), vec![self.modular]].concat();
        all.extend(if self.pieces { way(1, 1, 4) } else { number(0, 2) });
        all.extend((0..=extras).flat_map(|_| number(self.upsampling, 2)));
        if self.modular {
            all.extend(number(1, 2));
        } else {
            all.extend([number(self.scales.0, 3), number(self.scales.1, 3)].concat());
        }
        // One pass.
        all.extend(number(0, 2));
        all.push(self.place.is_some());
        let mut partial = false;
        if let Some(((x, y), (width, height))) = self.place {
            let short = |from: i32, own: u32, whole: u32| {
                from > 0 || from + i32::try_from(own).unwrap() < i32::try_from(whole).unwrap()
            };
            partial = short(x, width, whole.0) || short(y, height, whole.1);
            let signed =
                |v: i32| if v < 0 { v.unsigned_abs() * 2 - 1 } else { v.unsigned_abs() * 2 };
            for v in [signed(x), signed(y), width, height] {
                all.extend(if v < 256 { way(0, v, 8) } else { way(1, v - 256, 11) });
            }
        }
        for &(mode, clamp, source) in &self.mixes {
            all.extend(if mode < 3 { number(mode, 2) } else { way(3, mode - 3, 2) });
            let by_alpha = extras > 0 && (mode == 2 || mode == 3);
            if by_alpha {
                all.extend(number(0, 2));
            }
            if by_alpha || mode == 4 {
                all.push(clamp);
            }
            if mode != 0 || partial {
                all.extend(number(source, 2));
            }
        }
        if let Some(ticks) = self.duration {
            all.extend(way(2, ticks, 8));
        }
        all.push(self.last);
        if !self.last {
            all.extend(number(self.save, 2));
            let kept = self.duration.unwrap_or(0) == 0 || self.save != 0;
            if kept && self.mixes[0].0 == 0 && !partial {
                all.push(self.before);
            }
        }
        let long = u32::try_from(self.name.len()).unwrap();
        all.extend(if long == 0 { number(0, 2) } else { way(1, long, 4) });
        all.extend(self.name.bytes().flat_map(|v| number(v.into(), 8)));
        all.extend(&self.filter);
        all.extend(&self.extensions);
        all
    }
}

/// A file of frames, each with the samples of a file of one part.
pub(crate) fn file_of(head: &Head, frames: &[(Frame, &Taken)]) -> Vec<u8> {
    file_after(head, &[], frames)
}

/// The same, after a preview: what is said of that, its size, and its samples.
pub(crate) fn file_after(
    head: &Head,
    preview: &[(Frame, (u32, u32), &Taken)],
    frames: &[(Frame, &Taken)],
) -> Vec<u8> {
    let mut out = bytes(&head.bits());
    let all = preview.iter().map(|(f, size, own)| (f, *size, *own));
    for (f, whole, own) in all.chain(frames.iter().map(|(f, own)| (f, head.size, *own))) {
        // The parts are in their order; and the length of each, here one, begins at a whole byte.
        out.extend(bytes(&[f.bits(whole), vec![false]].concat()));
        let part = bytes(&own.bits);
        let long = u32::try_from(part.len()).unwrap();
        out.extend(bytes(&if long < 1024 { way(0, long, 10) } else { way(1, long - 1024, 14) }));
        out.extend(part);
    }
    out
}

/// Numbers less than 256 for `contexts` kinds of them, all in one code in which each has 8 bits.
pub(crate) fn numbers(contexts: u32, all: &[u32]) -> Vec<bool> {
    assert!(contexts > 1);
    // Nothing is repeated; all kinds are one; a prefix code; and numbers under 1 << 8 are said whole.
    let mut out =
        [vec![false, true], number(0, 2), vec![true], number(8, 4), number(0, 8)].concat();
    // Of 1 + 128 + 127 symbols; whose lengths are said by a code of one symbol: the eleventh, which is 8.
    out.extend([vec![true], number(7, 4), number(127, 7), number(0, 2)].concat());
    out.extend((0..18).flat_map(|i| number(u32::from(i == 10), 2)));
    // (A prefix is said from its highest bit on.)
    out.extend(all.iter().flat_map(|&v| (0..8).rev().map(move |i| v >> i & 1 == 1)));
    out
}

impl Taken {
    /// The same with others before its first bit.
    pub(crate) fn after(&self, own: &[bool]) -> Self {
        Self { head: Vec::new(), bits: [own, &self.bits].concat() }
    }
}
