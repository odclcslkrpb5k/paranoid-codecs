//! Which colours a picture has, and which of few are nearest to them.

use crate::paint::{MOST, Palette};
use crate::{CLEAR, Error, Pixel, many, reserve};

/// The colours of a picture, as long as they are few. Found by where they are put: 0 is a free place, and others one more than the colour's number.
pub(crate) struct Few {
    palette: Palette,
    places: [u16; PLACES],
}

/// Places where colours are looked for, and how many bits tell one: four times as many as colours, so that few are in the way of others.
const PLACES: usize = 1 << PLACES_BITS;
const PLACES_BITS: u32 = 10;

impl Few {
    /// The colours of pixels, and the number of each (0 if it is clear), if there are no more than so many. (There is room for the numbers.)
    pub(crate) fn of(own: &[Pixel], most: usize, to: &mut Vec<u8>) -> Option<Palette> {
        let palette = Palette { all: [[0; 3]; MOST], count: 0 };
        let mut few = Self { palette, places: [0; PLACES] };
        let mut last = (CLEAR, 0u8);
        for own in own {
            if *own != last.0 {
                let number =
                    if *own == CLEAR { 0 } else { few.number([own[0], own[1], own[2]], most)? };
                last = (*own, number);
            }
            to.extend_from_slice(&[last.1]);
        }
        Some(few.palette)
    }

    fn number(&mut self, own: [u8; 3], most: usize) -> Option<u8> {
        let [r, g, b] = own;
        // (An odd number, about 2^32 divided by the golden ratio, which spreads them.)
        let from = u32::from_le_bytes([r, g, b, 0]).wrapping_mul(0x9E37_79B1);
        let mut at = usize::try_from(from.wrapping_shr(32u32.wrapping_sub(PLACES_BITS))).ok()?;
        loop {
            let place = self.places.get_mut(at % PLACES)?;
            if let Some(number) = place.checked_sub(1) {
                if self.palette.all.get(usize::from(number)) == Some(&own) {
                    return u8::try_from(number).ok();
                }
                at = at.wrapping_add(1);
            } else {
                let count = self.palette.count;
                if count >= most {
                    return None;
                }
                *self.palette.all.get_mut(count)? = own;
                self.palette.count = count.checked_add(1)?;
                *place = u16::try_from(self.palette.count).ok()?;
                return u8::try_from(count).ok();
            }
        }
    }
}

/// Colours that are almost the same, as one: what it is on average, in sixteenths, and how many pixels have it.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Point {
    own: [u16; 3],
    count: u32,
}

/// Bits of each of red, green and blue that tell which colours are almost the same.
const ALIKE: u32 = 5;
/// The same for finding the nearest one, which needs more.
const FINE: u32 = 6;

/// The place of a colour by so many bits of each.
#[inline]
fn place(own: [u8; 3], bits: u32) -> usize {
    let all = own.iter().fold(0u32, |all, own| {
        all.wrapping_shl(bits) | u32::from(*own).wrapping_shr(8u32.wrapping_sub(bits))
    });
    usize::try_from(all).unwrap_or(0)
}

/// A large number with a point, as near as it can be.
fn real(own: u64) -> f64 {
    let half = |own: u64| f64::from(u32::try_from(own & 0xFFFF_FFFF).unwrap_or(0));
    half(own.wrapping_shr(32)) * 4_294_967_296.0 + half(own)
}

/// Sums of points: how many pixels, how much of each colour, and the squares of that.
#[derive(Clone, Copy, Default)]
struct Sums {
    count: u64,
    own: [u64; 3],
    squares: [u64; 3],
}

impl Sums {
    /// (None is too large: there are less than 2^32 pixels, and numbers have 12 bits.)
    fn add(&mut self, point: &Point) {
        let count = u64::from(point.count);
        self.count = self.count.wrapping_add(count);
        for ((own, square), one) in self.own.iter_mut().zip(&mut self.squares).zip(point.own) {
            let all = count.wrapping_mul(one.into());
            *own = own.wrapping_add(all);
            *square = square.wrapping_add(all.wrapping_mul(one.into()));
        }
    }

    fn of(own: &[Point]) -> Self {
        let mut sums = Self::default();
        for own in own {
            sums.add(own);
        }
        sums
    }

    /// How far all pixels are from what they are on average: the sum of the squares, for one of the colours.
    fn spread(&self, at: usize) -> f64 {
        let (own, square) = (self.own.get(at).copied(), self.squares.get(at).copied());
        let own = real(own.unwrap_or(0));
        (real(square.unwrap_or(0)) - own * own / real(self.count.max(1))).max(0.0)
    }

    fn average(&self) -> [u8; 3] {
        self.own.map(|own| {
            let half = self.count.wrapping_mul(8);
            let own = own.wrapping_add(half).checked_div(self.count.wrapping_mul(16)).unwrap_or(0);
            u8::try_from(own).unwrap_or(255)
        })
    }
}

/// Points that get one colour together: which ones, in which of red, green and blue they differ most, and how much they differ in all.
#[derive(Clone, Copy, Default)]
struct Group {
    from: usize,
    to: usize,
    most: usize,
    spread: f64,
}

impl Group {
    fn of(points: &[Point], from: usize, to: usize) -> Self {
        let sums = Sums::of(points.get(from..to).unwrap_or_default());
        let each = [0usize, 1, 2].map(|at| sums.spread(at));
        let (mut most, mut largest) = (0, each[0]);
        for (at, own) in [(1, each[1]), (2, each[2])] {
            if own > largest {
                (most, largest) = (at, own);
            }
        }
        // (One point cannot be parted.)
        let is_one = to.saturating_sub(from) < 2;
        let spread = if is_one { 0.0 } else { each[0] + each[1] + each[2] };
        Self { from, to, most, spread }
    }

    /// Parts them where the two halves differ least in themselves. Gives the first point of the second half.
    fn part(&self, points: &mut [Point]) -> Option<usize> {
        let at = self.most.min(2);
        let own = points.get_mut(self.from..self.to)?;
        // (In the order of that colour, and else of the others: points are all different.)
        for point in own.iter_mut() {
            point.own.swap(0, at);
        }
        own.sort_unstable();
        for point in own.iter_mut() {
            point.own.swap(0, at);
        }
        let all = Sums::of(own);
        let (sum, count) = (real(*all.own.get(at)?), real(all.count));
        let (mut best, mut most) = (None, -1.0f64);
        let (mut left, mut before) = (0.0f64, 0.0f64);
        for (place, pair) in (self.from..self.to).zip(own.windows(2)) {
            let [point, _] = pair else { break };
            let pixels = f64::from(point.count);
            left += pixels * f64::from(point.own.get(at).copied().unwrap_or(0));
            before += pixels;
            // (The less the halves differ in themselves, the more this is.)
            let after = count - before;
            let right = sum - left;
            let own = left * left / before + right * right / after;
            if own > most {
                (best, most) = (Some(place), own);
            }
        }
        best?.checked_add(1)
    }
}

/// How often colours are moved to the middle of the points that are nearest to them: more hardly makes any of them better.
const TURNS: usize = 4;

/// Chooses so many colours for pixels, 1 to 256.
pub(crate) fn choose(own: &[Pixel], most: usize) -> Result<Palette, Error> {
    let most = most.clamp(1, MOST);
    let mut points = points(own)?;
    // All are one group; and the one that differs most in itself is parted, again and again.
    let mut groups = [Group::default(); MOST];
    groups[0] = Group::of(&points, 0, points.len());
    let mut count = 1usize;
    while count < most {
        let all = groups.iter_mut().take(count);
        let Some(own) = all.reduce(|one, two| if two.spread > one.spread { two } else { one })
        else {
            break;
        };
        if own.spread <= 0.0 {
            break;
        }
        let Some(middle) = own.part(&mut points) else { break };
        let (from, to) = (own.from, own.to);
        *own = Group::of(&points, from, middle);
        if let Some(next) = groups.get_mut(count) {
            *next = Group::of(&points, middle, to);
        }
        count = count.saturating_add(1);
    }
    let mut palette = Palette { all: [[0; 3]; MOST], count };
    for (to, own) in palette.all.iter_mut().zip(&groups).take(count) {
        *to = Sums::of(points.get(own.from..own.to).unwrap_or_default()).average();
    }
    for _ in 0..TURNS {
        let table = Table::of(&palette);
        let mut sums = [Sums::default(); MOST];
        for own in &points {
            let colour = own.own.map(|own| own.saturating_add(8).wrapping_shr(4).to_le_bytes()[0]);
            if let Some(to) = sums.get_mut(usize::from(table.nearest(colour))) {
                to.add(own);
            }
        }
        for (to, own) in palette.all.iter_mut().zip(&sums).filter(|own| own.1.count > 0) {
            *to = own.average();
        }
    }
    Ok(palette)
}

/// Pixels by which of them are almost the same.
fn points(own: &[Pixel]) -> Result<Vec<Point>, Error> {
    let mut all = many(1usize.wrapping_shl(ALIKE.wrapping_mul(3)), (0u32, [0u64; 3]))?;
    for own in own.iter().filter(|own| **own != CLEAR) {
        let own = [own[0], own[1], own[2]];
        if let Some(to) = all.get_mut(place(own, ALIKE)) {
            to.0 = to.0.saturating_add(1);
            for (to, own) in to.1.iter_mut().zip(own) {
                *to = to.wrapping_add(own.into());
            }
        }
    }
    let mut points = Vec::new();
    reserve(
        &mut points,
        all.iter().filter(|own| own.0 > 0).fold(0usize, |count, _| count.saturating_add(1)),
    )?;
    for (count, sums) in all.iter().filter(|own| own.0 > 0) {
        let own = sums.map(|own| {
            let own = own.wrapping_mul(16).checked_div((*count).into()).unwrap_or(0);
            u16::try_from(own).unwrap_or(0)
        });
        points.extend_from_slice(&[Point { own, count: *count }]);
    }
    Ok(points)
}

/// Colours, red, green and blue each on its own, so that many are compared at once. Those that are not there are far from all.
struct Table([[i32; MOST]; 3]);

impl Table {
    /// So far from all that it is never the nearest.
    const NOWHERE: i32 = 10_000;

    fn of(palette: &Palette) -> Self {
        let mut own = [[Self::NOWHERE; MOST]; 3];
        for (at, colour) in (0..usize::MAX).zip(palette.all.iter()).take(palette.count) {
            for (to, own) in own.iter_mut().zip(colour) {
                if let Some(to) = to.get_mut(at) {
                    *to = (*own).into();
                }
            }
        }
        Self(own)
    }

    /// The number of the one that is nearest: the first of them if several are.
    fn nearest(&self, own: [u8; 3]) -> u8 {
        let mut far = [0i32; MOST];
        for (all, own) in self.0.iter().zip(own) {
            let own = i32::from(own);
            for (to, one) in far.iter_mut().zip(all) {
                let by = one.wrapping_sub(own);
                *to = to.wrapping_add(by.wrapping_mul(by));
            }
        }
        let least = far.iter().fold(i32::MAX, |least, own| least.min(*own));
        u8::try_from(far.iter().position(|own| *own == least).unwrap_or(0)).unwrap_or(0)
    }
}

/// Which colour is nearest to any, each looked for only once.
pub(crate) struct Near {
    table: Table,
    palette: Palette,
    /// One more than the number, by the place of the colour; 0 if it is not known yet.
    known: Vec<u16>,
}

impl Near {
    pub(crate) fn new() -> Result<Self, Error> {
        let palette = Palette { all: [[0; 3]; MOST], count: 0 };
        let known = many(1usize.wrapping_shl(FINE.wrapping_mul(3)), 0u16)?;
        Ok(Self { table: Table::of(&palette), palette, known })
    }

    /// Goes on with other colours.
    pub(crate) fn begin(&mut self, palette: &Palette) {
        self.palette = *palette;
        self.table = Table::of(palette);
        self.known.fill(0);
    }

    /// The number of the nearest one, or of one that is almost as near, and what colour it is.
    #[inline]
    pub(crate) fn find(&mut self, own: [u8; 3]) -> (u8, [u8; 3]) {
        let known = self.known.get_mut(place(own, FINE));
        let number = match known {
            Some(known) if *known > 0 => u8::try_from(known.wrapping_sub(1)).unwrap_or(0),
            Some(known) => {
                // (For the middle of all that have this place.)
                let number = self.table.nearest(own.map(|own| own & 0xFC | 2));
                *known = u16::from(number).wrapping_add(1);
                number
            }
            None => 0,
        };
        (number, self.palette.all.get(usize::from(number)).copied().unwrap_or_default())
    }
}
