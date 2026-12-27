//! Streams of any frames that the standard allows, made by lot; and what `FFmpeg` makes of them.

use std::process::Command;

/// Numbers by lot, the same ones for the same seed.
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % end
    }
}

/// Bits that are written, the first the highest.
#[derive(Default)]
struct Pen {
    bits: Vec<bool>,
}

impl Pen {
    fn put(&mut self, own: usize, long: usize) {
        self.bits.extend((0..long).rev().map(|at| own >> at & 1 == 1));
    }

    fn bytes(&self) -> Vec<u8> {
        let one = |own: &[bool]| {
            own.iter().zip(0..).fold(0, |all, (own, at)| all | u8::from(*own) << (7 - at))
        };
        self.bits.chunks(8).map(one).collect()
    }
}

/// Of the standard's tables of layer II: for so many bands, into how many steps each code says that samples are cut.
type Steps = &'static [(usize, &'static [usize])];
const A: Steps = &[
    (3, &[0, 3, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767, 65535]),
    (8, &[0, 3, 5, 7, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 65535]),
    (12, &[0, 3, 5, 7, 9, 15, 31, 65535]),
    (7, &[0, 3, 5, 65535]),
];
const C: Steps = &[
    (2, &[0, 3, 5, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767]),
    (10, &[0, 3, 5, 9, 15, 31, 63, 127]),
];
const LOW: Steps = &[
    (4, &[0, 3, 5, 7, 9, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383]),
    (7, &[0, 3, 5, 9, 15, 31, 63, 127]),
    (19, &[0, 3, 5, 9]),
];

/// What a stream is: all of its frames have it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Form {
    /// 1 or 2.
    pub(crate) layer: usize,
    pub(crate) is_one: bool,
    /// The codes of its header: how many bits a second, how many samples, and what its channels are.
    pub(crate) speed: usize,
    pub(crate) rate: usize,
    pub(crate) mode: usize,
    /// 1 if a sum follows the header that is right, and 2 if it is wrong.
    pub(crate) sum: usize,
}

const SPEEDS: [[usize; 15]; 4] = [
    [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

impl Form {
    pub(crate) fn any(lot: &mut Lot) -> Self {
        loop {
            let own = Self {
                layer: 1 + lot.below(2),
                is_one: lot.below(3) > 0,
                speed: 1 + lot.below(14),
                rate: lot.below(3),
                mode: lot.below(4),
                sum: lot.below(2),
            };
            // (Layer II of MPEG-1 has no more than 192 for one channel, and no less than 64, with two exceptions, for two.)
            let speed = own.thousands();
            let is_low = speed < 64 || speed == 80;
            let is_allowed = match (own.layer, own.is_one, own.mode) {
                // (Layer I has to have room for what says how its bands are stored.)
                (1, ..) => own.size(0) * 8 >= 48 + 128 * own.channels(),
                (_, true, 3) => speed <= 192,
                (_, true, _) => !is_low,
                _ => true,
            };
            if is_allowed {
                return own;
            }
        }
    }

    fn thousands(self) -> usize {
        SPEEDS[usize::from(!self.is_one) * 2 + self.layer - 1][self.speed]
    }

    fn samples(self) -> usize {
        [44_100, 48_000, 32_000][self.rate] / if self.is_one { 1 } else { 2 }
    }

    /// How many bytes a frame has.
    fn size(self, padding: usize) -> usize {
        let (samples, unit) = if self.layer == 1 { (12_000, 4) } else { (144_000, 1) };
        (samples * self.thousands() / self.samples() + padding) * unit
    }

    pub(crate) fn channels(self) -> usize {
        if self.mode == 3 { 1 } else { 2 }
    }

    fn table(self) -> (Steps, usize) {
        let each = self.thousands() / self.channels();
        match (self.is_one, each, self.rate) {
            (false, ..) => (LOW, 30),
            (true, ..56, 2) => (C, 12),
            (true, ..56, _) => (C, 8),
            (true, 56..=80, _) | (true, _, 1) => (A, 27),
            _ => (A, 30),
        }
    }

    /// A frame with any sound.
    pub(crate) fn frame(self, lot: &mut Lot) -> Vec<u8> {
        let padding = lot.below(2);
        let extension = lot.below(4);
        let size = self.size(padding);
        let mut pen = Pen::default();
        pen.put(0xFFF, 12);
        pen.put(usize::from(self.is_one), 1);
        pen.put(4 - self.layer, 2);
        pen.put(usize::from(self.sum == 0), 1);
        pen.put(self.speed, 4);
        pen.put(self.rate, 2);
        pen.put(padding, 1);
        pen.put(0, 1);
        pen.put(self.mode, 2);
        pen.put(extension, 2);
        pen.put(0, 4);
        if self.sum > 0 {
            pen.put(0, 16);
        }
        let joint = if self.mode == 1 { extension * 4 + 4 } else { 32 };
        let from = pen.bits.len();
        let to = if self.layer == 1 {
            self.first(lot, &mut pen, joint, size * 8)
        } else {
            self.second(lot, &mut pen, joint, size * 8)
        };
        assert!(pen.bits.len() <= size * 8, "{self:?}");
        // (What is left is not looked at.)
        while pen.bits.len() < size * 8 {
            pen.put(lot.below(2), 1);
        }
        if self.sum > 0 {
            let mut sum = 0xFFFF_usize;
            for own in pen.bits[16..32].iter().chain(&pen.bits[from..to]) {
                let is_turned = (sum >> 15 & 1 == 1) != *own;
                sum = (sum << 1 & 0xFFFF) ^ if is_turned { 0x8005 } else { 0 };
            }
            sum ^= self.sum - 1;
            for (at, own) in pen.bits[32..48].iter_mut().enumerate() {
                *own = sum >> (15 - at) & 1 == 1;
            }
        }
        pen.bytes()
    }

    /// Layer I: returns where the bits end that the sum is of.
    fn first(self, lot: &mut Lot, pen: &mut Pen, joint: usize, size: usize) -> usize {
        let channels = self.channels();
        let mut left = size - pen.bits.len() - 32 * 4 * channels;
        let mut codes = [[0; 2]; 32];
        for (band, codes) in codes.iter_mut().enumerate() {
            for channel in 0..channels {
                if channel > 0 && band >= joint {
                    codes[1] = codes[0];
                    continue;
                }
                let own = lot.below(15);
                let twice = if band >= joint { channels } else { 1 };
                let cost = 6 * twice + 12 * (own + 1);
                if own > 0 && cost <= left {
                    left -= cost;
                    codes[channel] = own;
                }
                pen.put(codes[channel], 4);
            }
        }
        let to = pen.bits.len();
        for own in codes.iter().flat_map(|own| &own[..channels]).filter(|own| **own > 0) {
            let _ = own;
            pen.put(lot.below(63), 6);
        }
        for _ in 0..12 {
            for (band, codes) in codes.iter().enumerate() {
                let stored = if band < joint { channels } else { 1 };
                for own in codes[..stored].iter().filter(|own| **own > 0) {
                    pen.put(lot.below((1 << (own + 1)) - 1), own + 1);
                }
            }
        }
        to
    }

    fn second(self, lot: &mut Lot, pen: &mut Pen, joint: usize, size: usize) -> usize {
        let channels = self.channels();
        let (table, count) = self.table();
        let tables: Vec<_> = table.iter().flat_map(|own| vec![own.1; own.0]).take(count).collect();
        let long = |own: &[usize]| own.len().ilog2() as usize;
        let all: usize = tables.iter().map(|own| long(own) * channels).sum();
        let mut left = size - pen.bits.len() - all;
        let bits = |steps: usize| match steps {
            3 => 5,
            5 => 7,
            9 => 10,
            _ => 3 * (steps + 1).ilog2() as usize,
        };
        let mut steps = vec![[0; 2]; count];
        for (band, (own, table)) in steps.iter_mut().zip(&tables).enumerate() {
            for channel in 0..channels {
                if channel > 0 && band >= joint {
                    own[1] = own[0];
                    continue;
                }
                let code = lot.below(table.len());
                let twice = if band >= joint { channels } else { 1 };
                let cost = 20 * twice + 12 * bits(table[code]);
                let is_one = code > 0 && cost <= left;
                if is_one {
                    left -= cost;
                    own[channel] = table[code];
                }
                pen.put(if is_one { code } else { 0 }, long(table));
            }
        }
        let used: Vec<_> =
            steps.iter().flat_map(|own| &own[..channels]).filter(|own| **own > 0).collect();
        let which: Vec<_> = used.iter().map(|_| lot.below(4)).collect();
        for own in &which {
            pen.put(*own, 2);
        }
        let to = pen.bits.len();
        for own in &which {
            for _ in 0..[3, 2, 1, 2][*own] {
                pen.put(lot.below(63), 6);
            }
        }
        for _ in 0..12 {
            for (band, own) in steps.iter().enumerate() {
                let stored = if band < joint { channels } else { 1 };
                for own in own[..stored].iter().filter(|own| **own > 0) {
                    if matches!(own, 3 | 5 | 9) {
                        pen.put(lot.below(own * own * own), bits(*own));
                    } else {
                        for _ in 0..3 {
                            pen.put(lot.below(*own), bits(*own) / 3);
                        }
                    }
                }
            }
        }
        to
    }
}

/// What `FFmpeg` makes of a stream.
pub(crate) fn theirs(name: &str, stream: &[u8], layer: usize) -> Vec<f32> {
    let path = format!("{}/mpa-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, stream).unwrap();
    let decoder = format!("mp{layer}float");
    let own = Command::new("ffmpeg")
        .args(["-v", "error", "-c:a", &decoder, "-f", "mp3", "-i", &path, "-f", "f32le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(own.status.success(), "{}", String::from_utf8_lossy(&own.stderr));
    own.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}
