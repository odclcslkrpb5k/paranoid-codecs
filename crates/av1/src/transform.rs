//! From a transform's numbers to what is left after prediction (§7.13).
#![expect(clippy::many_single_char_names, reason = "names of the specification")]

use crate::tables::{COS128_LOOKUP, TRANSFORM_ROW_SHIFT};
use crate::tile::{at, tx_log2};
use crate::{Error, many};

/// The most numbers a side has.
const SIDE: usize = 64;

/// How many lines are worked on at once, also where there are only four: it takes no longer.
const LINES: usize = 8;

/// So many lines, side by side: the first number of each, the second of each...
type Lines<V> = [[V; LINES]; SIDE];

/// `Round2`.
fn rounded(v: i64, bits: u32) -> i32 {
    let v = v.wrapping_add(1i64.wrapping_shl(bits) / 2).wrapping_shr(bits);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "what is too large goes round"
    )]
    let v = v as i32;
    v
}

fn cosine(angle: usize) -> i16 {
    let table = |which: usize| i16::try_from(at::<i32>(&COS128_LOOKUP, which)).unwrap_or(0);
    let angle = angle & 255;
    match angle {
        0..=64 => table(angle),
        65..=128 => table(128usize.wrapping_sub(angle)).wrapping_neg(),
        129..=192 => table(angle.wrapping_sub(128)).wrapping_neg(),
        _ => table(256usize.wrapping_sub(angle)),
    }
}

/// The `bits` lowest bits the other way round.
fn turned(bits: u32, v: usize) -> usize {
    v.reverse_bits().wrapping_shr(usize::BITS.wrapping_sub(bits))
}

/// How a transform's numbers are kept, and what is done with them: by how many bits they have (§7.13.2.1 says how many
/// they may have at most, everywhere on the way).
trait Kind {
    type Value: Copy + Default;

    fn of(v: i32) -> Self::Value;
    fn whole(v: Self::Value) -> i32;
    /// The nearest number that is no larger than `most`, which is all 16 bits or more.
    fn within(v: i32, most: i32) -> Self::Value;
    /// Sum and difference, no larger than `most`.
    fn both(a: Self::Value, b: Self::Value, most: i32) -> (Self::Value, Self::Value);
    /// The sum of some numbers, each so many times, of 4096.
    fn mixed<const N: usize>(all: [(Self::Value, i16); N]) -> Self::Value;
}

/// 16 bits: columns where samples have 10 at most, and rows where they have 8.
struct Short;
/// 18 bits and a bit or two more on the way: 32 are enough for that and 12 more.
struct Middle;
/// 20 bits, where samples have 12.
struct Long;

/// The nearest number of 16 bits.
fn short(v: i32) -> i16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "it has no more bits"
    )]
    let v = v.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
    v
}

fn both(a: i32, b: i32, most: i32) -> (i32, i32) {
    let least = most.wrapping_neg().wrapping_sub(1);
    // (Neither goes round: they are of 20 bits or so.)
    let within = |v: i32| v.max(least).min(most);
    (within(a.wrapping_add(b)), within(a.wrapping_sub(b)))
}

impl Kind for Short {
    type Value = i16;

    #[inline]
    fn of(v: i32) -> i16 {
        short(v)
    }

    #[inline]
    fn whole(v: i16) -> i32 {
        v.into()
    }

    // (`most` is never less than there is room for.)
    #[inline]
    fn within(v: i32, _: i32) -> i16 {
        short(v)
    }

    #[inline]
    fn both(a: i16, b: i16, _most: i32) -> (i16, i16) {
        // (The most is what there is room for.)
        (a.saturating_add(b), a.saturating_sub(b))
    }

    #[inline]
    fn mixed<const N: usize>(all: [(i16, i16); N]) -> i16 {
        let sum = all.into_iter().fold(2048i32, |sum, (v, much)| {
            sum.wrapping_add(i32::from(v).wrapping_mul(much.into()))
        });
        short(sum.wrapping_shr(12))
    }
}

impl Kind for Middle {
    type Value = i32;

    #[inline]
    fn of(v: i32) -> i32 {
        v
    }

    #[inline]
    fn whole(v: i32) -> i32 {
        v
    }

    #[inline]
    fn within(v: i32, most: i32) -> i32 {
        v.max(most.wrapping_neg().wrapping_sub(1)).min(most)
    }

    #[inline]
    fn both(a: i32, b: i32, most: i32) -> (i32, i32) {
        both(a, b, most)
    }

    #[inline]
    fn mixed<const N: usize>(all: [(i32, i16); N]) -> i32 {
        let sum = all
            .into_iter()
            .fold(2048i32, |sum, (v, much)| sum.wrapping_add(v.wrapping_mul(much.into())));
        sum.wrapping_shr(12)
    }
}

impl Kind for Long {
    type Value = i32;

    fn of(v: i32) -> i32 {
        v
    }

    fn whole(v: i32) -> i32 {
        v
    }

    #[inline]
    fn within(v: i32, most: i32) -> i32 {
        v.max(most.wrapping_neg().wrapping_sub(1)).min(most)
    }

    fn both(a: i32, b: i32, most: i32) -> (i32, i32) {
        both(a, b, most)
    }

    fn mixed<const N: usize>(all: [(i32, i16); N]) -> i32 {
        let sum = all
            .into_iter()
            .fold(0i64, |sum, (v, much)| sum.wrapping_add(i64::from(v).wrapping_mul(much.into())));
        rounded(sum, 12)
    }
}

/// What `make` makes of each two.
#[inline]
fn pairs<V: Copy>(a: [V; LINES], b: [V; LINES], make: impl Fn(V, V) -> V) -> [V; LINES] {
    let mut out = a;
    out.iter_mut().zip(b).for_each(|(slot, b)| *slot = make(*slot, b));
    out
}

/// Some lines of a transform.
struct Work<'a, K: Kind> {
    lines: &'a mut Lines<K::Value>,
    /// The most a sum may be, and the least is one less than that less than nothing.
    most: i32,
}

impl<K: Kind> Work<'_, K> {
    /// `B`: turns two numbers by an angle; `over`: and changes them over.
    #[inline]
    fn turn(&mut self, a: usize, b: usize, angle: usize, over: bool) {
        let (cos, sin) = (cosine(angle), cosine(angle.wrapping_sub(64)));
        if let Ok([a, b]) = self.lines.get_disjoint_mut([a, b]) {
            // (Whole lines are read before any is written: only so is it done to many at once.)
            let (x, y) = (*a, *b);
            let first = pairs(x, y, |x, y| K::mixed([(x, cos), (y, sin.wrapping_neg())]));
            let second = pairs(x, y, |x, y| K::mixed([(x, sin), (y, cos)]));
            (*a, *b) = if over { (second, first) } else { (first, second) };
        }
    }

    /// `H`: sum and difference.
    #[inline]
    fn sum(&mut self, a: usize, b: usize, over: bool) {
        let (a, b) = if over { (b, a) } else { (a, b) };
        let most = self.most;
        if let Ok([a, b]) = self.lines.get_disjoint_mut([a, b]) {
            let (x, y) = (*a, *b);
            *a = pairs(x, y, |x, y| K::both(x, y, most).0);
            *b = pairs(x, y, |x, y| K::both(x, y, most).1);
        }
    }

    fn run(&mut self, wave: Wave, n: u32) {
        match (wave, n) {
            (Wave::Cosines, 2) => self.cosines::<2>(),
            (Wave::Cosines, 3) => self.cosines::<3>(),
            (Wave::Cosines, 4) => self.cosines::<4>(),
            (Wave::Cosines, 5) => self.cosines::<5>(),
            (Wave::Cosines, _) => self.cosines::<6>(),
            (Wave::Sines, 2) => self.four_sines(),
            (Wave::Sines, 3) => self.sines::<3>(),
            (Wave::Sines, _) => self.sines::<4>(),
            (Wave::Plain, n) => self.plain(n),
        }
    }

    /// §7.13.2.3, of 4 to 64 numbers; `n` is which power of two.
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "places of 64 at most, from counters of 32 at most"
    )]
    #[expect(clippy::too_many_lines, reason = "31 steps, as they are written")]
    fn cosines<const N: u32>(&mut self) {
        let n = N;
        for i in 0..1usize.wrapping_shl(n) {
            // (Each two change places once.)
            if let Ok([a, b]) = self.lines.get_disjoint_mut([i, turned(n, i).max(i)]) {
                std::mem::swap(a, b);
            }
        }
        let odd = |i: usize| i & 1 == 1;
        if n == 6 {
            (0..16).for_each(|i| self.turn(32 + i, 63 - i, 63 - 4 * turned(4, i), false));
        }
        if n >= 5 {
            (0..8).for_each(|i| self.turn(16 + i, 31 - i, 6 + 8 * turned(3, 7 - i), false));
        }
        if n == 6 {
            (0..16).for_each(|i| self.sum(32 + i * 2, 33 + i * 2, odd(i)));
        }
        if n >= 4 {
            (0..4).for_each(|i| self.turn(8 + i, 15 - i, 12 + 16 * turned(2, 3 - i), false));
        }
        if n >= 5 {
            (0..8).for_each(|i| self.sum(16 + 2 * i, 17 + 2 * i, odd(i)));
        }
        if n == 6 {
            for i in 0..4 {
                (0..2).for_each(|j| {
                    self.turn(
                        62 - i * 4 - j,
                        33 + i * 4 + j,
                        60 - 16 * turned(2, i) + 64 * j,
                        true,
                    );
                });
            }
        }
        if n >= 3 {
            (0..2).for_each(|i| self.turn(4 + i, 7 - i, 56 - 32 * i, false));
        }
        if n >= 4 {
            (0..4).for_each(|i| self.sum(8 + 2 * i, 9 + 2 * i, odd(i)));
        }
        if n >= 5 {
            for i in 0..2 {
                (0..2).for_each(|j| {
                    self.turn(30 - 4 * i - j, 17 + 4 * i + j, 24 + 64 * j + 32 * (1 - i), true);
                });
            }
        }
        if n == 6 {
            for i in 0..8 {
                (0..2).for_each(|j| self.sum(32 + i * 4 + j, 35 + i * 4 - j, odd(i)));
            }
        }
        (0..2).for_each(|i| self.turn(2 * i, 2 * i + 1, 32 + 16 * i, i == 0));
        if n >= 3 {
            (0..2).for_each(|i| self.sum(4 + 2 * i, 5 + 2 * i, odd(i)));
        }
        if n >= 4 {
            (0..2).for_each(|i| self.turn(14 - i, 9 + i, 48 + 64 * i, true));
        }
        if n >= 5 {
            for i in 0..4 {
                (0..2).for_each(|j| self.sum(16 + 4 * i + j, 19 + 4 * i - j, odd(i)));
            }
        }
        if n == 6 {
            for i in 0..2 {
                (0..4).for_each(|j| {
                    self.turn(61 - i * 8 - j, 34 + i * 8 + j, 56 - i * 32 + (j / 2) * 64, true);
                });
            }
        }
        (0..2).for_each(|i| self.sum(i, 3 - i, false));
        if n >= 3 {
            self.turn(6, 5, 32, true);
        }
        if n >= 4 {
            for i in 0..2 {
                (0..2).for_each(|j| self.sum(8 + 4 * i + j, 11 + 4 * i - j, odd(i)));
            }
        }
        if n >= 5 {
            (0..4).for_each(|i| self.turn(29 - i, 18 + i, 48 + (i / 2) * 64, true));
        }
        if n == 6 {
            for i in 0..4 {
                (0..4).for_each(|j| self.sum(32 + 8 * i + j, 39 + 8 * i - j, odd(i)));
            }
        }
        if n >= 3 {
            (0..4).for_each(|i| self.sum(i, 7 - i, false));
        }
        if n >= 4 {
            (0..2).for_each(|i| self.turn(13 - i, 10 + i, 32, true));
        }
        if n >= 5 {
            for i in 0..2 {
                (0..4).for_each(|j| self.sum(16 + i * 8 + j, 23 + i * 8 - j, odd(i)));
            }
        }
        if n == 6 {
            (0..8).for_each(|i| self.turn(59 - i, 36 + i, if i < 4 { 48 } else { 112 }, true));
        }
        if n >= 4 {
            (0..8).for_each(|i| self.sum(i, 15 - i, false));
        }
        if n >= 5 {
            (0..4).for_each(|i| self.turn(27 - i, 20 + i, 32, true));
        }
        if n == 6 {
            for i in 0..8 {
                self.sum(32 + i, 47 - i, false);
                self.sum(48 + i, 63 - i, true);
            }
        }
        if n >= 5 {
            (0..16).for_each(|i| self.sum(i, 31 - i, false));
        }
        if n == 6 {
            (0..8).for_each(|i| self.turn(55 - i, 40 + i, 32, true));
            (0..32).for_each(|i| self.sum(i, 63 - i, false));
        }
    }

    /// §7.13.2.9, of 4, 8 or 16 numbers.
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "places of 16 at most, from counters of 8 at most"
    )]
    fn sines<const N: u32>(&mut self) {
        let n = N;
        let count = 1usize.wrapping_shl(n);
        let copy = self.first_lines();
        for (i, slot) in (0..count).zip(self.lines.iter_mut()) {
            *slot = at_lines(&copy, if i & 1 == 1 { i ^ 1 } else { (count - 1) ^ i });
        }
        if n == 3 {
            (0..4).for_each(|i| self.turn(2 * i, 2 * i + 1, 60 - 16 * i, true));
            (0..4).for_each(|i| self.sum(i, 4 + i, false));
            (0..2).for_each(|i| self.turn(4 + 3 * i, 5 + i, 48 - 32 * i, true));
        } else {
            (0..8).for_each(|i| self.turn(2 * i, 2 * i + 1, 62 - 8 * i, true));
            (0..8).for_each(|i| self.sum(i, 8 + i, false));
            for i in 0..2 {
                self.turn(8 + 2 * i, 9 + 2 * i, 56 - 32 * i, true);
                self.turn(13 + 2 * i, 12 + 2 * i, 8 + 32 * i, true);
            }
            for j in 0..2 {
                (0..4).for_each(|i| self.sum(8 * j + i, 4 + 8 * j + i, false));
            }
            for j in 0..2 {
                (0..2).for_each(|i| self.turn(4 + 8 * j + 3 * i, 5 + 8 * j + i, 48 - 32 * i, true));
            }
        }
        for j in 0..count / 4 {
            (0..2).for_each(|i| self.sum(4 * j + i, 2 + 4 * j + i, false));
        }
        (0..count / 4).for_each(|i| self.turn(2 + 4 * i, 3 + 4 * i, 32, true));
        let copy = self.first_lines();
        for (i, slot) in (0..count).zip(self.lines.iter_mut()) {
            let bit = |shift: u32| i.wrapping_shr(shift) & 1;
            let (a, b, c, d) = (bit(3), bit(2) ^ bit(3), bit(1) ^ bit(2), bit(0) ^ bit(1));
            let own =
                at_lines(&copy, (d * 8 + c * 4 + b * 2 + a).wrapping_shr(4u32.wrapping_sub(n)));
            *slot = if i & 1 == 1 { own.map(|v| K::mixed([(v, -4096)])) } else { own };
        }
    }

    /// The first 16: all that some waves have.
    fn first_lines(&self) -> [[K::Value; LINES]; 16] {
        self.lines.first_chunk().copied().unwrap_or([[K::Value::default(); LINES]; 16])
    }

    /// §7.13.2.6.
    fn four_sines(&mut self) {
        /// Sines of a ninth of a half turn, two, three and four, of 4096 with what goes before them.
        const SINES: [i16; 4] = [1321, 2482, 3344, 3803];
        let [one, two, three, four] = SINES;
        let [a, b, c, d, ..] = self.lines;
        for (((a, b), c), d) in a.iter_mut().zip(b).zip(c).zip(d) {
            let (x0, x1, x2, x3) = (*a, *b, *c, *d);
            let all =
                |[m0, m1, m2, m3]: [i16; 4]| K::mixed([(x0, m0), (x1, m1), (x2, m2), (x3, m3)]);
            *a = all([one, three, four, two]);
            *b = all([two, three, one.wrapping_neg(), four.wrapping_neg()]);
            *c = all([three, 0, three.wrapping_neg(), three]);
            // (The first two together, without what both have.)
            let last = [
                one.wrapping_add(two),
                three.wrapping_neg(),
                four.wrapping_sub(one),
                two.wrapping_sub(four),
            ];
            *d = all(last);
        }
    }

    /// §7.13.2.15.
    fn plain(&mut self, n: u32) {
        for v in self.lines.iter_mut().take(1usize.wrapping_shl(n)).flatten() {
            *v = K::mixed([(
                *v,
                // Of 4096: the root of 2, 2, twice the root, and 4.
                match n {
                    2 => 5793,
                    3 => 8192,
                    4 => 11_586,
                    _ => 16_384,
                },
            )]);
        }
    }

    /// §7.13.2.10: without loss.
    fn exact(&mut self, shift: u32) {
        let [first, second, third, fourth, ..] = self.lines;
        for (((first, second), third), fourth) in
            first.iter_mut().zip(second).zip(third).zip(fourth)
        {
            let [mut a, mut c, mut d, mut b] =
                [*first, *second, *third, *fourth].map(|v| K::whole(v).wrapping_shr(shift));
            a = a.wrapping_add(c);
            d = d.wrapping_sub(b);
            let e = a.wrapping_sub(d).wrapping_shr(1);
            b = e.wrapping_sub(b);
            c = e.wrapping_sub(c);
            [*first, *second, *third, *fourth] =
                [a.wrapping_sub(b), b, c, d.wrapping_add(c)].map(K::of);
        }
    }
}

fn at_lines<V: Copy + Default>(all: &[[V; LINES]; 16], which: usize) -> [V; LINES] {
    all.get(which).copied().unwrap_or([V::default(); LINES])
}

/// What a line is made of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wave {
    Cosines,
    Sines,
    Plain,
}

/// Which waves a kind of transform has down and across, and whether each goes backwards.
fn waves(kind: u8) -> ((Wave, bool), (Wave, bool)) {
    use Wave::{Cosines, Plain, Sines};
    let (dct, adst, flip, none) = ((Cosines, false), (Sines, false), (Sines, true), (Plain, false));
    match kind {
        0 => (dct, dct),
        1 => (adst, dct),
        2 => (dct, adst),
        3 => (adst, adst),
        4 => (flip, dct),
        5 => (dct, flip),
        6 => (flip, flip),
        7 => (adst, flip),
        8 => (flip, adst),
        10 => (dct, none),
        11 => (none, dct),
        12 => (adst, none),
        13 => (none, adst),
        14 => (flip, none),
        15 => (none, flip),
        _ => (none, none),
    }
}

/// Numbers of a transform, 32 of each column after the other, whatever its size; the rest are 0, and so are they all
/// afterwards. And what is needed on the way, kept so that it need not be made anew each time.
pub(crate) struct Numbers {
    pub(crate) all: Vec<i32>,
    /// How many rows and columns have some that are not 0, from the first on.
    pub(crate) reach: (usize, usize),
    /// For samples of 10 bits at most, and for those of 12.
    short: Room<i16>,
    long: Room<i32>,
}

/// Where rows and columns are made.
struct Room<V> {
    /// What rows are made: of each only as many as are wide.
    rows: Vec<[V; SIDE]>,
    lines: Vec<Lines<V>>,
}

impl<V: Copy + Default> Room<V> {
    fn new() -> Result<Self, Error> {
        let nothing = V::default();
        Ok(Self { rows: many(SIDE, [nothing; SIDE])?, lines: many(1, [[nothing; LINES]; SIDE])? })
    }
}

/// How many numbers [`Numbers::all`] has of each column.
pub(crate) const COLUMN: usize = 32;

/// How a transform is, for both ways.
#[derive(Clone, Copy)]
struct Shape {
    /// How wide and high it is, as powers of two.
    sides: (u32, u32),
    exact: bool,
    /// Bits cut off after the rows.
    shift: u32,
    /// The most there may be in rows and in columns.
    most: (i32, i32),
}

/// Where samples are, what is between two rows, and the most one may be.
struct Out<'o> {
    samples: &'o mut [u16],
    stride: usize,
    white: i16,
}

impl Out<'_> {
    /// Adds a line of so many columns, each its own. (What has more than 16 bits makes black or white of any sample, and so does the most or
    /// the least there is of these.)
    fn add<const L: usize>(&mut self, (x, y): (usize, usize), line: &[i16; L]) {
        let from = y.wrapping_mul(self.stride).wrapping_add(x);
        let row = self.samples.get_mut(from..).unwrap_or_default();
        let white = self.white;
        let added = |slot: &mut u16, v: i16| {
            *slot = slot.cast_signed().saturating_add(v).max(0).min(white).cast_unsigned();
        };
        // (Many at once, but where the picture ends.)
        if let Some(row) = row.first_chunk_mut::<L>() {
            row.iter_mut().zip(line).for_each(|(slot, &v)| added(slot, v));
        } else {
            row.iter_mut().zip(line).for_each(|(slot, &v)| added(slot, v));
        }
    }
}

impl Numbers {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            all: many(COLUMN * COLUMN, 0)?,
            reach: (0, 0),
            short: Room::new()?,
            long: Room::new()?,
        })
    }

    /// Adds what the numbers make to rows of `out`, each `stride` from the next.
    pub(crate) fn add(
        &mut self,
        (tx, kind, exact): (u8, u8, bool),
        out: &mut [u16],
        stride: usize,
        depth: u8,
    ) {
        let (wide_log2, high_log2) = tx_log2(tx);
        let most = |bits: u8| 1i32.wrapping_shl(u32::from(bits).wrapping_sub(1)).wrapping_sub(1);
        let shape = Shape {
            sides: (wide_log2.wrapping_add(2), high_log2.wrapping_add(2)),
            exact,
            shift: if exact { 0 } else { u32::from(at::<u8>(&TRANSFORM_ROW_SHIFT, tx)) },
            most: (most(depth.wrapping_add(8)), most(depth.wrapping_add(6).max(16))),
        };
        let white = 1i16.wrapping_shl(depth.into()).wrapping_sub(1);
        let mut out = Out { samples: out, stride, white };
        if self.reach == (1, 1) && kind == 0 && !exact {
            self.level(shape, &mut out);
        } else {
            let Self { all, reach, short, long } = self;
            match depth {
                8 => {
                    let Room { rows, lines } = short;
                    make_rows::<Short, Short>((all, *reach), rows, lines, shape, kind);
                    make_columns::<Short>(short, reach.0, shape, kind, &mut out);
                }
                10 => {
                    // (Rows have 18 bits on the way, and 16 when they are made.)
                    let (rows, lines) = (&mut short.rows, &mut long.lines);
                    make_rows::<Middle, Short>((all, *reach), rows, lines, shape, kind);
                    make_columns::<Short>(short, reach.0, shape, kind, &mut out);
                }
                _ => {
                    let Room { rows, lines } = long;
                    make_rows::<Long, Middle>((all, *reach), rows, lines, shape, kind);
                    make_columns::<Middle>(long, reach.0, shape, kind, &mut out);
                }
            }
        }
    }

    /// Of the first number alone all samples are the same.
    fn level(&mut self, shape: Shape, out: &mut Out<'_>) {
        let Some(first) = self.all.first_mut() else { return };
        // (The cosine of an eighth of a turn, of 4096.)
        let turned = |v: i32| rounded(i64::from(v).wrapping_mul(2896), 12);
        let v = std::mem::take(first);
        let v = if shape.sides.0.abs_diff(shape.sides.1) == 1 { turned(v) } else { v };
        let v = rounded(turned(v).into(), shape.shift);
        let v = v.max(shape.most.1.wrapping_neg().wrapping_sub(1)).min(shape.most.1);
        let v = short(rounded(turned(v).into(), 4));
        let (wide, high) = (1usize.wrapping_shl(shape.sides.0), 1usize.wrapping_shl(shape.sides.1));
        for y in 0..high {
            for x in (0..wide).step_by(4) {
                out.add((x, y), &[v; 4]);
            }
        }
    }
}

/// Rows from the numbers, as far as there are any; the numbers are 0 afterwards. `K` is for rows on the way, `C` for columns.
fn make_rows<K: Kind, C: Kind>(
    (all, reach): (&mut [i32], (usize, usize)),
    rows: &mut [[C::Value; SIDE]],
    lines: &mut [Lines<K::Value>],
    shape: Shape,
    kind: u8,
) {
    let (_, (wave, back)) = waves(kind);
    let Some(lines) = lines.first_mut() else { return };
    let long = shape.sides.0.abs_diff(shape.sides.1) == 1;
    let wide = 1usize.wrapping_shl(shape.sides.0);
    let most = shape.most.1;
    for (first, rows) in (0..reach.0).step_by(LINES).zip(rows.chunks_mut(LINES)) {
        let mut columns = all.as_chunks_mut::<COLUMN>().0.iter_mut().take(reach.1);
        for line in lines.iter_mut().take(wide) {
            let own =
                columns.next().and_then(|own| own.get_mut(first..)?.first_chunk_mut::<LINES>());
            let own = own.map_or([0; LINES], |own| std::mem::replace(own, [0; LINES]));
            *line = own.map(K::of);
            if long {
                for v in line.iter_mut() {
                    *v = K::mixed([(*v, 2896)]);
                }
            }
        }
        let mut work = Work::<K> { lines, most: shape.most.0 };
        if shape.exact {
            work.exact(2);
        } else {
            work.run(wave, shape.sides.0);
        }
        let half = 1i32.wrapping_shl(shape.shift) / 2;
        for (x, line) in (0..wide).zip(lines.iter()) {
            let x = if back { wide.wrapping_sub(x).wrapping_sub(1) } else { x };
            let line = line
                .map(|v| C::within(K::whole(v).wrapping_add(half).wrapping_shr(shape.shift), most));
            for (row, v) in rows.iter_mut().zip(line) {
                if let Some(slot) = row.get_mut(x) {
                    *slot = v;
                }
            }
        }
    }
}

/// Columns from the first so many rows, and what they make is added.
fn make_columns<K: Kind>(
    room: &mut Room<K::Value>,
    reach: usize,
    shape: Shape,
    kind: u8,
    out: &mut Out<'_>,
) {
    let ((wave, up), _) = waves(kind);
    let Room { rows, lines } = room;
    let Some(lines) = lines.first_mut() else { return };
    let (wide, high) = (1usize.wrapping_shl(shape.sides.0), 1usize.wrapping_shl(shape.sides.1));
    for x in (0..wide).step_by(LINES) {
        let mut rows = rows.iter().take(reach);
        for line in lines.iter_mut().take(high) {
            let own = rows.next().and_then(|row| row.get(x..)?.first_chunk::<LINES>());
            *line = own.copied().unwrap_or([K::Value::default(); LINES]);
        }
        let mut work = Work::<K> { lines, most: shape.most.1 };
        if shape.exact {
            work.exact(0);
        } else {
            work.run(wave, shape.sides.1);
        }
        for (y, line) in (0..high).zip(lines.iter()) {
            let y = if up { high.wrapping_sub(y).wrapping_sub(1) } else { y };
            let line = if shape.exact {
                line.map(|v| short(K::whole(v)))
            } else {
                line.map(|v| short(K::whole(v).wrapping_add(8).wrapping_shr(4)))
            };
            match line.first_chunk::<4>() {
                Some(line) if wide == 4 => out.add((x, y), line),
                _ => out.add((x, y), &line),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, LINES, Long, Middle, SIDE, Short, Wave, Work, cosine};
    use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

    #[test]
    fn cosines_are_those_of_a_whole_turn() {
        for angle in 0..512u16 {
            let exact = (f64::from(angle) * PI / 128.0).cos() * 4096.0;
            assert!((f64::from(cosine(angle.into())) - exact).abs() <= 0.5, "{angle}");
        }
    }

    /// Sums of waves as they are defined, not as steps.
    fn waves(wave: Wave, all: &[i32]) -> Vec<f64> {
        let count = f64::from(u32::try_from(all.len()).unwrap());
        let of = |i: usize| f64::from(u32::try_from(i).unwrap());
        (0..all.len())
            .map(|x| {
                let each = all.iter().enumerate().map(|(k, &v)| {
                    let (x, k) = (of(x), of(k));
                    let much = match wave {
                        Wave::Cosines if k == 0.0 => 1.0 / SQRT_2,
                        Wave::Cosines => ((2.0 * x + 1.0) * k * FRAC_PI_2 / count).cos(),
                        // (Four have waves of their own.)
                        Wave::Sines if all.len() == 4 => {
                            ((x + 1.0) * (2.0 * k + 1.0) * PI / 9.0).sin() * (8.0f64 / 9.0).sqrt()
                        }
                        Wave::Sines | Wave::Plain => {
                            ((2.0 * x + 1.0) * (2.0 * k + 1.0) * FRAC_PI_2 / 2.0 / count).sin()
                        }
                    };
                    much * f64::from(v)
                });
                each.sum()
            })
            .collect()
    }

    fn all_waves<K: Kind>(most: i32) {
        let mut chance = 1u32;
        for (wave, n) in [
            (Wave::Cosines, 2),
            (Wave::Cosines, 3),
            (Wave::Cosines, 4),
            (Wave::Cosines, 5),
            (Wave::Cosines, 6),
            (Wave::Sines, 2),
            (Wave::Sines, 3),
            (Wave::Sines, 4),
        ] {
            // Each number alone, and then all together.
            let count = 1usize << n;
            for which in 0..=count {
                let numbers: Vec<i32> = (0..count)
                    .map(|i| {
                        chance = chance.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                        match which {
                            _ if which == count => {
                                i32::try_from(chance >> 22).unwrap().wrapping_sub(512)
                            }
                            _ if which == i => 4000,
                            _ => 0,
                        }
                    })
                    .collect();
                let mut lines = [[K::of(0); LINES]; SIDE];
                for (line, &v) in lines.iter_mut().zip(&numbers) {
                    *line = [K::of(v); LINES];
                }
                Work::<K> { lines: &mut lines, most }.run(wave, n);
                for (x, (line, exact)) in lines.iter().zip(waves(wave, &numbers)).enumerate() {
                    for &v in line {
                        let far = (f64::from(K::whole(v)) - exact).abs();
                        // (Each of twelve steps is right to a half, and later ones make that more. An angle that is
                        // wrong by the least there is makes a number wrong by 98.)
                        assert!(far < 8.0, "{x} of {count}, {which}: {far}");
                    }
                }
            }
        }
    }

    #[test]
    fn steps_make_the_waves_they_are_for() {
        all_waves::<Short>(i32::from(i16::MAX));
        all_waves::<Middle>((1 << 17) - 1);
        all_waves::<Long>((1 << 19) - 1);
    }
}
