//! Streams that the tests make: what is in them is told or by lot, and all of it is what a decoder can be given.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::needless_for_each,
    reason = "tests stop where a number does not fit; and a line for each thing that is written is easier to read"
)]

use crate::codes::{CHANGES, Codes, LEVELS, SCALES, SIZES, ZERO};
use crate::core::speakers as places;
use crate::filter::BANDS;
use crate::head::{EIGHT, MARK};

/// Numbers by chance, always the same.
pub(crate) struct Lot(pub(crate) u32);

impl Lot {
    /// One of 0 to `most`.
    pub(crate) fn up_to(&mut self, most: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 4) % (most + 1)
    }

    /// Whether one of so many turned out.
    pub(crate) fn one_of(&mut self, count: u32) -> bool {
        self.up_to(count - 1) == 0
    }
}

#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    pub(crate) count: usize,
}

impl Writer {
    pub(crate) fn put(&mut self, own: u32, bits: u32) {
        for bit in (0..bits).rev() {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |=
                u8::try_from(own >> bit & 1).unwrap() << (7 - self.count % 8);
            self.count += 1;
        }
    }

    pub(crate) fn flag(&mut self, own: bool) {
        self.put(own.into(), 1);
    }

    /// Writes the code of a number, as [`Codes`] have it.
    pub(crate) fn code(&mut self, codes: Codes, own: i32) {
        let mut start = 0u32;
        for code in codes {
            let long = u32::from(code >> 8);
            if i32::from(code & 255) - ZERO == own {
                return self.put(start >> (32 - long), long);
            }
            start = start.wrapping_add(1 << (32 - long));
        }
        assert!(codes.is_empty(), "{own} has no code");
    }

    pub(crate) fn align(&mut self, bytes: usize) {
        while !self.count.is_multiple_of(8 * bytes) {
            self.put(0, 1);
        }
    }
}

/// What a frame of the core is to be.
#[expect(clippy::struct_excessive_bools, reason = "each is a bit of the stream")]
#[derive(Clone, Debug)]
pub(crate) struct Wish {
    pub(crate) mode: usize,
    pub(crate) low: u32,
    pub(crate) goes_on: bool,
    pub(crate) is_exact: bool,
    pub(crate) is_fine: bool,
    pub(crate) has_sums: bool,
    pub(crate) has_marks: bool,
    pub(crate) are_sums: [bool; 2],
    /// How many times eight numbers each part has.
    pub(crate) parts: Vec<usize>,
    pub(crate) channels: Vec<Channel>,
    /// Of each part.
    pub(crate) lows: Vec<Vec<i32>>,
    pub(crate) low_scale: u32,
    /// What comes after the sound in the frame: its kind (table 5-6), and its bytes.
    pub(crate) after: Option<(u32, Vec<u8>)>,
}

/// How a channel is stored, and what it has.
#[derive(Clone, Debug, Default)]
pub(crate) struct Channel {
    pub(crate) bands: usize,
    pub(crate) vectors: usize,
    pub(crate) source: u32,
    pub(crate) books: [usize; 3],
    pub(crate) ways: [u32; 10],
    pub(crate) extra: [u32; 10],
    /// Of each part.
    pub(crate) parts: Vec<Vec<Band>>,
    /// Scales of the bands that another channel has, of each part; and which book is for them.
    pub(crate) joint: (usize, Vec<Vec<i32>>),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Band {
    pub(crate) foretold: Option<u32>,
    pub(crate) size: usize,
    pub(crate) change: i32,
    pub(crate) scales: [i32; 2],
    pub(crate) vector: u32,
    /// Those of a part, eight for each time eight.
    pub(crate) levels: Vec<i32>,
}

/// How many levels a size has.
pub(crate) const COUNTS: [i32; 10] = [3, 5, 7, 9, 13, 17, 25, 33, 65, 129];
pub(crate) const WAYS: [u32; 10] = [1, 3, 3, 3, 3, 7, 7, 7, 7, 7];
const BLOCKS: [u32; 7] = [7, 10, 12, 13, 15, 17, 19];

pub(crate) fn book(size: usize, way: u32) -> Codes {
    let before: u32 = WAYS[..size - 1].iter().sum();
    LEVELS[usize::try_from(before + way).unwrap()]
}

impl Wish {
    /// The bytes of the frame.
    pub(crate) fn frame(&self) -> Vec<u8> {
        let mut to = Writer::default();
        self.write(&mut to);
        to.align(4);
        while to.bytes.len() < 96 {
            to.put(0, 32);
        }
        if let Some((_, own)) = &self.after {
            to.bytes.extend(own);
        }
        let size = u32::try_from(to.bytes.len() - 1).unwrap();
        assert!(size < 1 << 14, "{size}");
        // (It is the 14 bits after the first 46.)
        for bit in 0..14 {
            let own = u8::try_from(size >> (13 - bit) & 1).unwrap();
            to.bytes[(46 + bit) / 8] |= own << (7 - (46 + bit) % 8);
        }
        to.bytes
    }

    fn write(&self, to: &mut Writer) {
        to.put(MARK, 32);
        to.put(0b1_11111, 6);
        to.flag(self.has_sums);
        let times = self.parts.iter().sum::<usize>() * EIGHT;
        to.put(u32::try_from(times - 1).unwrap(), 7);
        to.put(0, 14);
        to.put(u32::try_from(self.mode).unwrap(), 6);
        // 48000 samples a second.
        to.put(13, 4);
        to.put(if self.is_fine { 31 } else { 24 }, 5);
        to.put(0, 5);
        to.put(self.after.as_ref().map_or(0, |own| own.0), 3);
        to.flag(self.after.is_some());
        to.flag(self.has_marks);
        to.put(self.low, 2);
        to.flag(self.goes_on);
        to.put(0, if self.has_sums { 16 } else { 0 });
        to.flag(self.is_exact);
        to.put(7, 4);
        to.put(0, 2);
        to.put(6, 3);
        to.flag(self.are_sums[0]);
        to.flag(self.are_sums[1]);
        to.put(0, 4);
        to.put(u32::try_from(self.parts.len() - 1).unwrap(), 4);
        assert_eq!(self.channels.len(), places(self.mode).len());
        to.put(u32::try_from(self.channels.len() - 1).unwrap(), 3);
        write_plan(to, &self.channels);
        write_parts(to, &self.channels, self, true);
    }
}

pub(crate) fn put_scale(to: &mut Writer, book: usize, own: i32, last: &mut i32) {
    if book < 5 {
        to.code(SCALES[book], own - *last);
    } else {
        to.put(own.cast_unsigned(), if book == 5 { 6 } else { 7 });
    }
    *last = own;
}

/// Writes how a set of channels is stored.
pub(crate) fn write_plan(to: &mut Writer, all: &[Channel]) {
    let small = |own: usize| u32::try_from(own).unwrap();
    all.iter().for_each(|own| to.put(small(own.bands - 2), 5));
    all.iter().for_each(|own| to.put(small(own.vectors - 1), 5));
    all.iter().for_each(|own| to.put(own.source, 3));
    all.iter().for_each(|own| to.put(small(own.books[0]), 2));
    all.iter().for_each(|own| to.put(small(own.books[1]), 3));
    all.iter().for_each(|own| to.put(small(own.books[2]), 3));
    for (kind, ways) in WAYS.iter().enumerate() {
        let long = (ways + 1).trailing_zeros();
        all.iter().for_each(|own| to.put(own.ways[kind], long));
    }
    for (kind, ways) in WAYS.iter().enumerate() {
        for own in all.iter().filter(|own| own.ways[kind] < *ways) {
            to.put(own.extra[kind], 2);
        }
    }
}

/// Writes what the parts of a frame have of a set of channels.
pub(crate) fn write_parts(to: &mut Writer, all: &[Channel], wish: &Wish, is_core: bool) {
    let small = |own: usize| u32::try_from(own).unwrap();
    let sums = |to: &mut Writer| to.put(0, if wish.has_sums { 16 } else { 0 });
    if is_core {
        sums(to);
    }
    for (part, count) in wish.parts.iter().enumerate() {
        if is_core {
            to.put(small(count - 1), 2);
            to.put(0, 3);
        }
        let bands = || all.iter().map(|own| (own, &own.parts[part]));
        for (own, bands) in bands() {
            bands[..own.bands].iter().for_each(|own| to.flag(own.foretold.is_some()));
        }
        for (own, bands) in bands() {
            bands[..own.bands]
                .iter()
                .filter_map(|own| own.foretold)
                .for_each(|own| to.put(own, 12));
        }
        for (own, bands) in bands() {
            for band in &bands[..own.vectors] {
                match own.books[2] {
                    5 => to.put(small(band.size), 4),
                    6 => to.put(small(band.size), 5),
                    book => to.code(SIZES[book], i32::try_from(band.size).unwrap()),
                }
            }
        }
        for (own, bands) in bands().filter(|_| *count > 1) {
            for band in bands[..own.vectors].iter().filter(|own| own.size > 0) {
                to.code(CHANGES[own.books[0]], band.change);
            }
        }
        for (own, bands) in bands() {
            let mut last = 0;
            for (at, band) in bands.iter().enumerate() {
                if at < own.vectors && band.size > 0 || at >= own.vectors && at < own.bands {
                    put_scale(to, own.books[1], band.scales[0], &mut last);
                    if at < own.vectors && band.change > 0 && *count > 1 {
                        put_scale(to, own.books[1], band.scales[1], &mut last);
                    }
                }
            }
        }
        for own in all.iter().filter(|own| own.source > 0) {
            to.put(small(own.joint.0), 3);
        }
        for own in all.iter().filter(|own| own.source > 0) {
            for scale in &own.joint.1[part] {
                // (Not from one to the next.)
                put_scale(to, own.joint.0, *scale, &mut 0);
            }
        }
        sums(to);
        for (own, bands) in bands() {
            for band in bands.iter().take(own.bands).skip(own.vectors) {
                to.put(band.vector, 10);
            }
        }
        if wish.low > 0 && is_core {
            for own in &wish.lows[part] {
                to.put(own.cast_unsigned() & 255, 8);
            }
            to.put(wish.low_scale, 8);
        }
        for eight in 0..*count {
            for (own, bands) in bands() {
                for band in bands[..own.vectors].iter().filter(|own| own.size > 0) {
                    put_levels(to, own, band, &band.levels[eight * EIGHT..][..EIGHT]);
                }
            }
            if wish.has_marks || eight + 1 == *count {
                to.put(0xFFFF, 16);
            }
        }
    }
}

pub(crate) fn put_levels(to: &mut Writer, own: &Channel, band: &Band, levels: &[i32]) {
    if let Some(count) = COUNTS.get(band.size - 1) {
        let way = own.ways[band.size - 1];
        if way < WAYS[band.size - 1] {
            let codes = book(band.size, way);
            return levels.iter().for_each(|own| to.code(codes, *own));
        }
        if let Some(long) = BLOCKS.get(band.size - 1) {
            for four in levels.chunks(4) {
                let code = four.iter().rev().fold(0, |code, own| code * count + own + count / 2);
                to.put(code.cast_unsigned(), *long);
            }
            return;
        }
    }
    let long = u32::try_from(band.size - 3).unwrap();
    levels.iter().for_each(|own| to.put(own.cast_unsigned() & ((1 << long) - 1), long));
}

/// A frame of silence.
pub(crate) fn quiet(mode: usize, low: u32, parts: &[usize]) -> Wish {
    let bands = || vec![Band::default(); BANDS];
    let channel = Channel {
        bands: 2,
        vectors: 2,
        books: [0, 6, 6],
        ways: WAYS,
        parts: parts.iter().map(|_| bands()).collect(),
        ..Channel::default()
    };
    Wish {
        mode,
        low,
        goes_on: false,
        is_exact: true,
        is_fine: false,
        has_sums: false,
        has_marks: false,
        are_sums: [false; 2],
        parts: parts.to_vec(),
        channels: places(mode).iter().map(|_| channel.clone()).collect(),
        lows: parts.iter().map(|own| vec![0; own * 2 * usize::try_from(low).unwrap()]).collect(),
        low_scale: 124,
        after: None,
    }
}

/// A frame of anything, with so many times eight numbers of each band.
pub(crate) fn any(lot: &mut Lot, mode: usize, low: u32, mut eights: usize) -> Wish {
    let flag = |lot: &mut Lot| lot.one_of(2);
    let mut parts = Vec::new();
    while eights > 0 {
        let own = usize::try_from(lot.up_to(3)).unwrap().min(eights - 1) + 1;
        parts.push(own);
        eights -= own;
    }
    let count = places(mode).len();
    let mut channels: Vec<Channel> =
        (0..count).map(|_| channel(lot, u32::try_from(count).unwrap(), parts.len())).collect();
    for at in 0..count {
        let last = match channels[at].source {
            0 => 0,
            own => channels[usize::try_from(own - 1).unwrap()].bands,
        };
        fill(lot, &mut channels[at], &parts, last);
    }
    let long = |own: &usize| own * 2 * usize::try_from(low).unwrap();
    Wish {
        mode,
        low,
        goes_on: flag(lot),
        is_exact: flag(lot),
        is_fine: flag(lot),
        has_sums: flag(lot),
        has_marks: flag(lot),
        are_sums: [flag(lot), flag(lot)],
        lows: parts.iter().map(|own| (0..long(own)).map(|_| level(lot, 256)).collect()).collect(),
        low_scale: lot.up_to(124),
        after: None,
        channels,
        parts,
    }
}

/// Gives a channel all it has, if the one whose waves it has has so many bands.
pub(crate) fn fill(lot: &mut Lot, own: &mut Channel, parts: &[usize], last: usize) {
    let count = last.saturating_sub(own.bands);
    let coarse = own.joint.0 != 6;
    let mut any = || i32::try_from(lot.up_to(if coarse { 40 } else { 60 })).unwrap();
    own.joint.1 = parts.iter().map(|_| (0..count).map(|_| any()).collect()).collect();
    for (part, count) in parts.iter().enumerate() {
        own.parts[part] = (0..BANDS).map(|_| band(lot, own, *count)).collect();
        smooth(own, part);
    }
}

/// One of so many levels.
pub(crate) fn level(lot: &mut Lot, count: i32) -> i32 {
    i32::try_from(lot.up_to(count.cast_unsigned() - 1)).unwrap() - count / 2
}

pub(crate) fn channel(lot: &mut Lot, count: u32, parts: usize) -> Channel {
    let small = |own: u32| usize::try_from(own).unwrap();
    let bands = small(2 + lot.up_to(30));
    Channel {
        bands,
        vectors: if lot.one_of(3) { small(1 + lot.up_to(31)) } else { bands },
        source: if lot.one_of(3) { lot.up_to(count) } else { 0 },
        books: [small(lot.up_to(3)), small(lot.up_to(6)), small(lot.up_to(6))],
        ways: WAYS.map(|own| lot.up_to(own)),
        extra: WAYS.map(|_| lot.up_to(3)),
        parts: vec![Vec::new(); parts],
        joint: (small(lot.up_to(6)), Vec::new()),
    }
}

pub(crate) fn band(lot: &mut Lot, own: &Channel, count: usize) -> Band {
    // (What codes cannot say.)
    let sizes = match own.books[2] {
        5 => 15,
        6 => 26,
        _ => 12,
    };
    let least = u32::from(own.books[2] < 5);
    let size = usize::try_from(least + lot.up_to(sizes - least)).unwrap();
    // (Those with many levels are few: a frame has only so many bytes.)
    let size = if size > 14 && !lot.one_of(6) { 3 } else { size };
    let all = match size {
        0 => 1,
        1..=10 => {
            let is_plain = own.ways[size - 1] == WAYS[size - 1] && size > 7;
            COUNTS[size - 1] - i32::from(is_plain)
        }
        _ => 1 << (size - 3),
    };
    let most = if own.books[1] == 6 { 124 } else { 62 };
    Band {
        foretold: lot.one_of(4).then(|| lot.up_to(4095)),
        size,
        change: if count > 1 && lot.one_of(3) { i32::try_from(lot.up_to(3)).unwrap() } else { 0 },
        scales: [0; 2].map(|_| i32::try_from(lot.up_to(most)).unwrap()),
        vector: lot.up_to(1023),
        levels: (0..count * EIGHT).map(|_| level(lot, all)).collect(),
    }
}

/// Makes scales differ by no more than codes can say, and be where they are in the table.
pub(crate) fn smooth(own: &mut Channel, part: usize) {
    let (vectors, bands) = (own.vectors, own.bands);
    let coarse = own.books[1] < 5;
    let mut last = 0;
    for (at, band) in own.parts[part].iter_mut().enumerate() {
        if coarse && (at < vectors && band.size > 0 || at >= vectors && at < bands) {
            let count = if at < vectors && band.change > 0 { 2 } else { 1 };
            for scale in &mut band.scales[..count] {
                *scale = (*scale).clamp(last - 64, last + 64).clamp(0, 62);
                last = *scale;
            }
        }
    }
}
