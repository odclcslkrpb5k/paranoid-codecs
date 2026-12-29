//! Films of `RealVideo` 3 and 4 drawn by lot. No encoder of them is at hand. So bits are drawn, and kept if the decoder can read all of a piece out of
//! them: which says nothing of whether it reads them rightly. That is for who compares the pictures.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    dead_code,
    reason = "a test: small numbers of its own, and not every test file needs all of it"
)]

use paranoid_realvideo::{Limits, Run};
use std::sync::atomic::AtomicBool;

/// What a film is to be like.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    /// `RealVideo` 4, and not 3.
    pub(crate) is_fourth: bool,
    pub(crate) size: (u32, u32),
    /// What each picture is, as they are stored: `I`, `P`, `B`, or `S` for a `P` that says of all macroblocks at once that nothing changed.
    pub(crate) kinds: &'static str,
    /// The most macroblocks of a piece that are drawn.
    pub(crate) most: u32,
    /// The size from the second key on.
    pub(crate) other: Option<(u32, u32)>,
}

/// One with everything there is.
pub(crate) const FOURTH: Asked =
    Asked { seed: 1, is_fourth: true, size: (64, 48), kinds: "IPBBPBPIBBP", most: 12, other: None };
/// The same as `RealVideo` 3.
pub(crate) const THIRD: Asked = Asked { is_fourth: false, ..FOURTH };

/// Numbers drawn by lot, always the same for a seed.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, end: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) % u64::from(end.max(1))) as u32
    }
}

/// Bits, the first the highest of its byte.
#[derive(Clone, Default)]
struct Out {
    data: Vec<u8>,
    /// How many of the last byte are taken; none if it is full.
    taken: u32,
}

impl Out {
    fn put(&mut self, value: u32, bits: u32) {
        for at in (0..bits).rev() {
            if self.taken == 0 {
                self.data.push(0);
            }
            *self.data.last_mut().unwrap() |= ((value >> at & 1) as u8) << (7 - self.taken);
            self.taken = (self.taken + 1) % 8;
        }
    }

    /// A number as noughts and ones by turns: 1 is `1`, 2 and 3 are `001` and `011`.
    fn woven(&mut self, own: u32) {
        for at in (0..own.ilog2()).rev() {
            self.put(0, 1);
            self.put(own >> at, 1);
        }
        self.put(1, 1);
    }

    /// A width or height, in fours.
    fn told(&mut self, own: u32) {
        let mut fours = own / 4;
        while fours >= 255 {
            self.put(255, 8);
            fours -= 255;
        }
        self.put(fours, 8);
    }
}

/// What all pieces of a picture say.
#[derive(Clone, Copy)]
struct Head {
    is_fourth: bool,
    /// `I`, `P` or `B`.
    kind: char,
    time: u32,
    size: (u32, u32),
    /// Its number, in films of the third.
    size_number: u32,
    has_sizes: bool,
}

fn blocks(size: (u32, u32)) -> u32 {
    size.0.div_ceil(16) * size.1.div_ceil(16)
}

impl Head {
    fn piece(&self, first: u32, scale: u32, codes: u32) -> Out {
        let mut out = Out::default();
        let kind = "I PB".find(self.kind).unwrap() as u32;
        if self.is_fourth {
            out.put(0, 1);
            out.put(kind, 2);
            out.put(scale, 5);
            out.put(0, 2);
            out.put(codes, 2);
            out.put(0, 1);
            out.put(self.time, 13);
            if self.kind == 'I' {
                out.put(7, 3);
                out.told(self.size.0);
                out.put(0b1111, 4);
                out.told(self.size.1);
            } else {
                out.put(1, 1);
            }
        } else {
            out.put(0, 3);
            out.put(kind, 2);
            out.put(0, 1);
            out.put(scale, 5);
            out.put(0, 1);
            out.put(self.time, 13);
            out.put(self.size_number, if self.has_sizes { 2 } else { 1 });
        }
        let all = blocks(self.size);
        out.put(
            first,
            if all <= 48 {
                6
            } else if all <= 99 {
                7
            } else {
                9
            },
        );
        if !self.is_fourth {
            out.put(0, 1);
        }
        out
    }

    /// A piece of the plainest macroblocks there are, from one to the last.
    fn rest(&self, first: u32) -> Vec<u8> {
        let mut out = self.piece(first, 5, 0);
        let left = blocks(self.size) - first;
        match (self.kind, self.is_fourth) {
            ('I', _) => (0..left).for_each(|_| out.put(64, 7)),
            (_, true) => out.woven(left + 1),
            (_, false) => (0..left).for_each(|_| out.put(1, 1)),
        }
        out.data
    }
}

/// A sample of these pieces.
pub(crate) fn sample(pieces: &[Vec<u8>]) -> Vec<u8> {
    let mut all = vec![(pieces.len() - 1) as u8];
    let mut at = 0u32;
    for piece in pieces {
        all.extend(1u32.to_le_bytes());
        all.extend(at.to_le_bytes());
        at += piece.len() as u32;
    }
    all.extend(pieces.concat());
    all
}

/// The pieces of a sample.
pub(crate) fn pieces(sample: &[u8]) -> Vec<Vec<u8>> {
    let count = usize::from(sample[0]) + 1;
    let data = &sample[1 + count * 8..];
    let of = |at: usize| u32::from_le_bytes(sample[at * 8 + 5..][..4].try_into().unwrap());
    let end = |at: usize| if at < count { of(at) as usize } else { data.len() };
    (0..count).map(|at| data[end(at)..end(at + 1)].to_vec()).collect()
}

/// Whether all of a picture can be read, whatever it is made of.
fn is_whole(setup: &[u8], head: &Head, pieces: &[Vec<u8>]) -> bool {
    let key = Head { kind: 'I', ..*head };
    let grey = sample(&[key.rest(0)]);
    let before = "I PB".find(head.kind).unwrap().saturating_sub(1);
    let mut all = vec![grey; before];
    all.push(sample(pieces));
    let mut run = Run::new(Limits::default(), setup).unwrap();
    // (One cut within its head cannot be read at all.)
    if all.iter().any(|own| run.push(own).is_err()) {
        return false;
    }
    let own = run.picture(before, |at| &all[at], &AtomicBool::new(false)).unwrap().unwrap();
    own.complete
}

/// Bits for a piece that has some macroblocks from `first` on, and then no more; and where it ends.
fn drawn(
    lot: &mut Lot,
    said: &[u8],
    head: &Head,
    before: &[Vec<u8>],
    (first, most): (u32, u32),
) -> (Vec<u8>, u32) {
    let all = blocks(head.size);
    for _ in 0..10_000 {
        let end = (first + 1 + lot.below(most)).min(all);
        let mut own = head.piece(first, lot.below(32), lot.below(4));
        // (With less than its head it would be taken for more of the piece before.)
        let least = own.data.len();
        for _ in 0..(end - first) * 40 {
            own.put(lot.below(1 << 16), 16);
        }
        let can_be = |own: &[u8]| {
            let mut pieces = before.to_vec();
            pieces.push(own.to_vec());
            if end < all {
                pieces.push(head.rest(end));
            }
            is_whole(said, head, &pieces)
        };
        let mut own = own.data;
        if !can_be(&own) {
            continue;
        }
        // The fewest bytes with which it is whole, and of the last one the fewest bits.
        let (mut few, mut enough) = (least - 1, own.len());
        while few + 1 < enough {
            let half = few.midpoint(enough);
            if can_be(&own[..half]) {
                enough = half;
            } else {
                few = half;
            }
        }
        own.truncate(enough);
        for bit in 0..8 {
            let byte = own[enough - 1];
            own[enough - 1] &= !(1 << bit);
            if !can_be(&own) {
                own[enough - 1] = byte;
                break;
            }
        }
        if can_be(&own) {
            return (own, end);
        }
    }
    panic!("no such piece was found");
}

/// What a file says of a film's pictures, with another size if there is one.
fn said(asked: Asked) -> Vec<u8> {
    let mut all = vec![0, 0, 0, 34];
    all.extend(b"VIDO");
    all.extend(if asked.is_fourth { b"RV40" } else { b"RV30" });
    all.extend((asked.size.0 as u16).to_be_bytes());
    all.extend((asked.size.1 as u16).to_be_bytes());
    all.extend([0; 10]);
    if asked.is_fourth {
        all.extend([0, 0, 0, 0, 0x40, 0, 0x80, 0]);
    } else {
        all.extend([0, u8::from(asked.other.is_some()) * 2, 0, 0, 0x30, 0x20, 0x20, 2]);
        if let Some((wide, high)) = asked.other {
            all.extend([1, 1, (wide / 4) as u8, (high / 4) as u8]);
        }
    }
    all
}

/// A film: what is said of it, and its samples.
pub(crate) fn film(asked: Asked) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut lot = Lot::new(asked.seed);
    let said = said(asked);
    let kinds: Vec<char> = asked.kinds.chars().collect();
    // When each is seen: those between two others before the later of both. (The first ones end just where times begin again.)
    let mut order: Vec<usize> = Vec::new();
    for (at, kind) in kinds.iter().enumerate() {
        let to = if *kind == 'B' { order.len() - 1 } else { order.len() };
        order.insert(to, at);
    }
    let mut times = vec![0; kinds.len()];
    let mut now = 8000;
    for at in order {
        times[at] = now % 8192;
        now += 1 + lot.below(90);
    }
    let mut keys = 0;
    let mut samples = Vec::new();
    for (kind, time) in kinds.into_iter().zip(times) {
        keys += u32::from(kind == 'I');
        let size = asked.other.filter(|_| keys > 1);
        let head = Head {
            is_fourth: asked.is_fourth,
            kind: if kind == 'S' { 'P' } else { kind },
            time,
            size: size.unwrap_or(asked.size),
            size_number: if size.is_some() { 2 } else { 0 },
            has_sizes: asked.other.is_some(),
        };
        let mut all: Vec<Vec<u8>> = Vec::new();
        let mut first = 0;
        while first < blocks(head.size) {
            if kind == 'S' || (first > 0 && lot.below(8) == 0) {
                all.push(head.rest(first));
                break;
            }
            let (own, end) = drawn(&mut lot, &said, &head, &all, (first, asked.most));
            all.push(own);
            first = end;
        }
        samples.push(sample(&all));
    }
    (said, samples)
}

/// The film as AVI, which `FFmpeg` reads with what is said of it.
pub(crate) fn avi(asked: Asked, setup: &[u8], samples: &[Vec<u8>]) -> Vec<u8> {
    let chunk = |name: &[u8], own: &[u8]| {
        let mut all = [name, &(own.len() as u32).to_le_bytes(), own].concat();
        all.resize(all.len().next_multiple_of(2), 0);
        all
    };
    let list = |name: &[u8], own: &[u8]| chunk(b"LIST", &[name, own].concat());
    let numbers = |all: &[u32]| all.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<_>>();
    let ((width, height), count) = (asked.size, samples.len() as u32);
    let own = &setup[26..];
    let head = numbers(&[40_000, 0, 0, 0, count, 0, 1, 0, width, height, 0, 0, 0, 0]);
    let mut stream = b"vidsRV40".to_vec();
    stream.extend(numbers(&[0, 0, 0, 1, 25, 0, count, 0, u32::MAX, 0, 0, height << 16 | width]));
    let mut form = numbers(&[40 + own.len() as u32, width, height, 24 << 16 | 1]);
    form.extend(b"RV40");
    form.extend(numbers(&[0, 0, 0, 0, 0]));
    form.extend(own);
    let stream = list(b"strl", &[chunk(b"strh", &stream), chunk(b"strf", &form)].concat());
    let heads = list(b"hdrl", &[chunk(b"avih", &head), stream].concat());
    let all: Vec<_> = samples.iter().flat_map(|own| chunk(b"00dc", own)).collect();
    chunk(b"RIFF", &[b"AVI ", &heads[..], &list(b"movi", &all)].concat())
}
