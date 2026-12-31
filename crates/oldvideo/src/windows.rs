//! Microsoft's two old codecs: Video 1, after "Description of the Microsoft Video-1 Decoding Algorithm" (Mike Melanson); and RLE, as Windows has it in BMP
//! files.

use crate::fifteen;
use crate::input::Input;
use crate::paper::{Paper, SIDE};

/// Draws a picture of Video 1, in 8 bits or in 15, from its lowest line up. None, if something was wrong or missing.
pub(crate) fn video(
    data: &[u8],
    (width, height): (usize, usize),
    has_palette: bool,
    paper: &mut impl Paper,
) -> Option<()> {
    let mut input = Input(data);
    let mut skip = 0u32;
    let colour = |input: &mut Input<'_>| {
        if has_palette { input.byte().map(u32::from) } else { input.some().map(little) }
    };
    for row in (0..height / SIDE).rev() {
        for column in 0..width / SIDE {
            if skip > 0 {
                skip = skip.saturating_sub(1);
                continue;
            }
            // What comes after the last code is as it was.
            if input.is_empty() {
                return Some(());
            }
            let [low, high] = input.some()?;
            let (x, y) = (column.saturating_mul(SIDE), row.saturating_mul(SIDE));
            if high & 0xFC == 0x84 {
                let count = u32::from(u16::from_be_bytes([high & 3, low]));
                // (Itself among them. None at all is as many as there are.)
                skip = count.checked_sub(1).unwrap_or(u32::MAX);
                continue;
            }
            let has_eight = high >= 0x90;
            if high >= 0x80 && !(has_palette && has_eight) {
                let own = if has_palette { low.into() } else { little([low, high]) };
                paper.fill_square(x, y, own);
                continue;
            }
            let mut colours = [0; 8];
            let is_marked = !has_palette && input.0.get(1).is_some_and(|own| *own >= 0x80);
            let count = if has_eight || is_marked { 8 } else { 2 };
            for to in colours.iter_mut().take(count) {
                *to = colour(&mut input)?;
            }
            if count == 2 {
                let two = [colours[0], colours[1]];
                colours.as_chunks_mut().0.fill(two);
            }
            // From the lowest line up, a bit for each pixel; two colours for each quarter.
            let mut bits = u16::from_be_bytes([high, low]);
            for up in 0..SIDE {
                let mut line = [0; SIDE];
                for (at, to) in (0..SIDE).zip(&mut line) {
                    // (Quarters are two pixels wide and two high, and the first of two colours is for a bit that is set.)
                    let own = (up & 2).wrapping_mul(2) | at & 2 | usize::from(bits & 1 == 0);
                    *to = colours.get(own).copied().unwrap_or(0);
                    bits >>= 1;
                }
                let y = y.saturating_add(3).saturating_sub(up);
                paper.put(x, y, &line);
            }
        }
    }
    Some(())
}

/// A colour of 15 bits, its lower byte first.
fn little(own: [u8; 2]) -> u32 {
    fifteen(u16::from_le_bytes(own))
}

/// Draws a picture of RLE, of 4 or 8 bits, from its lowest line up. None, if something was wrong or missing.
pub(crate) fn rle(
    data: &[u8],
    (width, height): (usize, usize),
    is_four: bool,
    paper: &mut impl Paper,
) -> Option<()> {
    let halves = |own: u8| [u32::from(own.wrapping_shr(4)), u32::from(own & 15)];
    // Some films have a picture now and then that is not packed: it is as long as one of BMP.
    let bits = width.saturating_mul(if is_four { 4 } else { 8 });
    let stride = bits.div_ceil(32).saturating_mul(4);
    if data.len() == stride.saturating_mul(height) {
        for (line, y) in data.chunks(stride.max(1)).zip((0..height).rev()) {
            for (own, x) in line.iter().zip(0..width) {
                if is_four {
                    paper.put(x.saturating_mul(2), y, &halves(*own));
                } else {
                    paper.put(x, y, &[u32::from(*own)]);
                }
            }
        }
        return Some(());
    }
    let mut input = Input(data);
    // (Lines from the lowest up; none left is past the highest.)
    let (mut x, mut left) = (0usize, height);
    while !input.is_empty() {
        let [count, what] = input.some()?;
        let y = left.checked_sub(1);
        match (count, what) {
            (0, 0) => (x, left) = (0, left.saturating_sub(1)),
            (0, 1) => return Some(()),
            (0, 2) => {
                let [right, up] = input.some()?;
                x = x.saturating_add(right.into());
                left = left.saturating_sub(up.into());
            }
            (0, count) => {
                let long = if is_four { count.div_ceil(2) } else { count };
                let own = input.take(long.into())?;
                // (An even number of bytes; that the last is left out at the end is no harm.)
                let _even = input.up_to(usize::from(long & 1));
                let end = x.saturating_add(count.into());
                for (own, at) in own.iter().zip(0usize..) {
                    let y = y?;
                    if is_four {
                        let at = x.saturating_add(at.saturating_mul(2));
                        let two = halves(*own);
                        let there = end.saturating_sub(at).min(2);
                        paper.put(at, y, two.get(..there).unwrap_or_default());
                    } else {
                        paper.put(x.saturating_add(at), y, &[u32::from(*own)]);
                    }
                }
                x = end;
            }
            (count, what) => {
                let y = y?;
                let count = usize::from(count);
                if is_four {
                    let [a, b] = halves(what);
                    for (own, at) in
                        [a, b].iter().cycle().zip(x..x.saturating_add(count).min(paper.wide()))
                    {
                        paper.put(at, y, &[*own]);
                    }
                } else {
                    paper.run(x, y, count, what.into());
                }
                x = x.saturating_add(count);
            }
        }
    }
    // (Without a code for its end: nothing was missing for all that.)
    Some(())
}
