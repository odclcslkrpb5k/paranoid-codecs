//! Films made by lot, for tests: every kind of cell and code, by the crate's own tables.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "a test, of small numbers"
)]

use crate::tables::{Code, TABLES};

/// Numbers by lot.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, most: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(most)) as u32
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len() as u32) as usize]
    }
}

/// The first part of a side that is cut in two.
fn half(side: usize) -> usize {
    if side <= 8 { 4 } else { (side + 8) / 16 * 8 }
}

/// How large a plane is, in whole blocks.
fn held((width, height): (u32, u32), plane: usize) -> (usize, usize) {
    let by = if plane == 0 { 4 } else { 16 };
    (width.div_ceil(by) as usize * 4, height.div_ceil(by) as usize * 4)
}

/// How a film is made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    pub(crate) size: (u32, u32),
    /// What each picture is: `I` alone, `P` made of the one before, `B` the same and nothing is made of it, `-` none.
    pub(crate) kinds: &'static str,
    /// Of how many cells one is cut, from 0 to 100; how many lines are told at once to have nothing; and how many cells of a `P` have a motion.
    pub(crate) cut: u32,
    pub(crate) empty: u32,
    pub(crate) moved: u32,
    /// The ways in which cells are read.
    pub(crate) ways: &'static [u8],
    /// The number of the first table, 0 or 16.
    pub(crate) first: u8,
    /// How far motions go, and the most that codes are.
    pub(crate) far: u32,
    pub(crate) codes: u32,
}

/// The plainest film with all kinds.
pub(crate) const PLAINEST: Asked = Asked {
    seed: 1,
    size: (64, 48),
    kinds: "IBPBPIPP",
    cut: 60,
    empty: 30,
    moved: 70,
    ways: &[0, 1, 3, 4, 10, 11],
    first: 0,
    far: 20,
    codes: 248,
};

/// Bytes, and codes of two bits among them.
#[derive(Default)]
struct Out {
    own: Vec<u8>,
    at: usize,
    used: u32,
    motions: Vec<[u8; 2]>,
}

impl Out {
    fn code(&mut self, own: u8) {
        if self.used.is_multiple_of(4) {
            self.at = self.own.len();
            self.own.push(0);
        }
        self.own[self.at] |= own << (6 - 2 * (self.used % 4));
        self.used += 1;
    }
}

/// What a plane is made with.
struct Maker<'a> {
    lot: &'a mut Lot,
    asked: Asked,
    is_alone: bool,
    tables: [u8; 16],
    part: usize,
    size: (usize, usize),
    out: Out,
}

/// Where a cell is, and how large.
type Place = [usize; 4];

impl Maker<'_> {
    /// Halves it, or not. `Some(motion)`: whether it has one is said.
    fn part(&mut self, own: Place, motion: Option<bool>) {
        let [x, y, wide, high] = own;
        let must = wide > self.part;
        if must || self.lot.below(100) < self.asked.cut && (wide > 4 || high > 4) {
            let (one, two) = if must || high <= 4 || wide > 4 && self.lot.below(2) == 0 {
                self.out.code(1);
                let first = if must {
                    wide.div_ceil(self.part).div_ceil(2) * self.part
                } else {
                    half(wide)
                };
                ([x, y, first, high], [x + first, y, wide - first, high])
            } else {
                self.out.code(0);
                let first = half(high);
                ([x, y, wide, first], [x, y + first, wide, high - first])
            };
            self.part(one, motion);
            self.part(two, motion);
            return;
        }
        let Some(has_motion) = motion else {
            // (There are at most 256.)
            let is_full = self.out.motions.len() == 256;
            let has_motion = !self.is_alone && !is_full && self.lot.below(100) < self.asked.moved;
            self.out.code(if has_motion { 3 } else { 2 });
            if has_motion {
                // (It stays as it is for all its parts: these may be cut again.)
                let far = self.asked.far;
                let mut go = |at: usize, long: usize, all: usize| {
                    let by = self.lot.below(2 * far + 1) as i32 - far as i32;
                    by.max(-(at as i32)).min((all - long - at) as i32) as i8
                };
                let (right, below) = (go(x, wide, self.size.0), go(y, high, self.size.1));
                let motion = [below.cast_unsigned(), right.cast_unsigned()];
                let count = self.out.motions.len();
                let number = self.lot.below(count as u32 + 1) as usize;
                // (One that was there already, if it does not lead out from here.)
                let fits = |[down, right]: [u8; 2]| {
                    let x = x as i32 + i32::from(right.cast_signed());
                    let y = y as i32 + i32::from(down.cast_signed());
                    let (x, y) = (usize::try_from(x), usize::try_from(y));
                    x.is_ok_and(|x| x + wide <= self.size.0)
                        && y.is_ok_and(|y| y + high <= self.size.1)
                };
                let number = if number < count && fits(self.out.motions[number]) {
                    number
                } else {
                    self.out.motions.push(motion);
                    count
                };
                self.out.own.push(number as u8);
            }
            return self.part(own, Some(has_motion));
        };
        if has_motion && self.lot.below(5) == 0 {
            self.out.code(2);
            self.out.code(0);
            return;
        }
        self.out.code(3);
        self.cell([wide, high], has_motion);
    }

    fn cell(&mut self, [wide, high]: [usize; 2], has_motion: bool) {
        let fits = |way: &u8| match way {
            0 | 1 => true,
            3 | 4 => !has_motion && high % 8 == 0,
            11 => has_motion && high % 8 == 0,
            _ => wide % 8 == 0 && high % 8 == 0,
        };
        let ways: Vec<u8> = self.asked.ways.iter().copied().filter(fits).collect();
        let way = if ways.is_empty() { 0 } else { self.lot.of(&ways) };
        let has_two = matches!(way, 1 | 4);
        // (With a motion it is always one of the first eight: `FFmpeg` changes the picture before for others.)
        let has_all = !has_motion && (has_two || self.asked.first == 0);
        let number = self.lot.below(if has_all { 16 } else { 8 }) as u8;
        self.out.own.push(way << 4 | number);
        let both = self.tables[usize::from(number)];
        let tables = if has_two { [both & 15, both >> 4] } else { [number; 2] };
        let tables = tables.map(|own| &TABLES[usize::from(own + self.asked.first)]);
        let size = (if way == 10 { 8 } else { 4 }, if way < 2 { 4 } else { 8 });
        let mut left = (wide / size.0) * (high / size.1);
        while left > 0 {
            left -= 1;
            let mut line = 0;
            while line < 4 {
                if self.lot.below(100) >= self.asked.empty {
                    let table = tables[line % 2];
                    let mut code = || self.lot.below(self.asked.codes) as u8;
                    let first = code();
                    self.out.own.push(first);
                    if matches!(table[usize::from(first)], Code::Two(_)) {
                        let mut second = code();
                        while matches!(table[usize::from(second)], Code::Four(_)) {
                            second = code();
                        }
                        self.out.own.push(second);
                    }
                    line += 1;
                    continue;
                }
                // Nothing; with a motion it is the same whether nothing is added, or it is left.
                let most = self.lot.below(31).min(left as u32) as u8;
                match self.lot.below(7) {
                    0 if line < 2 => {
                        self.out.own.push(0xFF);
                        line = 2;
                        continue;
                    }
                    1 if line < 3 => {
                        self.out.own.push(0xFE);
                        line = 3;
                        continue;
                    }
                    2 if left > 0 => {
                        self.out.own.push(0xFC);
                        left -= 1;
                    }
                    3 => {
                        self.out.own.extend([0xFB, most + 1]);
                        left -= usize::from(most);
                    }
                    4 if has_motion => {
                        self.out.own.extend([0xFB, 0x20 | (most + 1)]);
                        left -= usize::from(most);
                    }
                    5 if has_motion && line == 0 => self.out.own.push(0xFA),
                    6 if has_motion && line == 0 && left > 0 => {
                        self.out.own.push(0xF9);
                        left -= 1;
                    }
                    _ => self.out.own.push(0xFD),
                }
                line = 4;
            }
        }
    }
}

/// A sample: both heads, and the planes blue, red and light, as films have them.
pub(crate) fn sample(
    number: u32,
    flags: u16,
    (size, first, tables): ((u32, u32), u8, [u8; 16]),
    planes: &[Vec<u8>; 3],
) -> Vec<u8> {
    let [light, blue, red] = planes;
    let [second, third] = [48 + blue.len(), 48 + blue.len() + red.len()];
    let all = (third + light.len()) as u32;
    let mut own = Vec::new();
    for part in [number, 0, number ^ all ^ 0x4652_4D48, all] {
        own.extend(part.to_le_bytes());
    }
    own.extend([32, flags].map(u16::to_le_bytes).concat());
    own.extend((all * 8).to_le_bytes());
    own.extend([first, 18, 0, 0]);
    own.extend([size.1 as u16, size.0 as u16].map(u16::to_le_bytes).concat());
    own.extend([third as u32, second as u32, 48, 0].map(u32::to_le_bytes).concat());
    own.extend(tables);
    for plane in [blue, red, light] {
        own.extend(plane);
    }
    own
}

/// The samples of a film.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut lot = Lot::new(asked.seed);
    // (Where the last was kept that others are made of.)
    let mut last = 0u16;
    let mut samples = Vec::new();
    for (number, kind) in (0..).zip(asked.kinds.chars()) {
        if kind == '-' {
            let mut own = sample(number, 0, (asked.size, 0, [0; 16]), &Default::default());
            // (128 bits: that is how it is told.)
            own[20..24].copy_from_slice(&128u32.to_le_bytes());
            samples.push(own);
            continue;
        }
        let is_alone = kind == 'I';
        let place = if is_alone { 0 } else { 1 - last };
        if kind != 'B' {
            last = place;
        }
        let most = if asked.first == 0 { 16 } else { 8 };
        let tables = std::array::from_fn(|_| (lot.below(most) << 4 | lot.below(most)) as u8);
        let planes = [0, 1, 2].map(|plane| {
            let size = held(asked.size, plane);
            let part = if plane == 0 { 160 } else { 40 };
            let out = Out::default();
            let mut maker = Maker { lot: &mut lot, asked, is_alone, tables, part, size, out };
            maker.part([0, 0, size.0, size.1], None);
            let Out { own, motions, .. } = maker.out;
            let mut all = (motions.len() as u32).to_le_bytes().to_vec();
            all.extend(motions.concat());
            all.extend(own);
            // (`FFmpeg` refuses planes that are very short.)
            all.resize(all.len().next_multiple_of(4).max(32), 0);
            all
        });
        let flags = (u16::from(is_alone) * 5) | (place << 9) | (u16::from(kind == 'B') << 8);
        samples.push(sample(number, flags, (asked.size, asked.first, tables), &planes));
    }
    samples
}
