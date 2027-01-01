//! `HuffYUV`, after "Description of the `HuffYUV` (HFYU) Codec" (Roberto Togni): each sample is guessed from those around it, and what is left is stored in codes of
//! several lengths. `FFmpeg` made more of it (`FFVH`): halved rows of colour, tables in each picture, and up to 16 bits.

use crate::codes::{Bits, Code};
use crate::{Colours, Error, Info, Limits, Picture, bytes, finish, size, spend};
use std::sync::atomic::{AtomicBool, Ordering};

/// How long Windows' description of a picture is. What comes after it is the codec's own.
const WINDOWS: usize = 40;
/// Pictures with more lines than this are of two fields, if they do not say anything else.
const LINES_OF_A_FIELD: u32 = 288;
/// The most numbers that have a code. Samples of more bits have the lowest ones as they are.
const NUMBERS: usize = 1 << 14;
/// Units of work for a sample.
const SAMPLE_WORK: u64 = 8;
/// Of a table of codes, for each number in it.
const CODE_WORK: u64 = 60;

/// By what a sample is guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guess {
    Left,
    /// The left, and what is other above than above and left.
    Gradient,
    /// The middle one of the left, the one above, and that of the gradient.
    Median,
}

/// In what order samples are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    /// Two of light and one of each colour in turn. Colours are in each row, or in every second.
    Woven { has_all_rows: bool },
    /// Pixels from the lowest line up; with blue and red less green, or not.
    Pixels { is_less_green: bool },
    /// A plane after the other.
    Planes,
}

/// Decodes pictures. Each stands for itself.
#[derive(Clone, Debug)]
pub struct Decoder {
    limits: Limits,
    info: Info,
    guess: Guess,
    order: Order,
    /// Whether what is above is two lines above.
    has_fields: bool,
    /// The tables; none, if each picture has its own.
    codes: Vec<Code>,
}

/// Tables of how long the codes are, each packed: so many times the same, in three bits of a byte or in a byte of its own.
fn codes(
    data: &mut impl Iterator<Item = u8>,
    count: usize,
    numbers: usize,
) -> Result<Vec<Code>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    let mut long = crate::many(numbers, 0u8)?;
    for _ in 0..count {
        let mut rest = &mut long[..];
        while !rest.is_empty() {
            let own = data.next().ok_or(Error::Truncated)?;
            let times = match own.wrapping_shr(5) {
                0 => data.next().ok_or(Error::Truncated)?,
                times => times,
            };
            let (now, later) = rest
                .split_at_mut_checked(times.into())
                .ok_or(Error::Corrupt("codes for too many numbers"))?;
            now.fill(own & 31);
            rest = later;
        }
        all.push(Code::new(&long)?);
    }
    Ok(all)
}

impl Decoder {
    /// For a film, by all that Windows' description says of its pictures (`strf` in AVI, `CodecPrivate` in Matroska).
    ///
    /// # Errors
    /// [`Error::Unsupported`], [`Error::Corrupt`] and [`Error::Truncated`], for what it says; [`Error::TooLarge`]; [`Error::OutOfMemory`].
    pub fn new(limits: Limits, format: &[u8]) -> Result<Self, Error> {
        let read = |at: usize| format.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own));
        let (Some(width), Some(height), Some(bits)) = (read(4), read(8), read(12)) else {
            return Err(Error::Truncated);
        };
        let height = height.cast_signed().unsigned_abs();
        let bits = bits.wrapping_shr(16);
        let more = format.get(WINDOWS..).unwrap_or_default();
        let Some((&[method, stored, flags, version], tables)) = more.split_first_chunk() else {
            return Self::old(limits, (width, height), bits);
        };
        if bits & 7 != 0 && bits != 12 {
            return Err(Error::Unsupported("HuffYUV that says twice how it guesses"));
        }
        let guess = match method & 63 {
            0 => Guess::Left,
            1 => Guess::Gradient,
            2 => Guess::Median,
            _ => return Err(Error::Unsupported("another way to guess")),
        };
        let has_fields = match flags >> 4 & 3 {
            1 => true,
            2 => false,
            _ => height > LINES_OF_A_FIELD,
        };
        let (order, colours, depth, has_alpha);
        if version == 0 {
            let bits = if stored == 0 { bits & !7 } else { stored.into() };
            (order, colours) = woven(bits, method & 64 > 0)?;
            (depth, has_alpha) = (8, bits == 32);
        } else {
            order = Order::Planes;
            depth = u32::from(stored >> 4).saturating_add(1);
            has_alpha = flags & 4 > 0;
            colours = match flags & 3 {
                0 => Colours::Grey,
                1 | 3 => Colours::Yuv { across: stored & 3, down: stored >> 2 & 3 },
                _ => Colours::Rgb,
            };
            if depth < 8 {
                return Err(Error::Unsupported("samples of less than 8 bits"));
            }
        }
        if guess == Guess::Median && matches!(order, Order::Pixels { .. }) {
            return Err(Error::Unsupported("the median of red, green and blue"));
        }
        let info = Info { width, height, depth, colours, has_alpha };
        let own = Self { limits, info, guess, order, has_fields, codes: Vec::new() };
        own.check()?;
        let codes = if flags & 0x40 > 0 {
            Vec::new()
        } else {
            codes(&mut tables.iter().copied(), own.tables(), own.numbers())?
        };
        Ok(Self { codes, ..own })
    }

    /// Of the first versions: the lowest bits say how samples are guessed, and all have the same codes.
    fn old(limits: Limits, (width, height): (u32, u32), bits: u32) -> Result<Self, Error> {
        let (guess, is_less_green) = match bits & 7 {
            2 => (Guess::Left, true),
            3 => (Guess::Gradient, true),
            4 => (Guess::Median, false),
            _ => (Guess::Left, false),
        };
        let (order, colours) = woven(bits & !7, is_less_green)?;
        if guess == Guess::Median && matches!(order, Order::Pixels { .. }) {
            return Err(Error::Unsupported("the median of red, green and blue"));
        }
        let info = Info { width, height, depth: 8, colours, has_alpha: bits & !7 == 32 };
        let has_fields = height > LINES_OF_A_FIELD;
        let own = Self { limits, info, guess, order, has_fields, codes: Vec::new() };
        own.check()?;
        let codes = crate::classic::codes(colours == Colours::Rgb)?;
        Ok(Self { codes, ..own })
    }

    fn check(&self) -> Result<(), Error> {
        self.info.check(self.limits)?;
        if matches!(self.order, Order::Woven { .. }) && self.info.width & 1 > 0 {
            return Err(Error::Unsupported("an odd number of pixels in a line"));
        }
        Ok(())
    }

    fn numbers(&self) -> usize {
        1usize.wrapping_shl(self.info.depth).min(NUMBERS)
    }

    fn tables(&self) -> usize {
        if self.order == Order::Planes { self.info.planes() } else { 3 }
    }

    /// What all pictures of the film are.
    #[must_use]
    pub fn info(&self) -> Info {
        self.info
    }

    /// How much work a sample of so many bytes is.
    fn cost(&self, long: usize) -> u64 {
        let own = self.info.samples().saturating_mul(SAMPLE_WORK).saturating_add(bytes(long));
        if self.codes.is_empty() {
            let count = self.tables().saturating_mul(self.numbers());
            return own.saturating_add(crate::wide(count).saturating_mul(CODE_WORK));
        }
        own
    }

    /// Decodes a picture.
    ///
    /// # Errors
    /// [`Error::Truncated`] and [`Error::Corrupt`] where not even its beginning can be read; [`Error::WorkLimit`], [`Error::OutOfMemory`] and
    /// [`Error::Stopped`].
    pub fn picture(&self, sample: &[u8], stop: &AtomicBool) -> Result<Picture, Error> {
        self.picture_in(sample, stop, None)
    }

    /// As [`Self::picture`], in the memory of one that is not needed any more.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_in(
        &self,
        sample: &[u8],
        stop: &AtomicBool,
        room: Option<Picture>,
    ) -> Result<Picture, Error> {
        let mut work = 0;
        spend(&mut work, self.limits, self.cost(sample.len()))?;
        let mut bits = Bits::new(sample);
        let own;
        let codes = if self.codes.is_empty() {
            let mut read = 0usize;
            let mut data = crate::codes::turned(sample).inspect(|_| read = read.saturating_add(1));
            own = codes(&mut data, self.tables(), self.numbers())?;
            drop(data);
            bits.skip(read);
            &own
        } else {
            &self.codes
        };
        let mut planes = Vec::new();
        planes.try_reserve_exact(self.info.planes()).map_err(|_e| Error::OutOfMemory)?;
        for number in 0..self.info.planes() {
            let (width, height) = self.info.side(number);
            planes.push(Plane {
                width,
                stored: width,
                rows: crate::many(width.saturating_mul(height), 0)?,
                sums: Sums::default(),
            });
        }
        let mut own = Making { form: self, codes, bits, planes };
        let done = match self.order {
            Order::Woven { has_all_rows } => own.woven(has_all_rows, stop),
            Order::Pixels { is_less_green } => own.pixels(is_less_green, stop),
            Order::Planes => own.planes(stop),
        };
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let complete = done.is_some();
        let from_below = matches!(self.order, Order::Pixels { .. });
        finish(
            self.info,
            own.planes.iter().map(|own| &own.rows[..]),
            from_below,
            (complete, work),
            room,
        )
    }
}

/// What so many bits of a pixel mean.
fn woven(bits: u32, is_less_green: bool) -> Result<(Order, Colours), Error> {
    Ok(match bits {
        12 | 8 => (Order::Woven { has_all_rows: false }, Colours::Yuv { across: 1, down: 1 }),
        16 => (Order::Woven { has_all_rows: true }, Colours::Yuv { across: 1, down: 0 }),
        24 | 32 => (Order::Pixels { is_less_green }, Colours::Rgb),
        _ => return Err(Error::Unsupported("pixels of so many bits")),
    })
}

/// What goes on from one row to the next.
#[derive(Clone, Copy, Debug, Default)]
struct Sums {
    left: u16,
    corner: u16,
}

/// A plane as it is made, in the order in which its lines are stored.
struct Plane {
    width: usize,
    /// How many samples of a row the data has: the last can be missing.
    stored: usize,
    rows: Vec<u16>,
    sums: Sums,
}

impl Plane {
    /// A row, and the one that is so many above.
    fn row(&mut self, y: usize, above: usize) -> (&[u16], &mut [u16]) {
        let from = y.saturating_mul(self.width);
        let (before, own) = self.rows.split_at_mut_checked(from).unwrap_or_default();
        let back = from.saturating_sub(above.saturating_mul(self.width));
        let above = before.get(back..).and_then(|own| own.get(..self.stored)).unwrap_or_default();
        (above, own.get_mut(..self.stored).unwrap_or_default())
    }

    /// Where the last column or row is not stored: the same as next to it, or `none` if nothing is.
    fn fill(&mut self, height: usize, none: u16) {
        let Self { width, stored, .. } = *self;
        if stored < width {
            for own in self.rows.chunks_mut(width.max(1)) {
                let (own, more) = own.split_at_mut_checked(stored).unwrap_or_default();
                more.fill(own.last().copied().unwrap_or(none));
            }
        }
        let from = height.saturating_mul(width);
        let (own, more) = self.rows.split_at_mut_checked(from).unwrap_or_default();
        let last = own.rchunks(width.max(1)).next().unwrap_or_default();
        for row in more.chunks_mut(width.max(1)) {
            if last.is_empty() {
                row.fill(none);
            }
            for (to, own) in row.iter_mut().zip(last) {
                *to = *own;
            }
        }
    }

    /// What was read of a row, from `x` on, is what is other than the sample to the left.
    fn left(&mut self, y: usize, x: usize, mask: u16) {
        let mut left = self.sums.left;
        for own in self.row(y, 0).1.iter_mut().skip(x) {
            left = left.wrapping_add(*own) & mask;
            *own = left;
        }
        self.sums.left = left;
    }

    /// (After [`Self::left`], whose sum goes on without it.)
    fn above(&mut self, y: usize, above: usize, mask: u16) {
        let (above, own) = self.row(y, above);
        for (own, above) in own.iter_mut().zip(above) {
            *own = own.wrapping_add(*above) & mask;
        }
    }

    fn median(&mut self, (y, above): (usize, usize), x: usize, mask: u16) {
        let Sums { mut left, mut corner } = self.sums;
        let (above, own) = self.row(y, above);
        for (own, above) in own.iter_mut().zip(above).skip(x) {
            let slope = left.wrapping_add(*above).wrapping_sub(corner) & mask;
            let (low, high) = (left.min(*above), left.max(*above));
            left = slope.clamp(low, high).wrapping_add(*own) & mask;
            *own = left;
            corner = *above;
        }
        self.sums = Sums { left, corner };
    }
}

/// A picture that is being made.
struct Making<'a> {
    form: &'a Decoder,
    codes: &'a [Code],
    bits: Bits<'a>,
    planes: Vec<Plane>,
}

impl Making<'_> {
    /// How many rows are at first guessed from the left alone, and how far up the row above is.
    fn above(&self) -> usize {
        if self.form.has_fields { 2 } else { 1 }
    }

    /// Reads pairs of pixels of a row from `x` on: their light, and their colours from half of that on, if there is a row of them.
    fn pairs(
        &mut self,
        y: usize,
        colours: Option<usize>,
        columns: std::ops::Range<usize>,
    ) -> Option<()> {
        let [light, blue, red] = &mut self.planes[..] else { return None };
        let [one, two, three] = self.codes else { return None };
        let half = columns.start / 2..columns.end / 2;
        let light = light.row(y, 0).1.get_mut(columns)?.as_chunks_mut::<2>().0;
        let Some(row) = colours else {
            for [first, second] in light {
                (*first, *second) = (self.bits.next(one)?, self.bits.next(one)?);
            }
            return Some(());
        };
        let blue = blue.row(row, 0).1.get_mut(half.clone())?;
        let red = red.row(row, 0).1.get_mut(half)?;
        for (([first, second], blue), red) in light.iter_mut().zip(blue).zip(red) {
            *first = self.bits.next(one)?;
            *blue = self.bits.next(two)?;
            *second = self.bits.next(one)?;
            *red = self.bits.next(three)?;
        }
        Some(())
    }

    /// Light and colours in turn. None, if the data ends before.
    fn woven(&mut self, has_all_rows: bool, stop: &AtomicBool) -> Option<()> {
        let guess = self.form.guess;
        let above = self.above();
        let (width, height) = (size(self.form.info.width), size(self.form.info.height));
        // The first two pixels are as they are, the last of their bytes first.
        let [red_first, second, blue_first, first] = self.bits.four()?;
        if let [light, blue, red] = &mut self.planes[..] {
            for (plane, own) in
                [(light, &[first, second][..]), (blue, &[blue_first]), (red, &[red_first])]
            {
                for (to, own) in plane.rows.iter_mut().zip(own) {
                    *to = u16::from(*own);
                    plane.sums.left = u16::from(*own);
                }
            }
        }
        // (With the median, the first rows that need nothing above them have colours too, whatever comes after them.)
        let first_rows = if guess == Guess::Median { above.saturating_add(1) } else { 1 };
        let mut colour = 0usize;
        for y in 0..height {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let has_colours = has_all_rows || y < first_rows || colour.saturating_mul(2) <= y;
            let row = has_colours.then_some(colour);
            colour = colour.saturating_add(usize::from(has_colours));
            let from = if y == 0 { 2 } else { 0 };
            // (Of the first row that the median is for, the first four pixels are from the left.)
            let is_median = guess == Guess::Median && y >= above;
            let plain = if !is_median {
                width
            } else if y == above {
                4.min(width)
            } else {
                0
            };
            let done = self.pairs(y, row, from..width);
            for (plane, (y, is_light)) in
                self.planes.iter_mut().zip([(Some(y), true), (row, false), (row, false)])
            {
                let Some(y) = y else { continue };
                let half = |own: usize| if is_light { own } else { own / 2 };
                if !is_median {
                    plane.left(y, half(from), 0xFF);
                    // (Which rows have none above them goes by the colours where there are any.)
                    let place = row.unwrap_or(y);
                    if guess == Guess::Gradient && place >= above {
                        plane.above(y, above, 0xFF);
                    }
                    continue;
                }
                let plain = half(plain);
                if plain > 0 {
                    let above = plane.row(y, above).0;
                    let corner = above.get(plain.wrapping_sub(1)).copied().unwrap_or(0);
                    let mut sum = plane.sums.left;
                    let (_, own) = plane.row(y, 0);
                    for own in own.iter_mut().take(plain) {
                        sum = sum.wrapping_add(*own) & 0xFF;
                        *own = sum;
                    }
                    plane.sums = Sums { left: sum, corner };
                }
                plane.median((y, above), plain, 0xFF);
            }
            done?;
        }
        Some(())
    }

    /// Red, green and blue of each pixel. None, if the data ends before.
    fn pixels(&mut self, is_less_green: bool, stop: &AtomicBool) -> Option<()> {
        let above = self.above();
        let guess = self.form.guess;
        // The first pixel is as it is: how opaque it is first, or a byte that means nothing at the end.
        let four = self.bits.four()?;
        let [a, b, c, d] = four;
        let first = if self.form.info.has_alpha { [b, c, d, a] } else { [a, b, c, d] };
        for (plane, own) in self.planes.iter_mut().zip(first) {
            plane.sums.left = own.into();
            if let Some(to) = plane.rows.first_mut() {
                *to = own.into();
            }
        }
        for y in 0..size(self.form.info.height) {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let from = usize::from(y == 0);
            let done = self.line(y, from, is_less_green);
            for plane in &mut self.planes {
                plane.left(y, from, 0xFF);
                if guess == Guess::Gradient && y >= above {
                    plane.above(y, above, 0xFF);
                }
            }
            done?;
        }
        Some(())
    }

    fn line(&mut self, y: usize, from: usize, is_less_green: bool) -> Option<()> {
        let [red, green, blue, alpha @ ..] = &mut self.planes[..] else { return None };
        let [of_blue, of_green, of_red] = self.codes else { return None };
        let mut alpha = alpha.first_mut().map(|own| own.row(y, 0).1.iter_mut().skip(from));
        let all = red.row(y, 0).1.iter_mut().zip(green.row(y, 0).1).zip(blue.row(y, 0).1);
        for ((red, green), blue) in all.skip(from) {
            if is_less_green {
                *green = self.bits.next(of_green)?;
                *blue = self.bits.next(of_blue)?.wrapping_add(*green);
                *red = self.bits.next(of_red)?.wrapping_add(*green);
            } else {
                *blue = self.bits.next(of_blue)?;
                *green = self.bits.next(of_green)?;
                *red = self.bits.next(of_red)?;
            }
            if let Some(to) = alpha.as_mut().and_then(Iterator::next) {
                *to = self.bits.next(of_red)?;
            }
        }
        Some(())
    }

    /// Planes one after the other. None, if the data ends before.
    fn planes(&mut self, stop: &AtomicBool) -> Option<()> {
        let above = self.above();
        let Decoder { guess, info, .. } = *self.form;
        let mask = u16::try_from(1u32.wrapping_shl(info.depth).wrapping_sub(1)).unwrap_or(u16::MAX);
        // (Of 16 bits, two are as they are. With 15 there is no such film.)
        let has_more = info.depth > 14;
        // (Of red, green and blue, green is the first and red the last.)
        let order = if info.colours == Colours::Rgb { [1, 2, 0, 3] } else { [0, 1, 2, 3] };
        for (number, code) in order.into_iter().zip(self.codes) {
            let plane = self.planes.get_mut(number)?;
            // (Where a picture's sides are no whole number of samples of its colours, the last column and row of these are not stored.)
            let mut height = info.side(number).1;
            if let (Colours::Yuv { across, down }, 1 | 2) = (info.colours, number) {
                height = size(info.height.wrapping_shr(down.into()));
                plane.stored = size(info.width.wrapping_shr(across.into()));
            }

            for y in 0..height {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                let mut done = Some(());
                for to in plane.row(y, 0).1 {
                    let Some(own) = self.bits.next(code) else {
                        done = None;
                        break;
                    };
                    *to = own;
                    if has_more {
                        *to = own.wrapping_shl(2) | self.bits.two();
                    }
                }
                if guess == Guess::Median && y >= above {
                    if y == above {
                        // (The first above, but of more than 8 bits only the lowest 8: it was made so, and so it has to stay.)
                        plane.sums.corner = plane.rows.first().copied().unwrap_or(0) & 0xFF;
                    }
                    plane.median((y, above), 0, mask);
                } else {
                    plane.left(y, 0, mask);
                    if guess == Guess::Gradient && y >= above {
                        plane.above(y, above, mask);
                    }
                }
                done?;
            }
            plane.fill(height, (mask / 2).wrapping_add(1));
        }
        Some(())
    }
}
