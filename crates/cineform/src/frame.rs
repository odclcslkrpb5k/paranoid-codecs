//! A picture of its bands: first all of these are read, and then one level after the other is made of the one before.

use crate::codes::{self, Steps};
use crate::header::{Band, Channel, Header};
use crate::unfold::{self, Bands, Lines, Way};
use crate::{Error, Kind, Plane, Room, parallel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// How many pairs of lines a thread makes at once.
const PAIRS: usize = 16;
/// Each line of a band is filled up with noughts to a multiple of so many numbers. (Not in the standard, but in all films.)
const FILLED: usize = 8;

/// How far it is from a line of such a width to the next.
fn pitch(width: usize) -> usize {
    width.checked_next_multiple_of(FILLED).unwrap_or(usize::MAX)
}

/// A band and where its numbers go; for the lowest one there is no band, but what is stored.
#[derive(Debug)]
struct Task<'a, 'b> {
    from: From<'a>,
    width: usize,
    to: &'b mut [i16],
}

#[derive(Debug)]
enum From<'a> {
    Low(&'a [u8]),
    Band(Option<Band<'a>>),
}

impl Task<'_, '_> {
    /// How many bytes are to be read.
    fn long(&self) -> usize {
        match &self.from {
            From::Low(own) => own.len(),
            From::Band(own) => own.as_ref().map_or(0, |own| own.data.len()),
        }
    }

    /// Reads all numbers: whether all were there.
    fn read(self) -> bool {
        self.to.fill(0);
        let band = match self.from {
            From::Low(all) => {
                let all = all.as_chunks::<2>().0;
                let mut lines = all.chunks(self.width.max(1));
                for to in self.to.chunks_mut(pitch(self.width).max(1)) {
                    let line = lines.next().unwrap_or_default();
                    for (own, from) in to.iter_mut().zip(line) {
                        *own = u16::from_be_bytes(*from).cast_signed();
                    }
                    if line.len() < self.width {
                        return false;
                    }
                }
                return true;
            }
            From::Band(None) => return false,
            From::Band(Some(own)) => own,
        };
        let steps: Steps = band.set.steps(band.step);
        let is_whole = codes::read(band.data, band.set, &steps, band.large, self.to);
        if band.is_beside {
            for line in self.to.chunks_mut(pitch(self.width).max(1)) {
                let mut before = 0i16;
                for own in line {
                    before = before.wrapping_add(*own);
                    *own = before;
                }
            }
        }
        is_whole
    }
}

/// Gives all of them to the threads, each of which takes the next that nobody has. What one could not do for want of memory is an error.
fn share<T: Send>(
    all: impl Iterator<Item = T> + Send,
    (threads, width): (usize, usize),
    stop: &AtomicBool,
    one: impl Fn(T, &mut Lines) -> bool + Sync,
) -> Result<bool, Error> {
    let all = Mutex::new(all);
    let next = || all.lock().unwrap_or_else(PoisonError::into_inner).next();
    let work = |own: &mut (bool, Lines)| {
        while !stop.load(Ordering::Relaxed) {
            let Some(next) = next() else { return };
            own.0 &= one(next, &mut own.1);
        }
    };
    let mut jobs = Vec::new();
    jobs.try_reserve_exact(threads).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..threads {
        jobs.push((true, Lines::new(width).ok_or(Error::OutOfMemory)?));
    }
    // (By reference, so that the code which starts threads is there once, whatever they do.)
    let any: &(dyn Fn(&mut (bool, Lines)) + Sync) = &work;
    parallel::run(&mut jobs, any);
    // (Where there was no room for threads, not even this one has begun.)
    if let Some(own) = jobs.first_mut() {
        work(own);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    Ok(jobs.iter().all(|own| own.0))
}

/// A level of a channel to be made: of these bands, and how far to shift it up.
#[derive(Debug)]
struct Level<'a, 'b, T> {
    bands: Bands<'a>,
    way: Way,
    shift: u32,
    to: &'b mut [T],
    width: usize,
}

/// Makes levels, several pairs of lines at a time.
fn levels<'a, 'b, T: Send + 'b>(
    all: impl Iterator<Item = Level<'a, 'b, T>> + Send,
    (threads, widest): (usize, usize),
    stop: &AtomicBool,
    put: impl Fn(i32) -> T + Copy + Sync + Send,
) -> Result<(), Error> {
    let parts = all.flat_map(|own| {
        let Level { bands, way, shift, to, width } = own;
        let size = width.saturating_mul(2).saturating_mul(PAIRS).max(1);
        let parts = to.chunks_mut(size).zip((0..usize::MAX).step_by(PAIRS));
        parts.map(move |(to, row)| (bands, way, shift, to, width.max(1), row))
    });
    share(parts, (threads, widest), stop, |(bands, way, shift, to, width, first), lines| {
        let put = |own: i32| put(own.wrapping_shl(shift));
        for (two, row) in to.chunks_mut(width.saturating_mul(2)).zip(first..usize::MAX) {
            let two = two.split_at_mut(width.min(two.len()));
            unfold::rows(&bands, (way, row), lines, two, put);
        }
        true
    })?;
    Ok(())
}

/// What is too large for 16 bits is as large as it can be.
fn fit(own: i32) -> i16 {
    i16::try_from(own.clamp(i16::MIN.into(), i16::MAX.into())).unwrap_or(0)
}

/// How many numbers a band of a channel has that is so many times as wide and as high as its lowest one.
fn count((width, height): (usize, usize), by: usize) -> usize {
    pitch(width.saturating_mul(by)).saturating_mul(height.saturating_mul(by))
}

/// Which bands a level is made of, in the order of a channel's: for a picture alone the last three levels' differences, and for a pair those of one of
/// them.
#[derive(Debug, Clone, Copy)]
struct Plan {
    /// So many times as wide and as high as the lowest band each of the bands is.
    sizes: &'static [usize],
    /// The first of the three of the last level.
    last: usize,
}

impl Plan {
    /// How many numbers the first `end` bands have together.
    fn before(self, size: (usize, usize), end: usize) -> usize {
        let all = self.sizes.get(..end).unwrap_or(self.sizes);
        all.iter().fold(0, |all, own| all.saturating_add(count(size, *own)))
    }
}

/// The lowest band, and then three of each level.
const ALONE: Plan = Plan { sizes: &[1, 1, 1, 1, 2, 2, 2, 4, 4, 4], last: 7 };
/// The lowest, three of each of two levels of the sum of two pictures, four of one level of their difference, and the three of one of them.
const PAIRED: Plan = Plan { sizes: &[1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 4, 4, 4], last: 11 };

/// A channel while it is made: how large its lowest band is, all its bands, and its two middle levels, or three of a pair.
#[derive(Debug, Default)]
struct Work<'a> {
    width: usize,
    height: usize,
    bands: &'a [i16],
    first: &'a mut [i16],
    second: &'a mut [i16],
    other: &'a mut [i16],
}

impl<'a> Work<'a> {
    /// Four bands, so many times as large as the lowest: `low`, and three from number `from` on; or four from there on.
    fn level<'s>(&self, plan: Plan, (low, from): (Option<&'s [i16]>, usize), by: usize) -> Bands<'s>
    where
        'a: 's,
    {
        let size = (self.width, self.height);
        let all: &'a [i16] = self.bands;
        let band = |number: usize| {
            let end = plan.before(size, number.saturating_add(1));
            all.get(plan.before(size, number)..end).unwrap_or_default()
        };
        let [a, b, c, d] = [0usize, 1, 2, 3].map(|own| from.saturating_add(own));
        let all = match low {
            Some(low) => [low, band(a), band(b), band(c)],
            None => [band(a), band(b), band(c), band(d)],
        };
        let (width, height) = (self.width.saturating_mul(by), self.height.saturating_mul(by));
        Bands { all, width, height, pitch: pitch(width) }
    }
}

/// How many bands all channels have together at the most: four, each of a pair.
const MOST: usize = 4 * PAIRED.sizes.len();

/// Makes the planes of a picture, or of one of two: whether all of it was there.
pub(crate) fn make(
    header: &Header<'_>,
    which: usize,
    (threads, stop): (usize, &AtomicBool),
    room: &mut Room,
) -> Result<([Plane; 4], bool), Error> {
    let channels = header.channels.get(..header.count).unwrap_or_default();
    let is_pair = header.info.pictures > 1;
    let plan = if is_pair { PAIRED } else { ALONE };
    let each = |own: &Channel<'_>| plan.before((own.width, own.height), usize::MAX);
    let others = |own: &Channel<'_>| {
        let size = (own.width, own.height);
        let large = count(size, 4);
        let pair = if is_pair { large } else { 0 };
        [count(size, 2), large, pair]
    };
    let all = channels.iter().fold(0usize, |all, own| all.saturating_add(each(own)));
    // (What was there before stays until a band is read, which clears it first.)
    let bands = enough(&mut room.bands, all)?;
    let wanted = channels.iter().flat_map(others).fold(0usize, usize::saturating_add);
    let mut rest = enough(&mut room.levels, wanted)?;
    let is_whole = read(channels, (plan, which), (threads, stop), &mut *bands)?;
    let mut works = [(); 4].map(|()| Work::default());
    let mut bands = &*bands;
    for (work, own) in works.iter_mut().zip(channels) {
        let [first, second, other] = others(own);
        let (here, after) = bands.split_at(each(own).min(bands.len()));
        bands = after;
        *work = Work {
            width: own.width,
            height: own.height,
            bands: here,
            first: rest.split_off_mut(..first).unwrap_or_default(),
            second: rest.split_off_mut(..second).unwrap_or_default(),
            other: rest.split_off_mut(..other).unwrap_or_default(),
        };
    }
    let widest = channels.iter().fold(0, |most, own| own.width.max(most));
    middle(&mut works, (plan, is_pair), header.shifts, (threads, widest, stop))?;
    if is_pair {
        for work in &mut works {
            for (own, far) in work.second.iter_mut().zip(&*work.other) {
                let (sum, far) = (i32::from(*own), i32::from(*far));
                let far = if which > 0 { far } else { far.wrapping_neg() };
                *own = fit(sum.wrapping_add(far).wrapping_shr(1));
            }
        }
    }
    let mut planes = std::mem::take(&mut room.planes);
    for (plane, number) in planes.iter_mut().zip(0..) {
        // (What was there is of another picture, which may have had more.)
        let (width, height) = if number < header.count { header.shown(number) } else { (0, 0) };
        *plane = std::mem::take(plane).again(width, height)?;
    }
    let most = 1i32.wrapping_shl(header.info.depth).wrapping_sub(1);
    let all = works.iter().zip(&mut planes).take(header.count).map(|(own, plane)| Level {
        bands: own.level(plan, (Some(&*own.second), plan.last), 4),
        way: if header.info.is_progressive { Way::Both } else { Way::Fields },
        shift: header.shifts[0],
        width: plane.width,
        to: &mut plane.samples[..],
    });
    // (First made fit for 16 bits, in which processors compare twice as many at once. There are never more than 12.)
    let most = fit(most);
    let put = move |own: i32| fit(own).max(0).min(most).cast_unsigned();
    levels(all, (threads, widest.saturating_mul(4)), stop, put)?;
    // (Green is stored before red, and red less light before blue.)
    match header.info.kind {
        Kind::Half => planes.swap(1, 2),
        Kind::Rgb => planes.swap(0, 1),
        Kind::Rgba => {
            planes.swap(0, 1);
            for own in &mut planes[3].samples {
                *own = opaque(*own);
            }
        }
        Kind::Sensor => sensor(&mut planes, header.info.depth),
    }
    Ok((planes, is_whole))
}

/// Reads all bands that the picture is made of, one after the other in `to`: whether all were there.
fn read(
    channels: &[Channel<'_>],
    (plan, which): (Plan, usize),
    (threads, stop): (usize, &AtomicBool),
    to: &mut [i16],
) -> Result<bool, Error> {
    let mut rest = to;
    let parts = channels.iter().flat_map(|own| {
        plan.sizes.iter().zip(0usize..64).map(move |(by, number)| (own, *by, number))
    });
    // (Of a pair's last level the second picture's bands come first; those of the other picture are passed over.)
    let later = if plan.last == PAIRED.last && which == 0 { 3 } else { 0 };
    let mut tasks = [const { None }; MOST];
    for (task, (own, by, number)) in tasks.iter_mut().zip(parts) {
        let band = if number >= plan.last { number.saturating_add(later) } else { number };
        let band = band.checked_sub(1).map(|band| own.bands.get(band).copied().flatten());
        *task = Some(Task {
            from: band.map_or(From::Low(own.low), From::Band),
            width: own.width.saturating_mul(by),
            to: rest.split_off_mut(..count((own.width, own.height), by)).unwrap_or_default(),
        });
    }
    // (The longest first, so that no thread has to be waited for that began one of them last.)
    let tasks = std::iter::from_fn(move || {
        let long = |own: &Option<Task<'_, '_>>| own.as_ref().map(Task::long);
        tasks.iter_mut().max_by_key(|own| long(own))?.take()
    });
    share(tasks, (threads, 0), stop, |task, _| task.read())
}

/// Makes the middle levels of all channels: two, and that of the differences of a pair.
fn middle(
    works: &mut [Work<'_>],
    (plan, is_pair): (Plan, bool),
    shifts: [u32; 4],
    (threads, widest, stop): (usize, usize, &AtomicBool),
) -> Result<(), Error> {
    let way = Way::Both;
    let all = works.iter_mut().map(|own| Level {
        bands: own.level(plan, (None, 0), 1),
        way,
        shift: shifts[2],
        width: pitch(own.width.saturating_mul(2)),
        to: &mut *own.first,
    });
    levels(all, (threads, widest), stop, fit)?;
    let all = works.iter_mut().flat_map(|own| {
        let sum = own.level(plan, (Some(&*own.first), 4), 2);
        let far = own.level(plan, (None, 7), 2);
        let width = pitch(own.width.saturating_mul(4));
        let sum = Level { bands: sum, way, shift: shifts[1], width, to: &mut *own.second };
        let far = Level { bands: far, way, shift: shifts[3], width, to: &mut *own.other };
        [Some(sum), is_pair.then_some(far)].into_iter().flatten()
    });
    levels(all, (threads, widest.saturating_mul(2)), stop, fit)
}

/// How opaque a pixel is, of 12 bits. What is stored has less than all of the range, so that what is wholly clear or opaque stays so whatever is lost:
/// it is 256 more than the number times 32768 over 37600 (`alphacompandGain` of `cineform-sdk`).
fn opaque(own: u16) -> u16 {
    let own = i32::from(own).wrapping_sub(256).wrapping_mul(8 * 9400).wrapping_shr(16);
    u16::try_from(own.clamp(0, 4095)).unwrap_or(0)
}

/// Turns what a sensor's channels have into its four pixels: what the green ones have together, how far red and blue are from that, and how far the
/// green ones are from each other.
fn sensor(planes: &mut [Plane; 4], depth: u32) {
    let middle = 1i32.wrapping_shl(depth.wrapping_sub(1));
    let most = 1i32.wrapping_shl(depth).wrapping_sub(1);
    let fit = |own: i32| u16::try_from(own.max(0).min(most)).unwrap_or(0);
    let [a, b, c, d] = planes;
    let (greens, reds) = (a.samples.iter_mut(), b.samples.iter_mut());
    for (((a, b), c), d) in greens.zip(reds).zip(&mut c.samples).zip(&mut d.samples) {
        let green = i32::from(*a);
        let [red, blue, far] = [*b, *c, *d].map(|own| i32::from(own).wrapping_sub(middle));
        *a = fit(red.wrapping_mul(2).wrapping_add(green));
        *b = fit(green.wrapping_add(far));
        *c = fit(green.wrapping_sub(far));
        *d = fit(blue.wrapping_mul(2).wrapping_add(green));
    }
}

/// So many numbers of any kind, in the same memory if it is enough.
fn enough(all: &mut Vec<i16>, count: usize) -> Result<&mut [i16], Error> {
    if all.len() < count {
        *all = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        all.resize(count, 0);
    }
    Ok(all.get_mut(..count).unwrap_or_default())
}
