//! A frame's tiles read at once, on as many threads as are asked for. Each is made in a place of its own, as nothing in it is
//! from another tile of the same frame, and then put in the frame.

use crate::bands::{self, Layout, Tiled};
use crate::codes::Codes;
use crate::frame::Frame;
use crate::obu::count_of;
use crate::predict::Plane;
use crate::sequence::Sequence;
use crate::tile::{Map, Own, Past, Tile, place_of, size};
use crate::{Error, blank, many, part};
use std::sync::{Mutex, PoisonError};

/// The most tiles there may be for that: with each goes a list of all squares that are mended in the frame.
const MOST: usize = 1024;
/// How many pixels are worth a thread, which takes some 30 microseconds to begin: they take ten times as long.
/// (Fuzzing has only small ones, and is to try threads too.)
const WORTH: u32 = if cfg!(fuzzing) { 1 << 6 } else { 1 << 14 };

/// What was read: of each tile whether all of it was there, if it was read; and what the next frame begins with, if it was
/// in one of these.
#[derive(Default)]
pub(crate) struct Reads {
    pub(crate) whole: Vec<Option<bool>>,
    pub(crate) codes: Option<Codes>,
    /// All is made of them, filters and all.
    pub(crate) is_made: bool,
}

/// How many threads a frame is worth, of those there may be.
pub(crate) fn worth(frame: &Frame, threads: usize) -> usize {
    threads.min(size(frame.size.0.saturating_mul(frame.size.1) / WORTH))
}

/// The next of what is left to do, for whoever asks first. (Whoever has it only takes the next, so nobody leaves it broken.)
pub(crate) fn next<T>(left: &Mutex<impl Iterator<Item = T>>) -> Option<T> {
    let next = left.lock().unwrap_or_else(PoisonError::into_inner).next();
    #[cfg(test)]
    tests::TURNS.fetch_add(next.is_some().into(), std::sync::atomic::Ordering::Relaxed);
    next
}

/// Adds one, if there is room.
pub(crate) fn add<T>(all: &mut Vec<T>, one: T) -> Result<(), Error> {
    all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    all.push(one);
    Ok(())
}

/// Room for each of so many threads: at least one, and as many more as there is memory for.
pub(crate) fn rooms<T>(
    threads: usize,
    one: impl Fn() -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    let mut all = Vec::new();
    add(&mut all, one()?)?;
    for _ in 1..threads {
        if one().and_then(|own| add(&mut all, own)).is_err() {
            break;
        }
        #[cfg(test)]
        tests::MORE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(all)
}

/// Reads what tiles it can, and makes them. One that is not read is to be read in its turn, which also says why it cannot be.
///
/// Tiles are read at once, and if all were, rows of squares are made and filtered. But some frames cannot be made so: then each tile is made while
/// it is read.
pub(crate) fn tiles(
    (frame, sequence): (&Frame, &Sequence),
    (map, planes): (&mut Map, &mut [Plane; 3]),
    tiles: &[&[u8]],
    past: &Past<'_>,
    threads: usize,
) -> Result<Reads, Error> {
    let mut read = Reads::default();
    let threads = worth(frame, threads);
    let in_rows = Layout::of(frame, sequence).is_in_rows() && tiles.len() == count_of(frame);
    if threads < 2 || !in_rows && tiles.len() < 2 || count_of(frame) > MOST {
        return Ok(read);
    }
    let (Ok(mut jobs), Ok(whole)) = (many(threads.min(tiles.len()), ()), many(tiles.len(), None))
    else {
        return Ok(read);
    };
    read.whole = whole;
    // What was read of each, by its number.
    let mut told = Vec::new();
    if told.try_reserve_exact(tiles.len()).is_err() {
        return Ok(read);
    }
    told.resize_with(tiles.len(), || None);
    let left = Mutex::new((0..usize::MAX).zip(tiles).zip(&mut read.whole));
    let to = Mutex::new((&mut *map, &mut *planes, &mut read.codes, &mut told));
    crate::parallel::run(&mut jobs, |()| {
        while let Some(((number, data), slot)) = next(&left) {
            let (rows, cols) = place_of(frame, number);
            if data.is_empty() {
                let mut to = to.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(slot) = to.3.get_mut(number) {
                    *slot = Some(Tiled { rows, cols, records: Vec::new(), is_whole: false });
                }
                continue;
            }
            let Ok(mut map) = Map::of(frame, sequence, rows, cols, None) else { break };
            let mut planes = [Plane::NONE; 3];
            if !in_rows {
                let Ok(own) = blank(sequence.format, &map) else { break };
                planes = own;
            }
            let (what, to_be) = ((frame, sequence), (&mut map, &mut planes));
            let own = if in_rows {
                let own = Own::new(frame, (data, number), past.codes.clone(), Vec::new());
                own.map(|own| Tile::on(what, to_be, data, past, own))
            } else {
                Tile::new(what, to_be, (data, number), past)
            };
            let Ok(mut tile) = own else { break };
            let is_whole = tile.decode();
            if tile.is_short {
                continue;
            }
            let last = frame.codes_last.is_some_and(|own| size(own) == number);
            let codes = last.then_some(tile.codes);
            let records = tile.records;
            let mut to = to.lock().unwrap_or_else(PoisonError::into_inner);
            let (all_map, all_planes, all_codes, told) = &mut *to;
            all_map.take(&map);
            if !in_rows {
                let (top, left, wide) = map.part;
                for (number, (to, from)) in (0..3).zip(all_planes.iter_mut().zip(&planes)) {
                    let halved = if number > 0 { sequence.format.halved } else { (false, false) };
                    let across = |fours: u32| part(fours, halved.0);
                    let down = |fours: u32| part(fours, halved.1);
                    to.take(from, (across(left), down(top)), (across(wide), down(map.high())));
                }
            } else if let Some(slot) = told.get_mut(number) {
                *slot = Some(Tiled { rows, cols, records, is_whole });
            }
            if codes.is_some() {
                **all_codes = codes;
            }
            *slot = Some(is_whole);
            #[cfg(test)]
            tests::READ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    if in_rows {
        read.is_made = told.iter().all(Option::is_some);
        if read.is_made {
            bands::make((frame, sequence), past, (map, planes), &told, threads)?;
        } else {
            // (All of them in their turn, or nothing would be made of these.)
            read.whole = Vec::new();
            read.codes = None;
        }
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    #[cfg(feature = "threads")]
    use std::sync::atomic::Ordering;

    /// How many tiles were read apart.
    pub(super) static READ: AtomicUsize = AtomicUsize::new(0);

    /// How many turns there were, at whatever; and how many rooms for more threads than one.
    pub(super) static TURNS: AtomicUsize = AtomicUsize::new(0);
    pub(super) static MORE: AtomicUsize = AtomicUsize::new(0);

    /// A grey picture of 256 by 256 in four tiles, by `aomenc`.
    #[cfg(feature = "threads")]
    const FLAT: [u8; 69] = [
        18, 0, 10, 7, 24, 29, 255, 255, 216, 0, 128, 50, 56, 26, 10, 0, 19, 77, 52, 196, 0, 0, 10,
        183, 17, 226, 187, 139, 21, 124, 111, 165, 98, 64, 10, 183, 17, 226, 187, 139, 21, 124,
        111, 165, 98, 64, 10, 183, 17, 226, 187, 139, 21, 124, 111, 165, 98, 64, 183, 17, 226, 187,
        139, 21, 124, 111, 165, 98, 64,
    ];

    #[cfg(feature = "threads")]
    #[test]
    fn threads_have_all_there_is_to_do() {
        // (Were they not, no picture would tell: each would be read in its turn.)
        let (limits, choice) = (crate::Limits::default(), crate::Choice::default());
        for (threads, read) in [(1, 0), (2, 4)] {
            let threads = std::num::NonZeroUsize::new(threads).unwrap();
            let before = READ.load(Ordering::Relaxed);
            let found = crate::decode_choice_threads(&FLAT, choice, limits, &mut 0, threads);
            assert!(found.is_ok_and(|own| own.complete));
            assert_eq!(READ.load(Ordering::Relaxed).wrapping_sub(before), read);
        }
        // Of a frame in one tile, grey too, with all filters: the tile is read, and four rows of squares are made and filtered, with room for one
        // thread more. On one thread nothing is read apart.
        let data = include_bytes!("../tests/filtered.bin");
        for (threads, turns, more) in [(1, 0, 0), (2, 5, 1)] {
            let threads = std::num::NonZeroUsize::new(threads).unwrap();
            let before = (TURNS.load(Ordering::Relaxed), MORE.load(Ordering::Relaxed));
            let found = crate::decode_choice_threads(data, choice, limits, &mut 0, threads);
            assert!(found.is_ok_and(|own| own.complete));
            assert_eq!(TURNS.load(Ordering::Relaxed).wrapping_sub(before.0), turns);
            assert_eq!(MORE.load(Ordering::Relaxed).wrapping_sub(before.1), more);
        }
    }
}
