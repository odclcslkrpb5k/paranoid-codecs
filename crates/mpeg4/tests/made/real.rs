//! Pictures of `RealVideo` 1 and 2 out of nothing, drawn by lot, as `RealMedia` files have them.

use super::tables::{BESIDE, FILLING, INTER, KINDS, KINDS_INTRA, MOTIONS, PATTERNS};
use super::{Event, Lot, Out, Row, codes, events};
use std::collections::BTreeMap;

/// What a film is to be like.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Real {
    pub(crate) seed: u64,
    /// In samples.
    pub(crate) size: (u32, u32),
    /// Its pictures as they are stored: I, P and B.
    pub(crate) kinds: &'static str,
    /// What it says of its version, and whether motions go farther.
    pub(crate) version: u32,
    pub(crate) has_long: bool,
    /// Another size, in samples, of the pictures from every other I on. (Only `RealVideo` 2 has that.)
    pub(crate) other: Option<(u32, u32)>,
}

struct Maker<'a> {
    out: Out,
    lot: &'a mut Lot,
    is_second: bool,
    kind: char,
    scale: i32,
    /// First numbers are told as differences, and those of these planes were told before.
    firsts: Option<[bool; 3]>,
    beside: &'a BTreeMap<Event, Row>,
    inter: &'a BTreeMap<Event, Row>,
}

impl Maker<'_> {
    fn row(&mut self, own: Row) {
        self.out.put(own.0, own.1);
    }

    fn any(&mut self, all: &BTreeMap<i8, Row>) -> i8 {
        let at = self.lot.below(all.len() as u32) as usize;
        let (value, row) = all.iter().nth(at).unwrap();
        self.row(*row);
        *value
    }

    fn quantity(&mut self) {
        if !self.is_second {
            let step = self.lot.below(4);
            self.scale = (self.scale + [-1, -2, 1, 2][step as usize]).clamp(1, 31);
            self.out.put(step, 2);
        } else if self.kind == 'I' || self.lot.once_in(2) {
            // (With blocks told by those beside them it stays: `FFmpeg` 8.0.1 adds their levels then, and not what these stand for, as §I.3 has it.)
            if self.kind != 'I' {
                self.scale = self.lot.within(1, 31);
            }
            self.out.put(self.scale as u32, 6);
        } else {
            let more = self.lot.below(2);
            self.out.put(2 | more, 2);
            // (Table T.1 of ITU-T H.263.)
            let step = match self.scale {
                1 => [2, 1],
                2..=10 => [-1, 1],
                11..=20 => [-2, 2],
                21..=28 => [-3, 3],
                29 => [-3, 2],
                30 => [-3, 1],
                _ => [-3, -5],
            };
            self.scale += step[more as usize];
        }
    }

    /// The first number of a block of `RealVideo` 1.
    fn first(&mut self, block: usize) {
        let plane = block.saturating_sub(3);
        let Some(firsts) = &mut self.firsts else {
            // (0 and 128 are none in H.263, and there `FFmpeg` complains of them.)
            let own = 1 + self.lot.below(255);
            return self.out.put(if own == 128 { 255 } else { own }, 8);
        };
        if !std::mem::replace(&mut firsts[plane], true) {
            return;
        }
        // What each code begins with, how long that is, and how many bits come after it.
        let light: &[(u32, u32, u32)] = &[
            (0, 2, 0),
            (2, 3, 1),
            (3, 3, 2),
            (4, 3, 3),
            (5, 3, 4),
            (6, 3, 5),
            (14, 4, 6),
            (30, 5, 7),
            (62, 6, 8),
            (126, 7, 9),
            (127, 7, 11),
        ];
        let colour: &[(u32, u32, u32)] = &[
            (0, 2, 0),
            (1, 2, 1),
            (2, 2, 2),
            (6, 3, 3),
            (14, 4, 4),
            (30, 5, 5),
            (62, 6, 6),
            (126, 7, 7),
            (254, 8, 8),
            (510, 9, 9),
        ];
        let all = if plane == 0 { light } else { colour };
        let (code, long, more) = all[self.lot.below(all.len() as u32) as usize];
        self.out.put(code, long);
        if more > 0 {
            let own = self.lot.below(1 << more);
            self.out.put(own, more);
        }
    }

    /// The numbers of a block, from some place on.
    fn steps(&mut self, start: usize, is_beside: bool) {
        let all = if is_beside { self.beside } else { self.inter };
        let mut at = start;
        // (So that nothing is cut off, which each decoder does in its own way.)
        let most = if is_beside { 24 / self.scale } else { 600 / self.scale };
        loop {
            let is_last = at > 40 || self.lot.once_in(5);
            let run = self.lot.below(8) as usize;
            if at + run > 63 {
                at = 41;
                continue;
            }
            let level = (1 + self.lot.below(most.clamp(1, 1023) as u32)) as i32;
            let level = if self.lot.once_in(2) { 1 } else { level };
            let is_less = self.lot.once_in(2);
            let key = (is_last, run as u8, level.min(255) as u8);
            if let Some(own) = all.get(&key).filter(|_| level < 256) {
                self.row(*own);
                self.out.flag(is_less);
            } else {
                self.out.put(3, 7);
                self.out.flag(is_last);
                self.out.put(run as u32, 6);
                let own = if is_less { -level } else { level };
                if level < 128 {
                    self.out.put(own as u32 & 255, 8);
                } else if self.is_second {
                    self.out.put(128, 8);
                    self.out.put(own as u32 & 31, 5);
                    self.out.put(own as u32 >> 5 & 63, 6);
                } else {
                    self.out.put(128, 8);
                    self.out.put(own as u32 & 4095, 12);
                }
            }
            at += run + 1;
            if is_last {
                return;
            }
        }
    }

    fn blocks(&mut self, pattern: u32, is_intra: bool) {
        let is_beside = is_intra && self.is_second && self.kind == 'I';
        for block in 0..6 {
            if is_intra && !is_beside {
                self.first(block);
            }
            if pattern & (32 >> block) > 0 {
                self.steps(usize::from(is_intra && !is_beside), is_beside);
            }
        }
    }

    /// The rest of a macroblock that is made of nothing else.
    fn alone(&mut self, colours: u32, has_scale: bool) {
        if self.is_second && self.kind == 'I' {
            let mode = self.lot.below(3);
            self.out.put([0b0, 0b10, 0b11][mode as usize], [1, 2, 2][mode as usize]);
        }
        let light = self.any(&codes(&PATTERNS)) as u32;
        if has_scale {
            self.quantity();
        }
        self.blocks(light << 2 | colours, true);
    }

    fn motion(&mut self) {
        for _ in 0..2 {
            let own = self.any(&codes(&MOTIONS));
            assert!((-32..=32).contains(&own));
        }
    }

    /// A macroblock of a picture made of the one before. (That at the start of a piece has not four motions: `FFmpeg` 8.0.1 forgets one of those beside it then,
    /// for the pictures between.)
    fn forward(&mut self, is_start: bool) {
        let is_skipped = is_start || self.lot.once_in(5);
        self.out.flag(is_skipped);
        if is_skipped {
            return;
        }
        let kind = self.any(&codes(&KINDS));
        if kind == FILLING {
            return self.forward(is_start);
        }
        let (colours, has_scale) = (kind as u32 & 3, (4..8).contains(&kind) || kind >= 16);
        if kind >= 12 {
            return self.alone(colours, has_scale);
        }
        let light = self.any(&codes(&PATTERNS)) as u32 ^ 15;
        if has_scale {
            self.quantity();
        }
        (0..if kind < 8 { 1 } else { 4 }).for_each(|_| self.motion());
        self.blocks(light << 2 | colours, false);
    }

    /// One of a picture between two others (ITU-T H.263, tables O.1 and O.4).
    fn between(&mut self) {
        // The code, how many motions, whether there are numbers, and whether a scale.
        let all = [
            ("1", 0, false, false),
            ("011", 0, true, false),
            ("00001", 0, true, true),
            ("0100", 1, false, false),
            ("0101", 1, true, false),
            ("000110", 1, true, true),
            ("0010", 1, false, false),
            ("0011", 1, true, false),
            ("000111", 1, true, true),
            ("000100", 2, false, false),
            ("000101", 2, true, false),
            ("000001", 2, true, true),
            ("0000001", 0, true, false),
            ("00000001", 0, true, true),
            ("0000000001", 0, false, false),
        ];
        let at = self.lot.below(all.len() as u32) as usize;
        let (code, motions, has_numbers, has_scale) = all[at];
        self.out.put(u32::from_str_radix(code, 2).unwrap(), code.len() as u32);
        if at == 14 {
            return self.between();
        }
        let is_intra = at >= 12;
        let mut pattern = 0;
        if has_numbers {
            let colours = self.lot.below(4);
            self.row([(0, 1), (0b10, 2), (0b111, 3), (0b110, 3)][colours as usize]);
            let light = self.any(&codes(&PATTERNS)) as u32;
            pattern = (if is_intra { light } else { light ^ 15 }) << 2 | colours;
        }
        if has_scale {
            self.quantity();
        }
        (0..motions).for_each(|_| self.motion());
        self.blocks(pattern, is_intra);
    }

    /// What a piece says before its macroblocks, which are those from `first` to `end`.
    fn head(
        &mut self,
        time: Row,
        size: Option<bool>,
        (first, end): (u32, u32),
        (across, all): (u32, u32),
        rounds_down: bool,
    ) {
        let scale = self.scale as u32;
        if self.is_second {
            self.out.put("I PB".find(self.kind).unwrap() as u32, 2);
            self.out.put(scale, 6);
            self.row(time);
            if let Some(is_other) = size {
                self.out.flag(is_other);
            }
            // (Of up to 48 and 99 macroblocks.)
            self.out.put(first, if all <= 48 { 6 } else { 7 });
            self.out.flag(rounds_down);
            return;
        }
        self.out.put(4 | u32::from(self.kind == 'P') << 1, 3);
        self.out.put(scale, 5);
        if self.firsts.is_some() {
            for _ in 0..3 {
                let first = self.lot.below(256);
                self.out.put(first, 8);
            }
        }
        // (Where the picture begins it need not be said, but for data that looks so.)
        if first > 0 || end < all || self.kind == 'P' {
            self.out.put(first % across, 6);
            self.out.put(first / across, 6);
            self.out.put(end - first, 12);
        }
        self.out.put(0, 3);
    }

    fn block(&mut self, is_start: bool) {
        match self.kind {
            'I' => {
                let kind = self.any(&codes(&KINDS_INTRA));
                if kind == FILLING {
                    return self.block(is_start);
                }
                self.alone(kind as u32 & 3, kind >= 16);
            }
            'P' => self.forward(is_start && self.is_second),
            _ => self.between(),
        }
    }
}

/// The time of a picture, of which there are 25 a second, and with how many bits it is told.
/// (Some films begin where it goes on from 0 again after three pictures, of which two are between others.)
fn number_of(place: usize, is_later: bool, seed: u64) -> Row {
    let time = (place as u32 * 40 + if seed % 2 == 1 { 32_668 } else { 0 }) & 0x7FFF;
    if is_later { ((1 << 13) | (time / 4), 14) } else { (time / 128, 8) }
}

/// What a file says of its pictures, and all of these: each its pieces, with how many they are and where they begin before them.
pub(crate) fn film(asked: Real) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut lot = Lot::new(asked.seed);
    let (width, height) = asked.size;
    let mut setup = vec![0, 0, 0, 34];
    setup.extend(b"VIDORV10");
    setup.extend((width as u16).to_be_bytes());
    setup.extend((height as u16).to_be_bytes());
    setup.extend([0, 12, 0, 0, 0, 0, 0, 25, 0, 0]);
    setup.extend([0, u8::from(asked.other.is_some()), 0, 8 | u8::from(asked.has_long)]);
    setup.extend(asked.version.to_be_bytes());
    if let Some((width, height)) = asked.other {
        setup.extend([(width / 4) as u8, (height / 4) as u8]);
    }
    let mut is_other = true;
    let is_second = asked.version >> 28 == 2;
    let is_later = asked.version >> 20 & 255 >= 2;
    let (beside, inter) = (events(&BESIDE), events(&INTER));
    let kinds: Vec<char> = asked.kinds.chars().collect();
    let mut samples = Vec::new();
    let mut seen = 0;
    for (number, &kind) in kinds.iter().enumerate() {
        // Those between two are stored after both, and seen before the second.
        let place = if kind == 'B' {
            seen += 1;
            seen - 1
        } else {
            seen = number;
            number + kinds[number + 1..].iter().take_while(|own| **own == 'B').count()
        };
        is_other ^= kind == 'I';
        let (width, height) = asked.other.filter(|_| is_other).unwrap_or(asked.size);
        let (across, down) = (width.div_ceil(16), height.div_ceil(16));
        let all = across * down;
        let (mut heads, mut data) = (Vec::new(), Vec::new());
        let rounds_down = kind == 'P' && lot.once_in(2);
        let mut first = 0;
        while first < all {
            let end = if lot.once_in(2) { all } else { (first + 1 + lot.below(all)).min(all) };
            let scale = lot.within(1, 31);
            let has_codes = !is_second && asked.version >> 12 & 255 > 0 && kind == 'I';
            let mut own = Maker {
                out: Out::default(),
                lot: &mut lot,
                is_second,
                kind,
                scale,
                firsts: has_codes.then_some([false; 3]),
                beside: &beside,
                inter: &inter,
            };
            let time = number_of(place, is_later, asked.seed);
            let size = asked.other.map(|_| is_other);
            own.head(time, size, (first, end), (across, all), rounds_down);
            let start = data.len();
            heads.push(start as u32);
            let mut cut = None;
            for at in first..end {
                let from = own.out.data.len() + 4;
                own.block(at == first && first > 0);
                // (Some pieces are cut within a macroblock, and go on in the next without a head: not within the last, or `FFmpeg` 8.0.1 does not see the end.)
                if own.out.data.len() > from && at + 1 < end && own.lot.once_in(4) {
                    cut = Some(from);
                }
            }
            own.out.put(0, 7);
            data.extend(std::mem::take(&mut own.out.data));
            if let Some(cut) = cut {
                heads.push((start + cut) as u32);
            }
            first = end;
        }
        let mut sample = vec![heads.len() as u8 - 1];
        for at in heads {
            sample.extend([1, 0, 0, 0]);
            sample.extend(at.to_le_bytes());
        }
        sample.extend(data);
        samples.push(sample);
    }
    (setup, samples)
}

/// The same as an AVI file: `FFmpeg` reads that if it is told by hand what its codec is.
pub(crate) fn avi(asked: Real, setup: &[u8], samples: &[Vec<u8>]) -> Vec<u8> {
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
    let mut stream = b"vidsRV10".to_vec();
    stream.extend(numbers(&[0, 0, 0, 1, 25, 0, count, 0, u32::MAX, 0, 0, height << 16 | width]));
    let mut form = numbers(&[40 + own.len() as u32, width, height, 24 << 16 | 1]);
    form.extend(b"RV10");
    form.extend(numbers(&[0, 0, 0, 0, 0]));
    form.extend(own);
    let stream = list(b"strl", &[chunk(b"strh", &stream), chunk(b"strf", &form)].concat());
    let heads = list(b"hdrl", &[chunk(b"avih", &head), stream].concat());
    let all: Vec<_> = samples.iter().flat_map(|own| chunk(b"00dc", own)).collect();
    chunk(b"RIFF", &[b"AVI ", &heads[..], &list(b"movi", &all)].concat())
}
