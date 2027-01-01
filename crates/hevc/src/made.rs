//! Streams with tools that `x265` does not have: tiles, samples as they are, slices that depend on others, and those of the
//! range extensions. What the decoder asks for is answered by chance and written down (§9.3.5), so that whatever it can read
//! there is a stream of; `libde265` then says whether it is read as others read it.
//!
//! `libde265` 1.0.16 is wrong in some things by the standard's text, and the streams compared with it are therefore without
//! them (which of them a stream with a checksum shows too is said at the last test here):
//! - offsets at the edges of slices that filters stop at: for colours with fewer samples it takes the wrong slice for that of
//!   the square, and with tiles it compares slices by where they are, and not by which is stored first (`sao.cc`);
//! - a number times the size of its step is kept in 32 bits, which is not enough for more than 8 bits a sample and coarse
//!   steps (`transform.cc`);
//! - blocks larger than 4 by 4 without a transform have steps by the lists, and not all the same (`transform.cc`, §8.6.3);
//! - of which steps a block's colours have it reads one bit, though there may be more than two (`slice.cc`, Table 9-46);
//! - it refuses pictures with more tiles whose rows are apart than it takes for possible (`slice.cc`);
//! - steps of colours with as many rows as light are not kept to 51 (`transform.cc`, §8.6.1);
//! - of the five states that say whether there is something for a colour it has four, and takes the first of others for the
//!   last (`contextmodel.h`, Table 9-22), which is for whole colours split four times;
//! - how large numbers were is not carried on to the next row, nor to slices that depend on others (`slice.cc`, §9.3.2);
//! - lists of steps for whole colours in the largest size (`QMATRIX_A_RExt_Sony_1`).
#![expect(
    clippy::arithmetic_side_effects,
    reason = "a test: made streams and their comparison, where a failure is a test failure"
)]

use crate::bits::Bits;
use crate::cabac::{AFTER, Cabac, LESS};
use crate::frame::Olds;
use crate::grid::Map;
use crate::sets::{Sequence, Settings};
use crate::tree::{self, Carried};
use crate::works::Works;
use crate::{Limits, Picture, Samples, decode, metered, slice};
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// Chance that is the same each time.
#[derive(Clone)]
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        u32::try_from(self.0 >> 40).unwrap()
    }

    /// Less than so many.
    fn below(&mut self, count: u32) -> u32 {
        self.next() % count
    }

    /// Yes, so many times in a hundred.
    fn yes(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }
}

/// Writes what is asked for (§9.3.5).
pub(crate) struct Pen {
    chance: Chance,
    /// For each state how often the value is 1, in a hundred.
    often: Vec<u32>,
    /// How often a value of equal chances is.
    even: u32,
    low: u32,
    range: u32,
    waiting: u32,
    first: bool,
    bits: Vec<bool>,
    /// Where parts begin, but the first.
    parts: Vec<usize>,
    /// For each square, whether the slice ends after it, where it must or must not.
    slice_ends: Vec<Option<bool>>,
    /// The same of what is asked for next.
    end: Option<bool>,
    /// What samples that are stored as they are come from.
    samples: Arc<Vec<u8>>,
}

impl Pen {
    /// One that has written nothing: how often each question is answered with yes, and any other; the samples that are stored
    /// as they are; and after which squares a slice may or must end.
    fn new(
        chance: &mut Chance,
        (often, even): (&[u32], u32),
        samples: &Arc<Vec<u8>>,
        slice_ends: Vec<Option<bool>>,
    ) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            chance: Chance(u64::from(chance.next()) << 20 | u64::from(chance.next())),
            often: often.to_vec(),
            even,
            low: 0,
            range: 510,
            waiting: 0,
            first: true,
            bits: Vec::new(),
            parts: Vec::new(),
            slice_ends,
            end: None,
            samples: samples.clone(),
        }))
    }

    fn put(&mut self, bit: bool) {
        if !std::mem::take(&mut self.first) {
            self.bits.push(bit);
        }
        for _ in 0..std::mem::take(&mut self.waiting) {
            self.bits.push(!bit);
        }
    }

    fn grow(&mut self) {
        while self.range < 256 {
            if self.low < 256 {
                self.put(false);
            } else if self.low >= 512 {
                self.low -= 512;
                self.put(true);
            } else {
                self.low -= 256;
                self.waiting += 1;
            }
            self.range *= 2;
            self.low *= 2;
        }
    }

    pub(crate) fn yes(&mut self, slot: &mut u8, which: usize) -> bool {
        let value = self.chance.yes(self.often[which]);
        let (unlikely, likelier) = (usize::from(*slot >> 1), *slot & 1);
        let less = u32::from(LESS[unlikely][usize::try_from(self.range >> 6 & 3).unwrap()]);
        self.range -= less;
        if u8::from(value) == likelier {
            *slot = if unlikely < 62 { *slot + 2 } else { *slot };
        } else {
            self.low += self.range;
            self.range = less;
            let likelier = if unlikely == 0 { 1 - likelier } else { likelier };
            *slot = AFTER[unlikely] * 2 + likelier;
        }
        self.grow();
        value
    }

    pub(crate) fn bit(&mut self) -> bool {
        let value = self.chance.yes(self.even);
        self.low *= 2;
        if value {
            self.low += self.range;
        }
        if self.low >= 1024 {
            self.low -= 1024;
            self.put(true);
        } else if self.low < 512 {
            self.put(false);
        } else {
            self.low -= 512;
            self.waiting += 1;
        }
        value
    }

    pub(crate) fn ends(&mut self) -> bool {
        let value = self.end.take().unwrap_or_else(|| self.chance.yes(8));
        self.range -= 2;
        if value {
            self.low += self.range;
            self.range = 2;
            self.grow();
            let low = self.low;
            self.put(low >> 9 & 1 == 1);
            self.bits.extend([low >> 8 & 1 == 1, true]);
        } else {
            self.grow();
        }
        value
    }

    /// The byte after the last bit.
    pub(crate) fn next_byte(&self) -> usize {
        self.bits.len().div_ceil(8)
    }

    /// All up to there was samples as they are, or nothing; and it begins anew.
    pub(crate) fn begin(&mut self, at: usize) {
        self.bits.resize(self.next_byte() * 8, false);
        for i in self.bits.len()..at * 8 {
            self.bits.push(self.samples[i / 8] >> (7 - i % 8) & 1 == 1);
        }
        (self.low, self.range, self.waiting, self.first) = (0, 510, 0, true);
    }

    /// What is asked for next is the end of a slice after so many squares, or of a part of one.
    pub(crate) fn end_is_next(&mut self, slice: Option<u32>) {
        let known = slice.and_then(|after| self.slice_ends[usize::try_from(after).unwrap()]);
        self.end = Some(known.unwrap_or_else(|| slice.is_none() || self.chance.yes(4)));
    }

    /// A part begins here.
    pub(crate) fn part(&mut self) {
        self.parts.push(self.next_byte());
    }
}

/// Bits of a header.
#[derive(Default, Clone)]
struct Header(Vec<bool>);

impl Header {
    fn flag(&mut self, v: bool) -> bool {
        self.0.push(v);
        v
    }

    fn number(&mut self, count: u32, v: u32) {
        self.0.extend((0..count).rev().map(|i| v >> i & 1 == 1));
    }

    fn long(&mut self, v: u32) {
        let count = (v + 1).ilog2();
        self.number(count, 0);
        self.number(count + 1, v + 1);
    }

    fn signed(&mut self, v: i32) {
        self.long(if v > 0 { v.unsigned_abs() * 2 - 1 } else { v.unsigned_abs() * 2 });
    }

    /// With the bit that ends it.
    fn bytes(mut self) -> Vec<u8> {
        self.0.push(true);
        bytes(&self.0)
    }
}

fn bytes(bits: &[bool]) -> Vec<u8> {
    let byte = |own: &[bool]| (0..8).fold(0, |v, i| v * 2 + u8::from(own.get(i) == Some(&true)));
    bits.chunks(8).map(byte).collect()
}

/// A unit, with what keeps it from looking like the start of another; and where bytes of it are then.
fn unit(kind: u8, data: &[u8], stream: &mut Vec<u8>) -> Vec<usize> {
    stream.extend([0, 0, 0, 1, kind * 2, 1]);
    let (mut zeros, mut places) = (0, Vec::new());
    for &byte in data {
        if zeros == 2 && byte < 4 {
            stream.push(3);
            zeros = 0;
        }
        places.push(stream.len());
        stream.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    places.push(stream.len());
    places
}

/// Tools of the first edition only, or of the range extensions too; or all there are, with what `libde265` does wrong.
#[derive(Clone, Copy, PartialEq)]
enum Tools {
    First,
    Range,
    All,
}

fn list(header: &mut Header, chance: &mut Chance) {
    for size in 0..4u32 {
        for which in (0..6).step_by(if size == 3 { 3 } else { 1 }) {
            if !header.flag(chance.yes(50)) {
                let most = if size == 3 { which / 3 } else { which };
                header.long(chance.below(most + 1));
                continue;
            }
            if size > 1 {
                header.signed(i32::try_from(chance.below(60)).unwrap() - 7);
            }
            // (No step may be nothing.)
            for i in 0..if size == 0 { 16 } else { 64 } {
                header.signed(if i % 2 == 0 { i32::try_from(chance.below(5)).unwrap() } else { 0 });
            }
        }
    }
}

fn sequence(chance: &mut Chance, tools: Tools, said: &mut String) -> Header {
    let mut own = Header::default();
    own.number(4, 0);
    own.number(3, 0);
    own.flag(true);
    // The profile: that of the first edition, or range extensions; and the level.
    let profile = if tools == Tools::First { 1 } else { 4 };
    own.number(8, profile);
    own.number(32, 1 << (31 - profile));
    own.number(32, 0x9000_0000);
    own.number(16, 0);
    own.number(8, 120);
    own.long(0);
    let layout = if tools == Tools::First { 1 } else { chance.below(4) };
    own.long(layout);
    if layout == 3 {
        own.flag(false);
    }
    let least = 3 + chance.below(2);
    let largest = (least + chance.below(3)).clamp(4, 6);
    let side = |chance: &mut Chance| (1 + chance.below(160 >> least)) << least;
    let (width, height) = (side(chance), side(chance));
    own.long(width);
    own.long(height);
    own.flag(false);
    let depths = if tools == Tools::First { (0, 0) } else { (chance.below(5), chance.below(5)) };
    own.long(depths.0);
    own.long(depths.1);
    own.long(4);
    own.flag(true);
    (0..3).for_each(|_| own.long(0));
    own.long(least - 3);
    own.long(largest - least);
    let small = 2 + chance.below((least - 2).min(2));
    let large = small + chance.below(largest.min(5) - small + 1);
    // (See above: blocks of 64 are split so often only then.)
    let large =
        if layout == 3 && largest == 6 && tools != Tools::All { large.max(3) } else { large };
    own.long(small - 2);
    own.long(large - small);
    own.long(0);
    let deepest = if layout == 3 && tools != Tools::All { 3 } else { 4 };
    own.long(chance.below(largest - small + 1).min(deepest));
    if own.flag((layout != 3 || tools == Tools::All) && chance.yes(30)) && own.flag(chance.yes(60))
    {
        list(&mut own, chance);
    }
    own.flag(false);
    own.flag(chance.yes(60));
    if own.flag(chance.yes(50)) {
        own.number(4, chance.below(8 + depths.0));
        own.number(4, chance.below(8 + depths.1));
        let most = largest.min(5);
        let small = least.min(most);
        own.long(small - 3);
        own.long(chance.below(most - small + 1));
        own.flag(chance.yes(50));
    }
    own.long(0);
    own.flag(false);
    own.flag(false);
    own.flag(chance.yes(50));
    own.flag(false);
    if own.flag(tools != Tools::First) {
        own.flag(true);
        own.number(7, 0);
        for on in [true, true, true, true, false, true, false, true, false] {
            own.flag(on && chance.yes(50));
        }
    }
    write!(said, "{width}x{height} layout {layout} depths {depths:?} blocks {least}-{largest} ")
        .unwrap();
    own
}

fn settings(chance: &mut Chance, tools: Tools, sequence: &Sequence, said: &mut String) -> Header {
    let mut own = Header::default();
    own.long(0);
    own.long(0);
    let all = tools == Tools::All;
    let goes_on = all || !sequence.range.sizes_kept;
    own.flag(goes_on && chance.yes(70));
    own.flag(false);
    own.number(3, 0);
    own.flag(chance.yes(50));
    own.flag(false);
    own.long(0);
    own.long(0);
    // (See above: steps of colours are up to 16 more, and those of so many bits a sample 6 for each over 8.)
    let depth = i32::from(sequence.format.depth.max(sequence.format.colour_depth)) - 8;
    let whole_rows = !sequence.format.grey && !sequence.format.halved.1;
    let coarse = if all {
        15
    } else if depth > 0 {
        43 - 6 * depth - 26 - 5
    } else if whole_rows {
        4
    } else {
        15
    };
    own.signed((coarse - i32::try_from(chance.below(30)).unwrap()).max(-21));
    own.flag(chance.yes(30));
    let skips = own.flag(chance.yes(60));
    let deep = sequence.blocks.1 - sequence.blocks.0 + 1;
    if own.flag((all || depth == 0 && !whole_rows) && chance.yes(60)) {
        own.long(chance.below(deep));
    }
    let steps = |own: &mut Header, chance: &mut Chance| {
        own.signed(i32::try_from(chance.below(13)).unwrap() - 6);
        own.signed(i32::try_from(chance.below(13)).unwrap() - 6);
    };
    steps(&mut own, chance);
    own.flag(chance.yes(50));
    own.number(2, 0);
    own.flag(chance.yes(40));
    let side = |v: u32| v.div_ceil(1 << sequence.blocks.1);
    let (across, down) = (side(sequence.size.0), side(sequence.size.1));
    let tiled = own.flag(across.max(down) > 1 && chance.yes(50));
    let rows_apart = own.flag((all || !tiled) && goes_on && chance.yes(40));
    write!(said, "tiles {tiled} rows {rows_apart} ").unwrap();
    if tiled {
        let counts = (1 + chance.below(across.min(4)), 1 + chance.below(down.min(4)));
        let counts =
            if counts == (1, 1) { if across > 1 { (2, 1) } else { (1, 2) } } else { counts };
        own.long(counts.0 - 1);
        own.long(counts.1 - 1);
        if !own.flag(chance.yes(50)) {
            for (mut all, count) in [(across, counts.0), (down, counts.1)] {
                for left in (1..count).rev() {
                    let own_side = 1 + chance.below(all - left);
                    own.long(own_side - 1);
                    all -= own_side;
                }
            }
        }
        own.flag(chance.yes(50));
    }
    own.flag(chance.yes(50) || !all && stops_wrong(sequence, tiled));
    if own.flag(chance.yes(60)) {
        own.flag(chance.yes(50));
        if !own.flag(chance.yes(30)) {
            own.signed(i32::try_from(chance.below(13)).unwrap() - 6);
            own.signed(i32::try_from(chance.below(13)).unwrap() - 6);
        }
    }
    if own.flag(sequence.scaling.is_some() && chance.yes(30)) {
        list(&mut own, chance);
    }
    own.flag(false);
    own.long(0);
    own.flag(false);
    if own.flag(tools != Tools::First) {
        own.flag(true);
        own.number(7, 0);
        if skips {
            own.long(if sequence.scaling.is_some() && !all { 0 } else { chance.below(4) });
        }
        let whole = !sequence.format.grey && !sequence.format.halved.0;
        own.flag(whole && chance.yes(70));
        if own.flag(!sequence.format.grey && chance.yes(60)) {
            own.long(chance.below(deep));
            let count = chance.below(if all { 6 } else { 2 });
            own.long(count);
            (0..=count).for_each(|_| steps(&mut own, chance));
        }
        let most = |depth: u8| u32::from(depth.saturating_sub(10)) + 1;
        own.long(chance.below(most(sequence.format.depth)));
        own.long(chance.below(most(sequence.format.colour_depth)));
    }
    own
}

/// What a slice's header says, up to where its parts begin.
fn header(
    (chance, tools): (&mut Chance, Tools),
    (from, dependent): (u32, bool),
    (sequence, settings, count): (&Sequence, &Settings, u32),
) -> Header {
    let mut own = Header::default();
    own.flag(from == 0);
    own.flag(false);
    own.long(0);
    if from > 0 {
        if settings.dependent {
            own.flag(dependent);
        }
        own.number((count - 1).bit_width(), from);
    }
    if dependent {
        return own;
    }
    own.long(2);
    let mut some = false;
    if sequence.offsets {
        some |= own.flag(chance.yes(80));
        if !sequence.format.grey {
            some |= own.flag(chance.yes(80));
        }
    }
    own.signed(i32::try_from(chance.below(11)).unwrap() - 5);
    if settings.slice_colour_steps {
        own.signed(i32::try_from(chance.below(9)).unwrap() - 4);
        own.signed(i32::try_from(chance.below(9)).unwrap() - 4);
    }
    if settings.some_colour_steps.is_some() {
        own.flag(chance.yes(80));
    }
    let mut off = settings.strengths.off;
    if settings.own_strengths && own.flag(chance.yes(50)) {
        off = own.flag(chance.yes(30));
        if !off {
            own.signed(i32::try_from(chance.below(13)).unwrap() - 6);
            own.signed(i32::try_from(chance.below(13)).unwrap() - 6);
        }
    }
    if settings.across_slices && (some || !off) {
        let wrong = tools != Tools::All && stops_wrong(sequence, settings.tiles.is_some());
        own.flag(chance.yes(50) || wrong);
    }
    own
}

/// Whether `libde265` is wrong where filters stop at slices.
fn stops_wrong(sequence: &Sequence, tiled: bool) -> bool {
    sequence.offsets && (tiled || sequence.format.halved.0)
}

/// What others may want to know of all layers: that there is one, and nothing more of it.
fn layers() -> Header {
    let mut all = Header::default();
    all.number(4, 0);
    all.number(2, 3);
    all.number(6, 0);
    all.number(3, 0);
    all.flag(true);
    all.number(16, 0xFFFF);
    all.number(8, 1);
    all.number(32, 0x6000_0000);
    all.number(32, 0x9000_0000);
    all.number(16, 0);
    all.number(8, 120);
    all.flag(true);
    all.long(4);
    all.long(0);
    all.long(0);
    all.number(6, 0);
    all.long(0);
    all.number(2, 0);
    all
}

/// The square that is stored after so many others.
fn stored(map: &Map, after: u32) -> u32 {
    map.grid.stored(after).unwrap()
}

/// Of each square: whether it is the first of a tile, whether that of a row that is apart, and its tile.
fn places_of(map: &Map, rows_apart: bool) -> Vec<(bool, bool, u32)> {
    let place = |after| map.grid.place(stored(map, after));
    (0..map.grid.count())
        .map(|after| {
            let (_, tile, begins) = place(after);
            let first = after == 0 || place(after - 1).1 != tile;
            (first, rows_apart && stored(map, after) % map.grid.across == begins, tile)
        })
        .collect()
}

/// Where parts of a slice begin is told by how long they are as they are stored.
fn tell_parts(whole: &mut Header, data: &[u8], parts: &[usize]) {
    let starts = unit(19, data, &mut Vec::new());
    whole.long(u32::try_from(parts.len()).unwrap());
    if !parts.is_empty() {
        whole.long(19);
        let mut last = 0;
        for &part in parts {
            whole.number(20, u32::try_from(starts[part] - starts[last] - 1).unwrap());
            last = part;
        }
    }
}

/// How often each question is answered with yes, of a hundred times.
fn often(chance: &mut Chance) -> Vec<u32> {
    let mut often: Vec<u32> = (0..crate::cabac::OF_OTHERS).map(|_| 10 + chance.below(70)).collect();
    // (Steps that differ too much are of no stream.)
    often[crate::cabac::STEP + 1] = 30;
    // (Rough pictures are clipped everywhere: most have few numbers.)
    if chance.yes(70) {
        often[crate::cabac::THERE..crate::cabac::ABOVE_ONE].iter_mut().for_each(|own| *own /= 3);
    }
    often
}

/// A stream by this chance, and what it is; or nothing where chance made what no stream may have.
fn stream(seed: u64, tools: Tools) -> Option<(Vec<u8>, String)> {
    let chance = &mut Chance(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    chance.next();
    let mut said = format!("{seed}: ");
    let mut out = Vec::new();
    unit(32, &layers().bytes(), &mut out);
    let data = sequence(chance, tools, &mut said).bytes();
    unit(33, &data, &mut out);
    let sequence = Sequence::read(&mut Bits::new(&data)).unwrap().1;
    let data = settings(chance, tools, &sequence, &mut said).bytes();
    unit(34, &data, &mut out);
    let settings = Settings::read(&mut Bits::new(&data)).unwrap().1;

    let mut map = Map::new(&sequence, &settings, None).unwrap();
    let mut works = Works::default();
    let old = Olds::new(&sequence, 0).unwrap();
    let mut carried = Carried::default();
    let samples: Arc<Vec<u8>> =
        Arc::new((0..1 << 19).map(|_| chance.next().to_le_bytes()[0]).collect());
    let often = often(chance);
    let even = 30 + chance.below(25);
    let count = map.grid.count();
    let map_places = places_of(&map, settings.rows_apart);
    let (mut after, mut slices, mut whole_from) = (0, 0, 0);
    let place = |after: u32| map_places[usize::try_from(after).unwrap()];
    while after < count {
        let from = stored(&map, after);
        // A slice, and each part of it, has whole tiles or is in one; and where rows are apart, whole rows or is in one
        // (§6.3.1, §7.4.7.1).
        let begins = |after: u32, from: u32| {
            place(after).0 && !place(from).0 || place(after).1 && !place(from).1
        };
        let must = place(whole_from).2 != place(after).2 && !place(after).0;
        let may = after > 0 && settings.dependent && !begins(after, whole_from);
        let dependent = may && (must || chance.yes(60));
        if !dependent {
            whole_from = after;
        }
        let slice_ends = (0..count)
            .map(|i| match i + 1 {
                next if next == count => Some(true),
                next if begins(next, after) || begins(next, whole_from) => Some(true),
                next if !place(next).0 && place(i).2 != place(after).2 => Some(false),
                _ => None,
            })
            .collect();
        let start = header((chance, tools), (from, dependent), (&sequence, &settings, count));
        let mut read = start.clone();
        if settings.tiles.is_some() || settings.rows_apart {
            read.long(0);
        }
        let read = read.bytes();
        let mut bits = Bits::new(&read);
        let (first, _) = slice::begin(&mut bits, 19).unwrap();
        let sets = (&sequence, &settings, map.grid.count());
        let (_, _, own) = slice::read(
            &mut bits,
            (19, first),
            sets,
            carried.slice,
            &mut slice::Between::default(),
        )
        .unwrap();
        carried.slice = Some(own);
        let pen = Pen::new(chance, (&often, even), &samples, slice_ends);
        let mut cabac = Cabac::new(&samples);
        cabac.pen = Some(pen.clone());
        let begun = tree::begin((own, from, dependent, None), cabac, &mut map, &carried);
        let mut slicing = Some(begun.unwrap());
        while let Some(own) = slicing.take() {
            let sets = (&sequence, &settings);
            let (map, works) = (&mut map, &mut works);
            let goes_on: &dyn Fn() -> bool = &|| false;
            let all = (&mut carried, Some(&old), goes_on);
            slicing = tree::go_on(sets, own, (&samples, None), (map, works), all, None).ok()?.1;
        }
        let pen = pen.lock().unwrap();
        let data = bytes(&pen.bits);
        let mut whole = start.clone();
        if settings.tiles.is_some() || settings.rows_apart {
            tell_parts(&mut whole, &data, &pen.parts);
        }
        let mut whole = whole.bytes();
        whole.extend(data);
        unit(19, &whole, &mut out);
        slices += 1;
        while after < count && map.slice(stored(&map, after)).is_some() {
            after += 1;
        }
    }
    write!(
        said,
        "slices {slices} {:?} skips {} {} exact {} light {} lists {} stored {} some {:?}",
        sequence.range,
        settings.skips,
        settings.largest_skip,
        settings.exact,
        settings.from_light,
        sequence.scaling.is_some(),
        sequence.stored.is_some(),
        settings.some_colour_steps.map(|own| (own.depth, own.count))
    )
    .unwrap();
    Some((out, said))
}

/// A picture as tools/reference/hevc.c writes it.
fn written(ours: &Picture) -> Vec<u8> {
    let format = ours.format;
    let layout = match (format.grey, format.halved) {
        (true, _) => 0,
        (_, (true, true)) => 1,
        (_, (true, false)) => 2,
        _ => 3,
    };
    let mut all =
        format!("{} {} {} {layout}\n", ours.width, ours.height, format.depth).into_bytes();
    for (number, plane) in ours.planes.iter().enumerate() {
        let depth = if number == 0 { format.depth } else { format.colour_depth };
        match &plane.samples {
            Samples::Narrow(own) => all.extend(own),
            Samples::Wide(own) => {
                for v in own {
                    all.extend(&v.to_le_bytes()[..if depth > 8 { 2 } else { 1 }]);
                }
            }
        }
    }
    all
}

fn check(tools: Tools, count: u64) {
    let program = std::env::temp_dir().join(format!(
        "de265-made-{}-{}",
        std::process::id(),
        tools == Tools::Range
    ));
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/hevc.c");
    let built = Command::new("cc")
        .args(["-O1", "-o"])
        .arg(&program)
        .args([source, "-lde265"])
        .status()
        .unwrap();
    assert!(built.success(), "the reference does not compile");
    let (mut made, mut wrong) = (0, String::new());
    for seed in 0..count {
        let Some((data, said)) = stream(seed, tools) else { continue };
        made += 1;
        let units: Vec<&[u8]> = crate::units(&data).collect();
        let ours = decode(&units, Limits::default()).unwrap();
        assert!(ours.complete, "{said}");
        let mut child = Command::new(&program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&data).unwrap();
        let theirs = child.wait_with_output().unwrap();
        let ours = written(&ours);
        let first = ours.iter().zip(&theirs.stdout).position(|(a, b)| a != b);
        if first.is_some() || ours.len() != theirs.stdout.len() {
            let why = String::from_utf8_lossy(&theirs.stderr);
            writeln!(wrong, "{said}: {first:?} of {} {why}", ours.len()).unwrap();
        }
    }
    std::fs::remove_file(&program).unwrap();
    assert!(wrong.is_empty(), "of {made}:\n{wrong}");
    assert!(made * 2 > count, "only {made} of {count} are streams");
}

#[test]
fn tools_of_the_first_edition() {
    check(Tools::First, 1000);
}

#[test]
fn tools_of_the_range_extensions() {
    check(Tools::Range, 1000);
}

/// A stream with one bit of its last slice wrong, in its header or anywhere, or with that slice cut short.
fn damaged(units: &[&[u8]], chance: &mut Chance) -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = units.iter().map(|own| own.to_vec()).collect();
    let last = all.last_mut().unwrap();
    let len = u32::try_from(last.len()).unwrap();
    // (Where rows begin is said within the first 60 bytes or so; the last 4 are at the slice's end.)
    let way = chance.below(4);
    if way == 3 {
        last.truncate(last.len() - 1 - usize::try_from(chance.below(4)).unwrap());
        return all;
    }
    let at = match way {
        0 => 2 + chance.below(60.min(len - 2)),
        1 => 2 + chance.below(len - 2),
        _ => len - 1 - chance.below(4.min(len - 2)),
    };
    last[usize::try_from(at).unwrap()] ^= 1 << chance.below(8);
    all
}

/// Whichever thread is ahead, and wherever it leaves a row, what is read is the same.
#[test]
fn rows_read_in_turns_give_what_they_give_one_after_the_other() {
    let chance = &mut Chance(0x9E37_79B9);
    // How often rows were read apart; and how often not all of them were as they had to be.
    let (mut apart, mut refused) = (0, 0);
    for seed in 0..200 {
        let Some((data, said)) = stream(seed, Tools::First) else { continue };
        let units: Vec<&[u8]> = crate::units(&data).collect();
        // (The first two times it is whole; and at the end, but that it is said wrongly where a row begins.)
        for turn in 0..40 {
            let own = if (2..12).contains(&turn) {
                damaged(&units, chance)
            } else {
                units.iter().map(|own| own.to_vec()).collect()
            };
            let own: Vec<&[u8]> = own.iter().map(Vec::as_slice).collect();
            let (mut some, mut is_taken) = (false, true);
            let found =
                metered(&own, Limits::default(), &mut 0, (1, 2), |reading, by, kind, data| {
                    let below = |most: usize| {
                        usize::try_from(chance.below(u32::try_from(most).unwrap())).unwrap()
                    };
                    let (more, taken) = reading.in_turns(by, (kind, data), turn >= 12, below)?;
                    some |= taken.is_some();
                    is_taken &= taken != Some(false);
                    Ok(more)
                });
            assert!(found == decode(&own, Limits::default()), "{said}, {turn}");
            assert!(is_taken || turn >= 2, "{said}: a row was not taken");
            if turn == 0 && !some {
                break;
            }
            apart += u32::from(some);
            refused += u32::from(!is_taken);
        }
    }
    assert!(apart > 300 && refused > 60, "{apart} {refused}");
}

/// What all tools together give, as a sum (FNV-1a) of so many pictures.
#[test]
fn all_tools_give_what_they_gave_when_the_sums_of_the_standard_were_right() {
    /// By the code whose pictures had the checksums of ITU-T H.265.1's streams on 2026-12-24. This only says that nothing has
    /// changed: after a change that is right by the standard, and by those streams, it is another number.
    ///
    /// Of what `libde265` does wrong those streams have the lists, and sizes that go on to the next row; pictures of `x265` with
    /// its own checksums have steps of colours over 51. The rest is by the standard's text alone.
    const SUM: u64 = 0xCDC4_E04D_9D65_1963;
    let (mut sum, mut made) = (0xCBF2_9CE4_8422_2325u64, 0);
    for seed in 0..1000 {
        let Some((data, said)) = stream(seed, Tools::All) else { continue };
        made += 1;
        let units: Vec<&[u8]> = crate::units(&data).collect();
        let ours = decode(&units, Limits::default()).unwrap();
        assert!(ours.complete, "{said}");
        for byte in written(&ours) {
            sum = (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        }
    }
    assert!(made > 500, "only {made} are streams");
    assert_eq!(sum, SUM, "{sum:#X}");
}
