//! Two of `QuickTime`'s first codecs, which draw squares of 4 by 4 pixels from the left to the right and from the top down: Video, after "Description of the
//! Apple Video (rpza) Codec" (Roberto Togni); and Graphics, after "Description of the Apple Graphics (SMC) Codec" (Mike Melanson).

use crate::fifteen;
use crate::input::Input;
use crate::paper::{Paper, SIDE, Square, whole};

/// Where the squares of a picture are.
struct Places {
    /// How many are side by side, and how many there are.
    wide: usize,
    count: usize,
    next: usize,
}

impl Places {
    fn new((width, height): (usize, usize)) -> Self {
        let wide = whole(width) / SIDE;
        Self { wide, count: wide.saturating_mul(whole(height) / SIDE), next: 0 }
    }

    fn at(&self, number: usize) -> Option<(usize, usize)> {
        let number = Some(number).filter(|own| *own < self.count)?;
        let (row, column) = (number.checked_div(self.wide)?, number.checked_rem(self.wide)?);
        Some((column.saturating_mul(SIDE), row.saturating_mul(SIDE)))
    }

    /// The next square; none past the last.
    fn take(&mut self) -> Option<(usize, usize)> {
        let own = self.at(self.next)?;
        self.next = self.next.saturating_add(1);
        Some(own)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.next = self.next.saturating_add(count);
        (self.next <= self.count).then_some(())
    }
}

/// Pixels of which each is one of four colours, by two bits, the highest first.
fn of_four(bits: u32, colours: [u32; 4]) -> Square {
    let mut own = [0; SIDE * SIDE];
    let mut bits = bits;
    for to in &mut own {
        bits = bits.rotate_left(2);
        let [a, b, c, d] = colours;
        *to = match bits & 3 {
            0 => a,
            1 => b,
            2 => c,
            _ => d,
        };
    }
    own
}

/// The two colours between two others, 11 and 21 parts of 32 of each.
fn between(a: u16, b: u16) -> [u16; 2] {
    let mix = |a: u16, b: u16| {
        // (Each of the three parts by itself.)
        let part = |at: u32| {
            let own = |all: u16| all.wrapping_shr(at) & 31;
            let sum = own(a).wrapping_mul(11).wrapping_add(own(b).wrapping_mul(21));
            sum.wrapping_shr(5).wrapping_shl(at)
        };
        part(10) | part(5) | part(0)
    };
    [mix(a, b), mix(b, a)]
}

/// Draws a picture of Video. None, if something was wrong or missing.
pub(crate) fn video(data: &[u8], size: (usize, usize), paper: &mut impl Paper) -> Option<()> {
    let mut input = Input(data);
    let mut places = Places::new(size);
    let _long = input.four()?;
    while !input.is_empty() && places.next < places.count {
        let code = input.byte()?;
        let mut count = usize::from(code & 31).saturating_add(1);
        let first = match code & 0xE0 {
            0x80 => {
                places.skip(count)?;
                continue;
            }
            0xA0 => {
                let own = fifteen(input.two()?);
                for _ in 0..count {
                    let (x, y) = places.take()?;
                    paper.fill_square(x, y, own);
                }
                continue;
            }
            0xC0 => input.two()?,
            0xE0 => return None,
            // The code is a part of the first colour; and the first bit of the next says which of two things it is.
            _ => {
                let first = u16::from_be_bytes([code, input.byte()?]);
                if input.0.first()? & 0x80 == 0 {
                    let mut own = [fifteen(first); SIDE * SIDE];
                    for to in own.iter_mut().skip(1) {
                        *to = fifteen(input.two()?);
                    }
                    let (x, y) = places.take()?;
                    paper.put_square(x, y, &own);
                    continue;
                }
                count = 1;
                first
            }
        };
        let last = input.two()?;
        let [low, high] = between(first, last);
        let colours = [last, low, high, first].map(fifteen);
        for _ in 0..count {
            let bits = input.four()?;
            let (x, y) = places.take()?;
            paper.put_square(x, y, &of_four(bits, colours));
        }
    }
    Some(())
}

/// Colours of the last 256 times that so many were told.
struct Told<const N: usize> {
    all: [[u8; N]; 256],
    next: u8,
}

impl<const N: usize> Told<N> {
    fn new() -> Self {
        Self { all: [[0; N]; 256], next: 0 }
    }

    /// New ones, or those of an earlier time.
    fn read(&mut self, is_old: bool, input: &mut Input<'_>) -> Option<[u32; N]> {
        let own = if is_old {
            *self.all.get(usize::from(input.byte()?))?
        } else {
            let own = input.some()?;
            *self.all.get_mut(usize::from(self.next))? = own;
            self.next = self.next.wrapping_add(1);
            own
        };
        Some(own.map(u32::from))
    }
}

/// Draws a picture of Graphics. None, if something was wrong or missing.
pub(crate) fn graphics(data: &[u8], size: (usize, usize), paper: &mut impl Paper) -> Option<()> {
    let mut input = Input(data);
    let mut places = Places::new(size);
    let _long = input.four()?;
    let (mut twos, mut fours, mut eights) = (Told::<2>::new(), Told::<4>::new(), Told::<8>::new());
    while !input.is_empty() && places.next < places.count {
        let code = input.byte()?;
        let kind = code.wrapping_shr(4);
        let is_odd = kind & 1 == 1;
        // (Up to 7, one of two that are alike has the count in a byte of its own.)
        let count = if kind < 8 && is_odd { input.byte()? } else { code & 15 };
        let count = usize::from(count).saturating_add(1);
        match kind {
            0 | 1 => places.skip(count)?,
            2..=5 => {
                let back = if kind < 4 { 1 } else { 2 };
                for _ in 0..count.saturating_mul(back) {
                    let (x, y) = places.at(places.next.checked_sub(back)?)?;
                    let own = paper.square(x, y);
                    let (x, y) = places.take()?;
                    paper.put_square(x, y, &own);
                }
            }
            6 | 7 => {
                let own = input.byte()?.into();
                for _ in 0..count {
                    let (x, y) = places.take()?;
                    paper.fill_square(x, y, own);
                }
            }
            8 | 9 => {
                let [a, b] = twos.read(is_odd, &mut input)?;
                for _ in 0..count {
                    let bits = input.two()?;
                    let (x, y) = places.take()?;
                    let mut at = 16u32;
                    let own = [0; SIDE * SIDE].map(|_: u32| {
                        at = at.saturating_sub(1);
                        if bits.wrapping_shr(at) & 1 == 1 { b } else { a }
                    });
                    paper.put_square(x, y, &own);
                }
            }
            10 | 11 => {
                let colours = fours.read(is_odd, &mut input)?;
                for _ in 0..count {
                    let bits = input.four()?;
                    let (x, y) = places.take()?;
                    paper.put_square(x, y, &of_four(bits, colours));
                }
            }
            12 | 13 => {
                let colours = eights.read(is_odd, &mut input)?;
                for _ in 0..count {
                    let bits = threes(input.some()?);
                    let (x, y) = places.take()?;
                    let mut at = 48u32;
                    let own = [0; SIDE * SIDE].map(|_: u32| {
                        at = at.saturating_sub(3);
                        let number = usize::try_from(bits.wrapping_shr(at) & 7).unwrap_or(0);
                        colours.get(number).copied().unwrap_or(0)
                    });
                    paper.put_square(x, y, &own);
                }
            }
            14 => {
                for _ in 0..count {
                    let own = input.some::<{ SIDE * SIDE }>()?.map(u32::from);
                    let (x, y) = places.take()?;
                    paper.put_square(x, y, &own);
                }
            }
            _ => return None,
        }
    }
    Some(())
}

/// 16 numbers of three bits. Of each pair of bytes, twelve bits are a line; and the three times four that are left over are the last line.
fn threes(own: [u8; 6]) -> u64 {
    let (mut lines, mut last) = (0u64, 0u64);
    for two in own.as_chunks::<2>().0 {
        let two = u64::from(u16::from_be_bytes(*two));
        lines = lines.wrapping_shl(12) | two.wrapping_shr(4);
        last = last.wrapping_shl(4) | two & 15;
    }
    lines.wrapping_shl(12) | last
}
