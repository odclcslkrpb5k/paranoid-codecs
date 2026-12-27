//! Streams of layer III made by lot, for tests, with every tool; and what `FFmpeg` makes of them.
#![expect(clippy::arithmetic_side_effects, reason = "a test: small made streams")]

use crate::codes::{Codes, QA, QB};
use crate::header::Header;
use crate::third::{Layout, PAIRS, Part, RATES, sizes};
use crate::waves::Shape;
use std::process::Command;

/// Numbers by lot, the same ones for the same seed (Knuth's MMIX).
#[derive(Clone)]
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % end
    }

    fn once(&mut self, of: usize) -> bool {
        self.below(of) == 0
    }
}

/// Bits that are written, the first the highest.
#[derive(Clone, Default)]
pub(crate) struct Pen(Vec<bool>);

impl Pen {
    fn put(&mut self, own: usize, long: usize) {
        self.0.extend((0..long).rev().map(|at| own >> at & 1 == 1));
    }

    fn flag(&mut self, own: bool) -> bool {
        self.0.push(own);
        own
    }

    fn bytes(&self) -> Vec<u8> {
        let one = |own: &[bool]| {
            own.iter().zip(0..).fold(0, |all, (own, at)| all | u8::from(*own) << (7 - at))
        };
        self.0.chunks(8).map(one).collect()
    }

    /// Any code of a kind, by lot, short ones more often; returns what it stands for.
    fn any(&mut self, lot: &mut Lot, codes: Codes) -> usize {
        // (As if its first bits were by lot.)
        let next = u32::try_from(lot.below(1 << 24)).unwrap() << 8;
        let mut start = 0u32;
        for own in codes {
            let (long, what) = (own >> 8, own & 255);
            let last = start + ((1 << (32 - long)) - 1);
            if next <= last {
                self.put(usize::try_from(start >> (32 - long)).unwrap(), long.into());
                return what.into();
            }
            start = last.wrapping_add(1);
        }
        panic!("the codes leave nothing over");
    }
}

/// What a stream is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Form {
    /// 3 for MPEG-1, 2 for the lower rates of MPEG-2, and 0 for half of those.
    pub(crate) version: usize,
    /// 0 to 2.
    pub(crate) rate: usize,
    /// 3 for one channel, 1 for two that can be stored as one.
    pub(crate) mode: usize,
    pub(crate) has_sum: bool,
}

pub(crate) struct Maker {
    pub(crate) form: Form,
    lot: Lot,
    /// Bytes at the end of the last frames that are free.
    free: usize,
    /// The shapes of the last blocks, and whether they were mixed: that stays from a start to its stop.
    last: [(Shape, bool); 2],
}

impl Maker {
    pub(crate) fn new(form: Form, seed: u64) -> Self {
        Self { form, lot: Lot(seed), free: 0, last: [(Shape::Long, false); 2] }
    }

    /// Frames that follow each other: their waves begin in those before them wherever there is room.
    pub(crate) fn frames(&mut self, count: usize) -> Vec<Vec<u8>> {
        let mut all: Vec<Vec<u8>> = Vec::new();
        // Of each frame where its own waves can lie.
        let mut room: Vec<(usize, usize)> = Vec::new();
        while all.len() < count {
            // (`FFmpeg` heeds these bits even where the channels are apart, and they mean nothing.)
            let extension = if self.form.mode == 1 { self.lot.below(4) } else { 0 };
            let side = if self.form.version == 3 { [32, 17] } else { [17, 9] };
            let side = side[usize::from(self.form.mode == 3)];
            let form = self.form;
            let head = |speed: usize| {
                let mut pen = Pen::default();
                pen.put(0x7FF, 11);
                pen.put(form.version, 2);
                pen.put(1, 2);
                pen.flag(!form.has_sum);
                pen.put(speed, 4);
                pen.put(form.rate, 2);
                pen.put(0, 2);
                pen.put(form.mode, 2);
                pen.put(extension, 2);
                pen.put(0, 4);
                pen
            };
            let start = 4 + side + if self.form.has_sum { 2 } else { 0 };
            let header = Header::read(&head(1).bytes()).unwrap();
            let last = self.last;
            let (told, mut waves) = self.waves(&header);
            let back = self.free.min(if self.form.version == 3 { 511 } else { 255 });
            // The slowest speed that has room, or a little more.
            let sizes = (1..15).map(|own| (own, Header::read(&head(own).bytes()).unwrap().size));
            let mut enough =
                sizes.filter(|own| own.1 >= start && own.1 - start + back >= waves.len());
            let Some(mut own) = enough.next() else {
                self.last = last;
                continue;
            };
            if self.lot.once(3) {
                own = enough.next().unwrap_or(own);
            }
            let (speed, long) = own;
            let mut pen = head(speed);
            let mut rest = Pen::default();
            rest.put(back, if self.form.version == 3 { 9 } else { 8 });
            rest.0.extend(&told.0);
            assert_eq!(rest.0.len(), side * 8);
            if self.form.has_sum {
                let mut sum = 0xFFFF_usize;
                for own in pen.0[16..].iter().chain(&rest.0) {
                    let is_turned = (sum >> 15 & 1 == 1) != *own;
                    sum = (sum << 1 & 0xFFFF) ^ if is_turned { 0x8005 } else { 0 };
                }
                pen.put(sum, 16);
            }
            pen.0.extend(rest.0);
            let mut frame = pen.bytes();
            assert_eq!(frame.len(), start);
            frame.resize(long, 0);
            all.push(frame);
            room.push((all.len() - 1, start));
            // Into what is free, from the first byte that is told.
            self.free = back + long - start - waves.len();
            let mut left = back;
            for at in (0..all.len()).rev() {
                let from = room[at].1;
                let long = all[at].len() - from;
                // (This frame's own part, and then of those before it as much as is told.)
                if at + 1 == all.len() {
                    let own = waves.split_off(waves.len().min(left));
                    all[at][from..from + own.len()].copy_from_slice(&own);
                    waves.resize(left, 0);
                } else if left > 0 {
                    let part = left.min(long);
                    let own = waves.split_off(left - part);
                    all[at][from + long - part..].copy_from_slice(&own);
                    left -= part;
                }
            }
        }
        all
    }

    /// What a frame tells but for where its waves begin, and those.
    fn waves(&mut self, header: &Header) -> (Pen, Vec<u8>) {
        let kind = header.kind;
        let (mut told, mut waves) = (Pen::default(), Pen::default());
        let halves = if kind.is_one { 2 } else { 1 };
        told.put(
            0,
            match (kind.is_one, kind.channels) {
                (true, 1) => 5,
                (true, _) => 3,
                (false, own) => own,
            },
        );
        let mut shapes = [[(Shape::Long, false); 2]; 2];
        for own in shapes.iter_mut().take(halves) {
            for (own, last) in own.iter_mut().zip(&mut self.last) {
                // (Short blocks come after a start and before a stop: with other ones `FFmpeg` drops the end of the wave before.)
                own.0 = match (last.0, self.lot.once(2)) {
                    (Shape::Start | Shape::Short, true) => Shape::Short,
                    (Shape::Start | Shape::Short, false) => Shape::Stop,
                    (_, true) => Shape::Start,
                    (_, false) => Shape::Long,
                };
                // (Of mixed blocks at 8 kHz every decoder has its own idea.)
                own.1 = match own.0 {
                    Shape::Long => false,
                    Shape::Start => kind.rate != 8_000 && self.lot.once(3),
                    Shape::Short | Shape::Stop => last.1,
                };
                *last = *own;
            }
            // (Those that are stored as one have to be alike.)
            if self.form.mode == 1 {
                own[1] = own[0];
                self.last[1] = self.last[0];
            }
        }
        let mut again = [[false; 4]; 2];
        if kind.is_one {
            for (channel, own) in again.iter_mut().enumerate().take(kind.channels) {
                let is_long = shapes.iter().all(|own| own[channel].0 != Shape::Short);
                for own in own {
                    *own = told.flag(is_long && self.lot.once(3));
                }
            }
        }
        for (half, shapes) in shapes.iter().enumerate().take(halves) {
            for channel in 0..kind.channels {
                let again = if half == 1 { again[channel] } else { [false; 4] };
                self.part(header, channel, (shapes[channel], again), (&mut told, &mut waves));
            }
        }
        while told.0.len() % 8 != if kind.is_one { 7 } else { 0 } {
            told.flag(false);
        }
        while waves.0.len() % 8 != 0 {
            waves.flag(true);
        }
        (told, waves.bytes())
    }

    /// One channel's half of a frame.
    fn part(
        &mut self,
        header: &Header,
        channel: usize,
        ((shape, is_mixed), again): ((Shape, bool), [bool; 4]),
        (told, waves): (&mut Pen, &mut Pen),
    ) {
        let kind = header.kind;
        let lot = &mut self.lot;
        let from = waves.0.len();
        let any = |lot: &mut Lot| {
            let own = lot.below(32);
            if matches!(own, 4 | 14) { 1 } else { own }
        };
        let most = [20, 100, 289][lot.below(3)];
        let mut part = Part {
            pairs: 2 * lot.below(most),
            sizes: lot.below(if kind.is_one { 16 } else { 512 }),
            shape,
            is_mixed,
            codes: std::array::from_fn(|_| any(lot)),
            ..Part::default()
        };
        let layout = Layout::new(kind.rate, &part);
        // (Where the second channel has lines in the last band but one, every decoder has its own idea of the last one's place.)
        let is_placed = header.is_placed && channel == 1;
        let blocks = if layout.long < layout.count { 3 } else { 1 };
        let end = if is_placed { layout.lines(layout.count - 2 * blocks) } else { 576 };
        part.pairs = part.pairs.min(end);
        let mut regions = [lot.below(16), lot.below(8)];
        // (Those of a long block have to end before its last band.)
        regions[1] = regions[1].min(20usize.saturating_sub(regions[0]));
        let bounds = if shape == Shape::Long {
            [layout.lines(regions[0] + 1), layout.lines(regions[0] + regions[1] + 2)]
        } else {
            part.codes[2] = 0;
            part.regions = [if shape == Shape::Short { 9 } else { 8 }, 40];
            [layout.lines(part.first(&layout)), 576]
        };
        let (sizes, groups) = sizes(kind.is_one, is_placed, (&part, &layout));
        for ((size, count), again) in sizes.into_iter().zip(groups).zip(again) {
            for _ in 0..if again { 0 } else { count } {
                // (With the lower rates `FFmpeg` knows no more than 16 places, and not that the last number is none.)
                let end = if is_placed && !kind.is_one && size > 0 {
                    ((1 << size) - 1).min(16)
                } else {
                    1 << size
                };
                waves.put(lot.below(end), size.into());
            }
        }
        // The pairs.
        for at in (0..part.pairs).step_by(2) {
            let region = bounds.iter().take_while(|own| **own <= at).count();
            let (codes, more) = PAIRS[part.codes[region]];
            if codes.is_empty() {
                continue;
            }
            let pair = waves.any(lot, codes);
            for own in [pair >> 4, pair & 15] {
                if own == 15 && more > 0 {
                    // (Not so loud that nothing else is heard.)
                    waves.put(lot.below(1 << more.min(5)), more.into());
                }
                if own > 0 {
                    waves.put(lot.below(2), 1);
                }
            }
        }
        // And fours, as many as there is room for.
        let fours = lot.below(2);
        for _ in 0..lot.below((end - part.pairs) / 4 + 1).min(40) {
            let four = waves.any(lot, if fours == 0 { QA } else { QB });
            for _ in 0..four.count_ones() {
                waves.put(lot.below(2), 1);
            }
        }
        told.put(waves.0.len() - from, 12);
        told.put(part.pairs / 2, 9);
        told.put(130 + lot.below(40), 8);
        told.put(part.sizes, if kind.is_one { 4 } else { 9 });
        if told.flag(shape != Shape::Long) {
            told.put(1 + usize::from(shape != Shape::Start) + usize::from(shape == Shape::Stop), 2);
            told.flag(is_mixed);
            told.put(part.codes[0], 5);
            told.put(part.codes[1], 5);
            (0..3).for_each(|_| told.put(lot.below(8), 3));
        } else {
            part.codes.iter().for_each(|own| told.put(*own, 5));
            told.put(regions[0], 4);
            told.put(regions[1], 3);
        }
        if kind.is_one {
            told.put(lot.below(2), 1);
        }
        told.put(lot.below(2), 1);
        told.put(fours, 1);
    }
}

/// Every rate, once.
pub(crate) fn forms() -> impl Iterator<Item = Form> {
    let versions = [3, 2, 0]
        .into_iter()
        .flat_map(|version| (0..RATES.len() / 3).map(move |rate| (version, rate)));
    versions.flat_map(|(version, rate)| {
        [0, 1, 3].map(|mode| Form { version, rate, mode, has_sum: mode == 1 })
    })
}

/// What `FFmpeg` makes of a stream.
pub(crate) fn theirs(name: &str, stream: &[u8]) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("mp3-{}-{name}", std::process::id()));
    std::fs::write(&path, stream).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-v", "error", "-flags2", "+skip_manual", "-c:a", "mp3float", "-f", "mp3", "-i"])
        .arg(&path)
        .args(["-f", "f32le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let said = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success() && said.is_empty(), "{said}");
    own.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}
