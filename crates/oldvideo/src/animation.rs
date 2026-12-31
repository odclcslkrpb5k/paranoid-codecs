//! `QuickTime` Animation, after "Description of the Apple Quicktime Animation (RLE) Format" (Mike Melanson): of each line that changes, how many pixels are
//! left as they were, and runs of others.

use crate::input::Input;
use crate::paper::Paper;
use crate::{OPAQUE, fifteen};

/// The most pixels that are read at once: 32 bits of one each.
const MOST: usize = 32;

/// How pixels are stored.
#[derive(Clone, Copy, Debug)]
struct Form {
    /// Bits of a pixel.
    bits: u8,
    /// How many are read at once, and counted as one.
    pixels: usize,
}

impl Form {
    fn of(bits: u8) -> Self {
        // (Those of a byte or less by 32 bits, but for one bit by 16.)
        let pixels = match bits {
            1 | 2 => 16,
            4 => 8,
            8 => 4,
            _ => 1,
        };
        Self { bits, pixels }
    }

    fn read(self, input: &mut Input<'_>) -> Option<[u32; MOST]> {
        let mut own = [0; MOST];
        own[0] = match self.bits {
            16 => fifteen(input.two()?),
            24 => {
                let [r, g, b] = input.some()?;
                u32::from_be_bytes([r, g, b, OPAQUE])
            }
            32 => {
                let [a, r, g, b] = input.some()?;
                u32::from_be_bytes([r, g, b, a])
            }
            bits => {
                let all = if bits == 1 { u32::from(input.two()?) << 16 } else { input.four()? };
                let (bits, mut all) = (u32::from(bits), all);
                for to in own.iter_mut().take(self.pixels) {
                    all = all.rotate_left(bits);
                    *to = all & (1u32.wrapping_shl(bits).wrapping_sub(1));
                }
                return Some(own);
            }
        };
        Some(own)
    }

    /// Reads a run, the same again and again or each by itself, and draws it. Where it ends.
    fn run(
        self,
        code: i8,
        input: &mut Input<'_>,
        (x, y): (usize, usize),
        paper: &mut impl Paper,
    ) -> Option<usize> {
        let count = usize::from(code.unsigned_abs());
        let end = x.saturating_add(count.saturating_mul(self.pixels));
        let mut own = if code < 0 { self.read(input)? } else { [0; MOST] };
        if code < 0 && self.pixels == 1 {
            paper.run(x, y, count, own[0]);
            return Some(end);
        }
        let last = if code < 0 { end.min(paper.wide()) } else { end };
        for x in (x..last).step_by(self.pixels.max(1)) {
            if code > 0 {
                own = self.read(input)?;
            }
            paper.put(x, y, own.get(..self.pixels).unwrap_or_default());
        }
        Some(end)
    }
}

/// Which lines a sample changes, from which on, and how many; None, if none.
fn lines(input: &mut Input<'_>, height: usize) -> Option<(usize, usize)> {
    let _long = input.four()?;
    if input.two()? & 8 == 0 {
        return Some((0, height));
    }
    let [a, b, _, _, c, d, _, _] = input.some()?;
    let from = usize::from(u16::from_be_bytes([a, b]));
    let count = usize::from(u16::from_be_bytes([c, d]));
    (from.saturating_add(count) <= height).then_some((from, count))
}

/// Draws a picture. None, if something was wrong or missing. `is_back` becomes true if some pixels were drawn twice.
pub(crate) fn draw(
    data: &[u8],
    height: usize,
    bits: u8,
    (paper, is_back): (&mut impl Paper, &mut bool),
) -> Option<()> {
    let mut input = Input(data);
    // (One that is so short is the same as the one before; and so is one with lines that there are not.)
    let Some((from, count)) = lines(&mut input, height) else { return Some(()) };
    let form = Form::of(bits);
    if bits == 1 {
        return single(&mut input, (from, count), form, paper);
    }
    // How far a byte says to go on: one more than that, so that 0 is a step back.
    let mut skip = |x: usize, own: u8| {
        let forth = usize::from(own).saturating_mul(form.pixels);
        *is_back |= own == 0;
        x.saturating_add(forth).checked_sub(form.pixels)
    };
    for y in from..from.saturating_add(count) {
        let first = input.byte()?;
        if first == 0 {
            return Some(());
        }
        let mut x = skip(0, first)?;
        loop {
            match input.byte()?.cast_signed() {
                -1 => break,
                0 => x = skip(x, input.byte()?)?,
                code => x = form.run(code, &mut input, (x, y), paper)?,
            }
        }
    }
    Some(())
}

/// Pictures of one bit are stored in another way: each run has before it how far to go on, and whether to the next line.
fn single(
    input: &mut Input<'_>,
    (from, count): (usize, usize),
    form: Form,
    paper: &mut impl Paper,
) -> Option<()> {
    let end = from.saturating_add(count);
    // (The first begins a line too.)
    let (mut x, mut next) = (0usize, from);
    loop {
        let [skip, code] = input.some()?;
        if code == 0 {
            return Some(());
        }
        if skip & 0x80 > 0 {
            if next >= end {
                return Some(());
            }
            (x, next) = (0, next.saturating_add(1));
        }
        x = x.saturating_add(usize::from(skip & 0x7F).saturating_mul(form.pixels));
        let y = next.checked_sub(1).filter(|y| *y >= from)?;
        let code = code.cast_signed();
        if code != -1 {
            x = form.run(code, input, (x, y), paper)?;
        }
    }
}
