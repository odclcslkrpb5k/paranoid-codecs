//! Rows of the largest squares that are read at the same time (`entropy_coding_sync_enabled_flag`), of slices that are made of no other picture.
//!
//! A row needs little of the one above it: how likely values are after its second square, how deep the blocks at its lower edge are split, and its
//! offsets. So each is read into a small map of its own, of that row and a place for the one above, a square behind it; and is put into the map of the
//! picture afterwards. Nothing is taken on trust: a row counts only if all before it were whole, and if the one before it ends where the
//! slice's header says that this one begins. From the first on for which that is not so, the slice is read one row after the other, as if
//! nothing had been.

use crate::bits::Bits;
use crate::cabac::{Cabac, Codes};
use crate::grid::{Above, Map};
use crate::picture::By;
use crate::tree::{self, Carried, Slicing};
use crate::works::Works;
use crate::{Error, many, size};
use paranoid_reel::crew::{Went, shared};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// What a row tells the next one.
pub(crate) struct Lane {
    said: Mutex<Said>,
    news: Condvar,
}

struct Said {
    above: Above,
    codes: Option<Codes>,
    /// How many squares are there.
    done: u32,
    /// No thread is at it: whoever waits for more has to leave too.
    is_left: bool,
    /// There will be no more.
    is_broken: bool,
}

impl Lane {
    fn new(above: Above, codes: Option<Codes>, done: u32) -> Self {
        let said = Said { above, codes, done, is_left: false, is_broken: false };
        Self { said: Mutex::new(said), news: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Said> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn leave(&self, is_left: bool, is_broken: bool) {
        let mut said = self.lock();
        (said.is_left, said.is_broken) = (is_left, is_broken);
        drop(said);
        self.news.notify_all();
    }
}

/// A row between the one above it and the one below.
pub(crate) struct Wave<'a> {
    above: &'a Lane,
    below: &'a Lane,
    /// How many squares of the one above were taken over.
    taken: &'a mut u32,
}

impl Wave<'_> {
    /// Waits for what the square of a column needs of the row above: whether it is there.
    pub(crate) fn take(&mut self, col: u32, map: &mut Map, carried: &mut Carried) -> bool {
        let wanted = col.saturating_add(2).min(map.grid.across);
        if *self.taken >= wanted {
            return true;
        }
        let mut said = self.above.lock();
        while said.done < wanted {
            if said.is_left || said.is_broken {
                return false;
            }
            said = self.above.news.wait(said).unwrap_or_else(PoisonError::into_inner);
        }
        map.put_above(&said.above, *self.taken..said.done);
        // (Only where the row begins: after its second square these are its own, for the next.)
        if *self.taken == 0 {
            carried.above = said.codes;
        }
        *self.taken = said.done;
        true
    }

    /// Says that the square of a column is there.
    pub(crate) fn tell(&self, col: u32, map: &Map, codes: Option<Codes>) {
        let mut said = self.below.lock();
        map.take_above(&mut said.above, col);
        said.done = col.saturating_add(1);
        said.codes = codes;
        drop(said);
        self.below.news.notify_all();
    }
}

/// How a row ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// Not yet.
    None,
    /// It is whole; and with it the slice, or there is more.
    Slice,
    Row,
    /// Something is wrong.
    Broken,
}

/// A row that is read apart.
pub(crate) struct Piece {
    data: Arc<Vec<u8>>,
    row: u32,
    /// Its first column.
    col: u32,
    /// Where it begins in the data: for all but the first.
    from: Option<usize>,
    map: Map,
    works: Works,
    /// Where to go on; once it is whole, in the next one.
    slicing: Option<Slicing>,
    carried: Carried,
    above: Arc<Lane>,
    below: Arc<Lane>,
    taken: u32,
    end: End,
}

/// Memory for one.
pub(crate) type Spare = (Map, Works);

impl Piece {
    /// Begins where another does, as a header may say that is wrong.
    #[cfg(test)]
    pub(crate) fn begin_as(&mut self, other: &(Option<usize>, Option<crate::cabac::Kept>)) {
        self.from = other.0;
        if let (Some(own), Some(other)) = (&mut self.slicing, &other.1) {
            own.cabac = other.clone();
        }
    }

    /// Where it begins.
    #[cfg(test)]
    pub(crate) fn begins(&self) -> (Option<usize>, Option<crate::cabac::Kept>) {
        (self.from, self.slicing.as_ref().map(|own| own.cabac.clone()))
    }

    /// Reads on, until all is read, or `is_over`: whether it is the first.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub(crate) fn go_on(&mut self, by: &By<'_>, is_over: &dyn Fn() -> bool) -> Result<bool, Error> {
        let slicing = self.slicing.take().filter(|_| self.end == End::None);
        let Some(slicing) = slicing else { return Ok(true) };
        self.below.leave(false, false);
        let wave = Wave { above: &self.above, below: &self.below, taken: &mut self.taken };
        let own = tree::go_on(
            (by.sequence, by.settings),
            slicing,
            (&self.data, None),
            (&mut self.map, &mut self.works),
            (&mut self.carried, None, is_over),
            Some(wave),
        );
        let is_broken = self.above.lock().is_broken;
        self.end = match own {
            Ok((Went::Ended, _)) => End::Slice,
            Ok((_, Some(slicing))) if slicing.after == self.map.grid.across.saturating_mul(2) => {
                self.slicing = Some(slicing);
                End::Row
            }
            Ok((_, Some(slicing))) if !is_broken => {
                self.slicing = Some(slicing);
                self.below.leave(true, false);
                return Ok(false);
            }
            Err(Error::OutOfMemory) => {
                self.below.leave(true, true);
                return Err(Error::OutOfMemory);
            }
            Ok(_) | Err(_) => End::Broken,
        };
        // (A slice may end within a row, if it is damaged: whoever waits for the rest of it would wait for ever.)
        if self.end != End::Row {
            self.below.leave(true, true);
        }
        Ok(true)
    }
}

/// Where the rows of a slice begin in what it holds after its header, if that is said (§7.4.7.1): all but the first. Of its `unit`, in which there are bytes more that
/// keep it from looking like the start of another, and of which `head` of the others are its header.
pub(crate) fn starts(
    (unit, plain, head): (&[u8], &[u8], usize),
    (count, long, at): (u32, u32, usize),
) -> Result<Vec<usize>, Error> {
    let mut all = many(0, 0usize)?;
    // (Each needs a byte at least.)
    if size(count) > plain.len() {
        return Ok(all);
    }
    all.try_reserve_exact(size(count)).map_err(|_e| Error::OutOfMemory)?;
    let mut bits = Bits::new(plain);
    bits.pass(at);
    // How many of all bytes come before the place at hand, and how many of these are more.
    let (mut place, mut more) = (0usize, 0usize);
    let mut zeros = 0u8;
    let mut rest = unit.iter();
    let has_more = unit.len() != plain.len();
    let mut wanted = head;
    let mut is_first = true;
    for _ in 0..=count {
        // (The header is as long as it is without these; parts are as long as they are with them.)
        while has_more && (if is_first { place.saturating_sub(more) } else { place }) < wanted {
            let Some(&byte) = rest.next() else { break };
            place = place.saturating_add(1);
            if zeros >= 2 && byte == 3 {
                (zeros, more) = (0, more.saturating_add(1));
            } else {
                zeros = if byte == 0 { zeros.saturating_add(1) } else { 0 };
            }
        }
        if !has_more {
            place = wanted;
        }
        if !is_first {
            all.push(place.saturating_sub(more).saturating_sub(head));
        }
        is_first = false;
        if all.len() < size(count) {
            wanted = place.saturating_add(size(bits.number(long)?)).saturating_add(1);
        }
    }
    Ok(all)
}

/// The rows of a slice that begins with `slicing`, each to be read apart; `starts` are where all but the first begin.
pub(crate) fn pieces(
    (map, carried): (&Map, &Carried),
    slicing: &Slicing,
    (data, starts): (&Arc<Vec<u8>>, &[usize]),
    spares: &mut Vec<Spare>,
) -> Result<Vec<Option<Piece>>, Error> {
    let across = map.grid.across.max(1);
    let first = slicing.after.checked_div(across).unwrap_or(0);
    let col = slicing.after.checked_rem(across).unwrap_or(0);
    let rows = starts.len().saturating_add(1).min(size(map.grid.down.saturating_sub(first)));
    let mut all = Vec::new();
    all.try_reserve_exact(rows).map_err(|_e| Error::OutOfMemory)?;
    let lane = Lane::new(map.above(first)?, carried.above, across);
    let mut above = shared(lane).map_err(|_e| Error::OutOfMemory)?;
    for (row, which) in (first..map.grid.down).zip(0..rows) {
        let from = which.checked_sub(1).and_then(|own| starts.get(own)).copied();
        let col = if which == 0 { col } else { 0 };
        let (spare, mut works) =
            spares.pop().map_or((None, Works::default()), |own| (Some(own.0), own.1));
        works.clear();
        let strip = map.strip(row, col, spare)?;
        // (What the row above has before the first square of the slice is of others, and is there.)
        let lane = Lane::new(map.above(row.saturating_add(1))?, carried.above, col);
        let below = shared(lane).map_err(|_e| Error::OutOfMemory)?;
        let slicing = match from {
            None => slicing.at(across.saturating_add(col)),
            Some(from) => slicing.at_row(data, from, across),
        };
        all.push(Some(Piece {
            data: Arc::clone(data),
            row,
            col,
            from,
            map: strip,
            works,
            slicing: Some(slicing),
            carried: Carried { above: carried.above, ..Carried::default() },
            above: std::mem::replace(&mut above, Arc::clone(&below)),
            below,
            taken: 0,
            end: End::None,
        }));
    }
    Ok(all)
}

/// Puts rows together that were read apart, as far as they are as they have to be: where the slice goes on from there, or nothing if it is at its end.
pub(crate) fn join(
    pieces: Vec<Option<Piece>>,
    slicing: Slicing,
    (map, works, carried): (&mut Map, &mut Works, &mut Carried),
    spares: &mut Vec<Spare>,
    mut tell: impl FnMut(u32, &Map) -> Result<(), Error>,
) -> Result<Option<Slicing>, Error> {
    let across = map.grid.across;
    let mut now = Some(slicing);
    let mut is_good = true;
    for piece in pieces.into_iter().flatten() {
        let Piece {
            data,
            row,
            col,
            from,
            map: strip,
            works: own,
            carried: after,
            slicing,
            end,
            ..
        } = piece;
        let count = strip.count_own(col);
        let begins = from.is_none_or(|from| {
            now.as_ref().is_some_and(|own| Cabac::again(&data, &own.cabac).next_byte() == from)
        });
        is_good = is_good
            && begins
            && (end == End::Slice || end == End::Row)
            && !map.has_any(row, col..col.saturating_add(count));
        if is_good {
            let before = works.append(&own)?;
            map.join(&strip, row, col..col.saturating_add(count), before);
            if map.take_left(row, count) {
                tell(row, map)?;
            }
            if across > 1 {
                carried.above = after.above;
            }
            now = match end {
                End::Row => slicing.map(|own| own.at(row.saturating_add(1).saturating_mul(across))),
                End::Slice | End::None | End::Broken => {
                    (carried.codes, carried.step) = (after.codes, after.step);
                    // (If others came after the last one, they are not of this slice.)
                    is_good = false;
                    None
                }
            };
        }
        if spares.try_reserve(1).is_ok() {
            spares.push((strip, own));
        }
    }
    Ok(now)
}
