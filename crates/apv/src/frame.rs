//! The tiles of a frame: each has its planes one after the other, and each plane its blocks (RFC 9924, 5.3.12 to 5.3.16, and 6).

use crate::codes::{Bits, Kinds};
use crate::header::{Header, PIECE};
use crate::transform::{Depth, Square, fitted};
use crate::{Error, Kind, Plane, Room, parallel, size};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// How much one more in how rough a tile is makes of each wave; six more make twice as much (6.3.1).
const STEPS: [i16; 6] = [40, 45, 51, 57, 64, 71];
/// Which place the waves of a block have that are stored one after the other, by lines: aslant, from the slowest on (4.4.1).
const ORDER: [u8; 64] = order();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "done by the compiler, which refuses what is out of bounds or too large"
)]
const fn order() -> [u8; 64] {
    let mut all = [0; 64];
    let (mut at, mut line) = (0, 0);
    while line < 15 {
        let mut own = 0;
        while own <= line {
            // Every other line goes up.
            let (x, y) = if line % 2 == 1 { (line - own, own) } else { (own, line - own) };
            if x < 8 && y < 8 {
                all[at] = (y * 8 + x) as u8;
                at += 1;
            }
            own += 1;
        }
        line += 1;
    }
    all
}

/// The plane of a tile while its blocks are read.
struct Reader<'a> {
    bits: Bits<'a>,
    /// What each wave is times, place by place, before all are times 2^`up`; and what is added before `down` bits are cut off.
    steps: Square<i16>,
    more: i32,
    down: u32,
    up: u32,
    depth: Depth,
    /// The first number of the block before, and by how much it was off that of the one before that; and of which kind the first other number
    /// of a block is, by that of the last block that had one.
    before: i32,
    off: u32,
    kind: u8,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], rough: &[u8; 64], quality: u8, bits: u32) -> Self {
        // (At most 255 * 71, which 16 bits hold.)
        let step = STEPS.get(usize::from(quality % 6)).copied().unwrap_or(0);
        let mut steps = [[0; 8]; 8];
        for (own, rough) in steps.as_flattened_mut().iter_mut().zip(rough) {
            *own = i16::from(*rough).wrapping_mul(step);
        }
        // (The standard has the step times 2^twice, and then cuts off two bits less than a sample has: of both only what is left counts.)
        let (twice, cut) = (u32::from(quality / 6), bits.saturating_sub(2));
        let (down, up) = (cut.saturating_sub(twice), twice.saturating_sub(cut));
        let more = 1i32.wrapping_shl(down).wrapping_shr(1);
        let (bits, depth) = (Bits::new(data), Depth::new(bits));
        Self { bits, steps, more, down, up, depth, before: 0, off: 20, kind: 0 }
    }

    /// How much there is of a wave (6.3.1), before it is times 2^`up`.
    #[inline]
    fn scaled(&self, own: i16, step: i16) -> i32 {
        // (Less than 2^30 in all.)
        let own = i32::from(own).wrapping_mul(step.into());
        own.wrapping_add(self.more).wrapping_shr(self.down)
    }

    /// The same for all waves of a block at once.
    #[inline]
    fn all_scaled(&self, own: &Square<i16>) -> Square<i16> {
        let mut to = [[0; 8]; 8];
        for ((to, own), steps) in to.iter_mut().zip(own).zip(&self.steps) {
            for ((to, own), step) in to.iter_mut().zip(own).zip(steps) {
                *to = self.scaled(*own, *step);
            }
        }
        let mut to = fitted(&to);
        if self.up > 0 {
            // (What was too large before is so after it too.)
            to = fitted(&to.map(|own| own.map(|own| i32::from(own).wrapping_shl(self.up))));
        }
        to
    }

    /// The next block's samples; `None` if it is not there, or cannot be so.
    #[inline]
    #[expect(
        clippy::indexing_slicing,
        reason = "every place is below 64, which the compiler sees: it makes no check"
    )]
    fn block(&mut self) -> Option<Square<u16>> {
        /// Waves of which all of the first so many are among the first four each way.
        const FEW: usize = 10;
        let (mut bits, off) = self.bits.code((self.off >> 1).min(5))?;
        let mut by = 0;
        if off > 0 {
            (bits, by) = bits.signed(off);
        }
        let first = self.before.checked_add(by)?;
        (self.before, self.off) = (first, off);
        let mut waves = [[0i16; 8]; 8];
        let places: &mut [i16; 64] = waves.as_flattened_mut().first_chunk_mut()?;
        places[0] = i16::try_from(first).ok()?;
        let (mut at, mut last) = (1usize, 0);
        let mut kinds = Kinds::new(0, self.kind);
        'all: while at < 64 {
            // (Enough for three short pairs, and then for another or for two short codes. Long codes fill up again.)
            bits = bits.filled();
            for _ in 0..4 {
                let own;
                // (Noughts to the end have no number after them.)
                let (after, run, number, next) = bits.pair(kinds);
                let to = at.wrapping_add(run);
                if to < 64 {
                    (bits, own, kinds, at) = (after, number, next, to);
                } else {
                    let (run, runs, levels);
                    let both = kinds.both();
                    (bits, run, runs) = bits.run(both.0)?;
                    at = at.wrapping_add(run);
                    if at >= 64 {
                        if at > 64 {
                            return None;
                        }
                        break 'all;
                    }
                    (bits, own, levels) = bits.level(both.1)?;
                    kinds = Kinds::new(runs, levels);
                    bits = bits.filled();
                }
                if last == 0 {
                    self.kind = kinds.both().1;
                }
                last = at;
                places[usize::from(ORDER[at & 63] & 63)] = own;
                at = at.wrapping_add(1);
                if at >= 64 {
                    break 'all;
                }
            }
        }
        self.bits = bits;
        if bits.is_over() {
            return None;
        }
        let waves = if last == 0 {
            let first = self.all_scaled(&waves)[0][0];
            return Some([[self.depth.flat(first); 8]; 8]);
        } else {
            self.all_scaled(&waves)
        };
        Some(self.depth.samples(&waves, last < FEW))
    }
}

/// The tiles beside each other of one plane, and where their samples go: whole lines.
#[derive(Debug)]
struct Row<'a, 'b> {
    header: &'b Header<'a>,
    tiles: &'b [&'a [u8]],
    /// The number of the first of them.
    first: usize,
    plane: usize,
    width: usize,
    to: &'b mut [u16],
}

/// Of the part of a tile that is of one plane: how rough it is, and its bytes.
fn part(tile: &[u8], number: usize, (plane, planes): (usize, usize)) -> Option<(u8, &[u8])> {
    let (head, rest) = tile.split_first_chunk::<4>()?;
    let [a, b, c, d] = *head;
    if usize::from(u16::from_be_bytes([c, d])) != number {
        return None;
    }
    let sizes = rest.as_chunks::<4>().0.get(..planes)?;
    let long = |own: &[u8; 4]| size(u32::from_be_bytes(*own));
    let quality = *rest.get(planes.checked_mul(4)?.checked_add(plane)?)?;
    let from = sizes
        .iter()
        .take(plane)
        .map(long)
        .fold(usize::from(u16::from_be_bytes([a, b])), usize::saturating_add);
    let data = tile.get(from..)?;
    Some((quality, data.get(..long(sizes.get(plane)?)).unwrap_or(data)))
}

impl Row<'_, '_> {
    /// Makes all samples: whether all tiles were there as they have to be. What is not is grey.
    fn make(self, stop: &AtomicBool) -> bool {
        let Self { header, tiles, first, plane, width, to } = self;
        let info = header.info;
        let planes = info.kind.planes();
        // (Blocks of a piece across; two down.)
        let across = if plane > 0 && info.kind == Kind::Half { 1 } else { 2usize };
        let rough = header.rough.get(plane).unwrap_or(&[0; 64]);
        let grey = [[Depth::new(info.depth).flat(0); 8]; 8];
        // (51 beyond what so many bits have; more could not be meant.)
        let most = info.depth.saturating_sub(8).saturating_mul(6).saturating_add(51);
        let pieces = size(info.width.div_ceil(PIECE));
        let (apart, mut is_whole) = (size(header.tile.0), true);
        for (tile, number) in tiles.iter().zip(first..usize::MAX) {
            let from = number.wrapping_sub(first).saturating_mul(apart);
            let count = pieces.saturating_sub(from).min(apart);
            let part = part(tile, number, (plane, planes));
            let part = part.filter(|own| u32::from(own.0) <= most);
            let mut reader =
                part.map(|(quality, data)| Reader::new(data, rough, quality, info.depth));
            for lines in to.chunks_mut(width.saturating_mul(16).max(1)) {
                if stop.load(Ordering::Relaxed) {
                    return false;
                }
                // (Of a picture's last lines there may be less than half as many.)
                let middle = width.saturating_mul(8).min(lines.len());
                let halves = lines.split_at_mut_checked(middle).unwrap_or_default();
                let mut halves = [halves.0, halves.1];
                for piece in from..from.saturating_add(count) {
                    let x = piece.saturating_mul(across).saturating_mul(8);
                    for half in &mut halves {
                        for block in 0..across {
                            let own = reader.as_mut().and_then(Reader::block);
                            if own.is_none() {
                                (reader, is_whole) = (None, false);
                            }
                            let x = x.saturating_add(block.wrapping_mul(8));
                            put(&own.unwrap_or(grey), half, width, x);
                        }
                    }
                }
            }
        }
        is_whole
    }
}

/// Puts a block where it belongs; what is beyond the picture is left out.
#[inline]
fn put(own: &Square<u16>, to: &mut [u16], width: usize, x: usize) {
    let lines = to.get_mut(x..).unwrap_or_default().chunks_mut(width.max(1));
    if x.saturating_add(8) <= width {
        for (to, own) in lines.zip(own) {
            if let Some(to) = to.first_chunk_mut::<8>() {
                *to = *own;
            }
        }
    } else {
        // (After what is left of a line comes the next one.)
        let here = width.saturating_sub(x);
        for (to, own) in lines.zip(own) {
            to.iter_mut().zip(own).take(here).for_each(|(to, own)| *to = *own);
        }
    }
}

/// Gives all rows to the threads, each of which takes the next that nobody has: whether all were whole.
fn share<'a, 'b>(
    all: impl Iterator<Item = Row<'a, 'b>> + Send,
    threads: usize,
    stop: &AtomicBool,
) -> Result<bool, Error>
where
    'a: 'b,
{
    let all = Mutex::new(all);
    let next = || all.lock().unwrap_or_else(PoisonError::into_inner).next();
    let work = |own: &mut bool| {
        while let Some(next) = next() {
            *own &= next.make(stop);
        }
    };
    let mut jobs = Vec::new();
    jobs.try_reserve_exact(threads).map_err(|_e| Error::OutOfMemory)?;
    jobs.resize(threads, true);
    // (By reference, so that the code which starts threads is there once.)
    let any: &(dyn Fn(&mut bool) + Sync) = &work;
    parallel::run(&mut jobs, any);
    // (Where there was no room for threads, not even this one has begun.)
    if let Some(own) = jobs.first_mut() {
        work(own);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    Ok(jobs.iter().all(|own| *own))
}

/// The planes of a frame, and whether all of it was there.
pub(crate) fn make(
    header: &Header<'_>,
    (threads, stop): (usize, &AtomicBool),
    room: &mut Room,
) -> Result<([Plane; 4], bool), Error> {
    let info = header.info;
    let (across, down) = (size(header.tiles.0), size(header.tiles.1));
    let count = across.saturating_mul(down);
    let mut tiles: Vec<&[u8]> = Vec::new();
    tiles.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = header.data;
    for _ in 0..count {
        let Some((long, after)) = rest.split_first_chunk::<4>() else { break };
        let long = size(u32::from_be_bytes(*long));
        let (own, after) = after.split_at_checked(long).unwrap_or((after, &[]));
        tiles.push(own);
        rest = after;
    }
    // (Tiles that are not there are empty.)
    tiles.resize(count, &[]);
    let mut planes = std::mem::take(&mut room.planes);
    for (plane, number) in planes.iter_mut().zip(0..) {
        let half = if number > 0 && info.kind == Kind::Half { 2 } else { 1 };
        let (width, height) = if number < info.kind.planes() {
            (size(info.width.div_ceil(half)), size(info.height))
        } else {
            // (What was there is of another picture.)
            (0, 0)
        };
        *plane = std::mem::take(plane).again(width, height)?;
    }
    let lines = size(header.tile.1.saturating_mul(PIECE));
    let rows = planes.iter_mut().zip(0..info.kind.planes()).flat_map(|(own, plane)| {
        let width = own.width;
        let parts = own.samples.chunks_mut(width.saturating_mul(lines).max(1));
        let tiles = tiles.chunks(across.max(1)).zip((0..count).step_by(across.max(1)));
        parts.zip(tiles).map(move |(to, (tiles, first))| Row {
            header,
            tiles,
            first,
            plane,
            width,
            to,
        })
    });
    let is_whole = share(rows, threads, stop)?;
    Ok((planes, is_whole))
}

#[cfg(test)]
mod tests {
    use super::{Reader, STEPS};

    /// Every quality of every depth, with the smallest and the largest numbers there are: as the standard has it, in numbers that nothing is too large for.
    #[test]
    fn waves_are_scaled_as_the_standard_says() {
        let sizes =
            [0, 1, 2, 3, 5, 100, 1023, 9999, 32_767, -1, -2, -3, -77, -4096, -32_767, i16::MIN];
        let own: [[i16; 8]; 8] =
            std::array::from_fn(|y| std::array::from_fn(|x| sizes[(y * 8 + x) % 16]));
        for bits in 10..=16u32 {
            for quality in 0..=u8::try_from(51 + 6 * (bits - 8)).unwrap() {
                for rough in [1, 16, 255] {
                    let reader = Reader::new(&[], &[rough; 64], quality, bits);
                    let step = i64::from(STEPS[usize::from(quality % 6)]) << (quality / 6);
                    let want = own.map(|own| {
                        own.map(|own| {
                            let all = i64::from(own) * i64::from(rough) * step;
                            let all = (all + (1 << (bits - 3))) >> (bits - 2);
                            i16::try_from(all.clamp(i16::MIN.into(), i16::MAX.into())).unwrap()
                        })
                    });
                    assert_eq!(reader.all_scaled(&own), want, "{bits} {quality} {rough}");
                }
            }
        }
    }
}
