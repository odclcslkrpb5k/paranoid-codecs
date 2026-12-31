//! Cinepak, after "Cinepak (CVID) stream format for AVI and QT" (Dr. Tim Ferguson, 2001).
//!
//! A picture is cut into strips from the top down. Each has two books of up to 256 small squares, 2 by 2: a square of the picture is one of the
//! first, with each pixel made four, or four of the second.

use crate::input::Input;
use crate::paper::{Paper, SIDE};
use crate::{Error, OPAQUE, grey, many};

/// The most strips that are read: programs for it have none with more than 3.
const STRIPS: usize = 32;
/// Entries of a book.
const ENTRIES: usize = 256;

/// Squares of 2 by 2 pixels.
#[derive(Debug, PartialEq, Eq)]
struct Book {
    all: Vec<[u32; 4]>,
    /// How many from the first on were ever set.
    known: usize,
}

impl Book {
    fn new() -> Result<Self, Error> {
        Ok(Self { all: many(ENTRIES, [0; 4])?, known: 0 })
    }

    /// Becomes as another, in its own memory: all books are of one size.
    fn take(&mut self, from: &Self) {
        for (to, from) in self.all.iter_mut().zip(&from.all) {
            *to = *from;
        }
        self.known = from.known;
    }

    fn of(&self, number: u8, is_known: &mut bool) -> [u32; 4] {
        let number = usize::from(number);
        *is_known &= number < self.known;
        self.all.get(number).copied().unwrap_or_default()
    }
}

/// The books of a strip.
#[derive(Debug, PartialEq, Eq)]
struct Pair {
    whole: Book,
    fine: Book,
}

/// What a picture leaves for the next one, besides its pixels.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Books(Vec<Pair>);

impl Books {
    pub(crate) fn copy(&self) -> Result<Self, Error> {
        let book = |own: &Book| -> Result<Book, Error> {
            let mut to = Book { all: Vec::new(), known: own.known };
            to.all.try_reserve_exact(ENTRIES).map_err(|_e| Error::OutOfMemory)?;
            to.all.extend_from_slice(&own.all);
            Ok(to)
        };
        let mut all = Vec::new();
        all.try_reserve_exact(self.0.len()).map_err(|_e| Error::OutOfMemory)?;
        for own in &self.0 {
            all.push(Pair { whole: book(&own.whole)?, fine: book(&own.fine)? });
        }
        Ok(Self(all))
    }
}

/// Bits by which squares are told apart: 32 are read when there are none left.
struct Marks {
    bits: u32,
    left: u32,
}

impl Marks {
    fn next(&mut self, input: &mut Input<'_>) -> Option<bool> {
        if self.left == 0 {
            self.bits = input.four()?;
            self.left = 32;
        }
        self.left = self.left.saturating_sub(1);
        let own = self.bits.wrapping_shr(self.left) & 1 == 1;
        Some(own)
    }
}

/// An entry of six bytes: how light each pixel is, and then two numbers for the colour of all.
fn coloured(own: [u8; 6]) -> [u32; 4] {
    let signed = |own: u8| i32::from(own.cast_signed());
    let (u, v) = (signed(own[4]), signed(own[5]));
    [own[0], own[1], own[2], own[3]].map(|light| {
        let light = i32::from(light);
        let part = |more: i32| u8::try_from(light.saturating_add(more).clamp(0, 255)).unwrap_or(0);
        // (Halves are cut off towards nought.)
        let green = 0i32.wrapping_sub(u / 2).wrapping_sub(v);
        let all = [part(v.wrapping_mul(2)), part(green), part(u.wrapping_mul(2)), OPAQUE];
        u32::from_be_bytes(all)
    })
}

/// Reads entries of a book: all from the first on, or those that a bit each says.
fn book(own: &mut Book, kind: u8, mut input: Input<'_>, has_palette: bool) {
    let mut marks = Marks { bits: 0, left: 0 };
    let entry = |input: &mut Input<'_>| {
        if kind & 4 == 0 {
            return input.some().map(coloured);
        }
        let light = input.some::<4>()?;
        Some(light.map(|own| if has_palette { own.into() } else { grey(own) }))
    };
    for (number, to) in (0..ENTRIES).zip(&mut own.all) {
        if kind & 1 == 1 {
            match marks.next(&mut input) {
                Some(true) => {}
                Some(false) => continue,
                None => return,
            }
        }
        let Some(new) = entry(&mut input) else { return };
        *to = new;
        // (One after a gap is known, but not all before it are.)
        if number == own.known {
            own.known = number.saturating_add(1);
        }
    }
}

/// The part of the picture that a strip is of.
struct Area {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}

/// Two lines of two squares.
fn beside(left: [u32; 4], right: [u32; 4]) -> [u32; 8] {
    [left[0], left[1], right[0], right[1], left[2], left[3], right[2], right[3]]
}

/// Reads the squares of a strip. None, if the data ends before.
fn squares(
    (pair, area): (&Pair, &Area),
    kind: u8,
    mut input: Input<'_>,
    (paper, is_known): (&mut impl Paper, &mut bool),
) -> Option<()> {
    let mut marks = Marks { bits: 0, left: 0 };
    for y in (area.top..area.bottom).step_by(SIDE) {
        for x in (area.left..area.right).step_by(SIDE) {
            if kind & 1 == 1 && !marks.next(&mut input)? {
                continue;
            }
            let is_fine = kind & 2 == 0 && marks.next(&mut input)?;
            let own = if is_fine {
                let own = input.some::<4>()?.map(|number| pair.fine.of(number, is_known));
                [beside(own[0], own[1]), beside(own[2], own[3])]
            } else {
                let [a, b, c, d] = pair.whole.of(input.byte()?, is_known);
                [[a, a, b, b, a, a, b, b], [c, c, d, d, c, c, d, d]]
            };
            for (line, down) in own.as_flattened().as_chunks::<SIDE>().0.iter().zip(0..SIDE) {
                paper.put(x, y.saturating_add(down), line);
            }
        }
    }
    Some(())
}

/// A number of three bytes.
fn three([high, middle, low]: [u8; 3]) -> usize {
    usize::try_from(u32::from_be_bytes([0, high, middle, low])).unwrap_or(0)
}

/// Draws a picture. False, if something was wrong or missing; `is_known` becomes false if entries were used that no strip has set.
pub(crate) fn draw(
    data: &[u8],
    (width, height): (usize, usize),
    has_palette: bool,
    books: &mut Books,
    (paper, is_known): (&mut impl Paper, &mut bool),
) -> Result<bool, Error> {
    let mut input = Input(data);
    // (Flags; how long it is; and its size, which the film says too.)
    let Some([flags, _, _, _, _, _, _, _, high, low]) = input.some() else { return Ok(false) };
    let count = usize::from(u16::from_be_bytes([high, low]));
    let mut above = 0usize;
    for number in 0..count.min(STRIPS) {
        let Some([_kind, long @ ..]) = input.some::<4>() else { return Ok(false) };
        let Some(sides) = input.some::<8>() else { return Ok(false) };
        let long = three(long);
        let mut own = Input(input.up_to(long.saturating_sub(12)));
        let side = |at: usize| {
            let own = sides.as_chunks::<2>().0.get(at).copied().unwrap_or_default();
            usize::from(u16::from_be_bytes(own))
        };
        let (mut top, mut bottom) = (side(0), side(2));
        // One that begins at 0 goes on where the last one ended.
        if top == 0 {
            (top, bottom) = (above, above.saturating_add(bottom));
        }
        let area = Area { left: side(1), right: side(3), top, bottom };
        if area.right > width || bottom > height || top < above {
            return Ok(false);
        }
        above = bottom;
        if books.0.len() <= number {
            books.0.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            books.0.push(Pair { whole: Book::new()?, fine: Book::new()? });
        }
        // Its books are those of the strip above, or else those that it had in the picture before.
        if flags & 1 == 0
            && let Some((last, before)) = books.0.get_mut(..=number).and_then(<[_]>::split_last_mut)
            && let Some(before) = before.last()
        {
            last.whole.take(&before.whole);
            last.fine.take(&before.fine);
        }
        let Some(pair) = books.0.get_mut(number) else { return Ok(false) };
        let mut is_drawn = false;
        while !is_drawn {
            let Some([kind, long @ ..]) = own.some::<4>() else { return Ok(false) };
            let part = Input(own.up_to(three(long).saturating_sub(4)));
            match kind {
                0x20 | 0x21 | 0x24 | 0x25 => book(&mut pair.fine, kind, part, has_palette),
                0x22 | 0x23 | 0x26 | 0x27 => book(&mut pair.whole, kind, part, has_palette),
                0x30..=0x32 => {
                    is_drawn = true;
                    if squares((pair, &area), kind, part, (paper, is_known)).is_none() {
                        return Ok(false);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(count <= STRIPS)
}
