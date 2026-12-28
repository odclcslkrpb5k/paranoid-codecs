//! Where each macroblock of a frame goes (SMPTE 314M, §4.7.2.1 and §5.1).

use crate::packs::SEQUENCE;
use crate::segment::{BLOCK, FOUR, MACROBLOCKS, SIX, Samples, segment};
use crate::{Error, Info, Picture, Plane, Sampling, many};

/// Groups of five macroblocks in a sequence.
const SEGMENTS: usize = 27;
/// Blocks before the first with video: one with a header, two with time codes, and three with packs.
const BEFORE: usize = 6;
/// So many with video follow one with sound.
const TOGETHER: usize = 15;
/// For each of five macroblocks, in the order in which they are stored: in which column of superblocks it is, and how many rows of those further down
/// (§5.1.6).
const PLACES: [(usize, usize); MACROBLOCKS] = [(2, 2), (1, 6), (3, 8), (0, 0), (4, 4)];

/// Where macroblock `number` of a superblock is, in macroblocks across and down, where a superblock is nine wide and three high (figure 25).
fn in_nine(number: usize) -> (usize, usize) {
    let (across, down) = (number.wrapping_div(3), number.wrapping_rem(3));
    (across, if across & 1 == 1 { 2usize.wrapping_sub(down) } else { down })
}

/// The same for 4:1:1, for a column of superblocks: in blocks of brightness across and down (figure 26). Four are side by side, but for the last three
/// macroblocks of the last column of superblocks, which are two wide and two high.
fn in_columns(column: usize, number: usize) -> (usize, usize) {
    /// Of a superblock: six macroblocks one below the other.
    const HIGH: usize = 6;
    // Where each column of superblocks begins: every other one has half of a column of macroblocks before all others.
    let (first, before): (usize, usize) = match column {
        0 => (0, 0),
        1 => (4, 3),
        2 => (9, 0),
        3 => (13, 3),
        _ => (18, 0),
    };
    let own = number.saturating_add(before);
    let (across, down) = (own.wrapping_div(HIGH), own.wrapping_rem(HIGH));
    let is_up = across & 1 == 1;
    let (left, top) = (
        first.wrapping_add(across).wrapping_mul(4),
        if is_up { 5usize.wrapping_sub(down) } else { down },
    );
    if column == 4 && across == 4 { (left, top.wrapping_mul(2)) } else { (left, top) }
}

/// Puts eight lines at a block's place, as wide as they are.
fn put<const WIDE: usize>(
    plane: &mut Plane,
    (x, y): (usize, usize),
    lines: impl Iterator<Item = [u16; WIDE]>,
) {
    let start = y.saturating_mul(plane.width).saturating_add(x);
    let rows = plane.samples.get_mut(start..).unwrap_or_default().chunks_mut(plane.width.max(1));
    for (row, line) in rows.zip(lines) {
        for (to, own) in row.iter_mut().zip(line) {
            *to = u8::try_from(own).unwrap_or(u8::MAX);
        }
    }
}

/// Puts a macroblock into its picture: `at` is in blocks of brightness.
fn place(planes: &mut [Plane; 3], sampling: Sampling, (left, top): (usize, usize), own: &Samples) {
    /// Where the last macroblocks of a line of 4:1:1 begin, which are not four blocks wide.
    const LAST: usize = 88;
    let [light, blue, red] = planes;
    let (x, y) = (left.wrapping_mul(8), top.wrapping_mul(8));
    let whole = |own: &[[u16; 8]; 8]| own.map(|line| line).into_iter();
    if sampling == Sampling::Four22 {
        let [first, second, of_red, of_blue, ..] = own;
        put(light, (x, y), whole(first));
        put(light, (x.wrapping_add(8), y), whole(second));
        put(red, (x.wrapping_div(2), y), whole(of_red));
        put(blue, (x.wrapping_div(2), y), whole(of_blue));
        return;
    }
    let [lights @ .., of_red, of_blue] = own;
    let is_square = sampling == Sampling::Four20 || left == LAST;
    for (block, number) in lights.iter().zip(0usize..4) {
        let (across, down) =
            if is_square { (number & 1, number.wrapping_shr(1)) } else { (number, 0) };
        put(
            light,
            (x.wrapping_add(across.wrapping_mul(8)), y.wrapping_add(down.wrapping_mul(8))),
            whole(block),
        );
    }
    for (plane, block) in [(red, of_red), (blue, of_blue)] {
        if sampling == Sampling::Four20 {
            put(plane, (x.wrapping_div(2), y.wrapping_div(2)), whole(block));
        } else if left == LAST {
            // (Its right half belongs below its left: figure 16.)
            let halves = block.map(|[a, b, c, d, e, f, g, h]| ([a, b, c, d], [e, f, g, h]));
            put(plane, (x.wrapping_div(4), y), halves.into_iter().map(|own| own.0));
            put(plane, (x.wrapping_div(4), y.wrapping_add(8)), halves.into_iter().map(|own| own.1));
        } else {
            put(plane, (x.wrapping_div(4), y), whole(block));
        }
    }
}

/// The picture of all of a frame.
pub(crate) fn make(info: Info, data: &[u8]) -> Result<Picture, Error> {
    let (across, down, room) = match info.sampling {
        Sampling::Four11 => (4, 1, SIX),
        Sampling::Four20 => (2, 2, SIX),
        Sampling::Four22 => (2, 1, FOUR),
    };
    let plane = |across: usize, down: usize| {
        let (width, height) = (
            info.width.checked_div(across).unwrap_or(0),
            info.height.checked_div(down).unwrap_or(0),
        );
        // (Grey, until something is there.)
        Ok(Plane { width, height, samples: many(width.saturating_mul(height), 128)? })
    };
    let mut planes = [plane(1, 1)?, plane(across, down)?, plane(across, down)?];
    let mut complete = true;
    let sequences = if info.height == 576 { 12usize } else { 10 };
    // Two channels share the rows of superblocks between them.
    let channels = if info.sampling == Sampling::Four22 { 2usize } else { 1 };
    let rows = sequences.wrapping_mul(channels);
    let numbers = (0..channels).flat_map(|channel| (0..sequences).map(move |own| (channel, own)));
    for (sequence, (channel, number)) in
        data.as_chunks::<{ SEQUENCE * BLOCK }>().0.iter().zip(numbers)
    {
        let video = sequence.as_chunks::<BLOCK>().0.get(BEFORE..).unwrap_or_default();
        let mut video =
            video.chunks(TOGETHER.wrapping_add(1)).flat_map(|own| own.get(1..).unwrap_or_default());
        for own in 0..SEGMENTS {
            let mut five = [[0; BLOCK]; MACROBLOCKS];
            for (to, block) in five.iter_mut().zip(&mut video) {
                *to = *block;
            }
            complete &= segment(&five, room, |of_five, samples| {
                let (column, further) = PLACES.get(of_five).copied().unwrap_or_default();
                let row = number.wrapping_add(further).wrapping_mul(channels).wrapping_add(channel);
                let row = row.checked_rem(rows).unwrap_or(0);
                let at = if info.sampling == Sampling::Four11 {
                    let (left, top) = in_columns(column, own);
                    (left, row.wrapping_mul(6).wrapping_add(top))
                } else {
                    // Two blocks wide, and one high or two.
                    let (left, top) = in_nine(own);
                    let left = column.wrapping_mul(9).wrapping_add(left);
                    (left.wrapping_mul(2), row.wrapping_mul(3).wrapping_add(top).wrapping_mul(down))
                };
                place(&mut planes, info.sampling, at, samples);
            });
        }
    }
    Ok(Picture { info, planes, complete })
}
