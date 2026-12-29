//! The samples of a track that are told one by one, in the order in which they are stored: few bytes for each, as a film of three hours with six
//! tracks of sound has two million.

use crate::{Error, Shown};

/// So many samples have their places and times as differences to the first of them. More would save little (that costs a byte a sample as
/// it is), and are gone through to find one.
const RUN: usize = 64;

/// How many pictures may be stored before one that is shown before them: 16, the most that H.264 and HEVC allow (for all that may
/// be either, or is not known).
pub(crate) const DEEP: usize = 16;

/// The most samples looked at where the times of a film make no sense: as for MP4.
const MOST_LOOKED_AT: usize = 1 << 10;

/// What is told of a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct One {
    pub(crate) at: u64,
    pub(crate) size: u32,
    pub(crate) shown: i64,
    /// How long the file says it is shown, or 0.
    pub(crate) long: u32,
    pub(crate) begins: bool,
}

/// The same in 16 bytes, within a run.
#[derive(Debug, Clone, Copy)]
struct Small {
    at: u32,
    size: u32,
    shown: i32,
    /// The upper bit says that decoding can begin with it.
    long: u32,
}

/// The upper bit of [`Small::long`].
const BEGINS: u32 = 1 << 31;

/// What a run of samples begins with.
#[derive(Debug, Clone, Copy)]
struct Run {
    first: usize,
    at: u64,
    shown: i64,
    /// The latest time that a sample before this run is shown at.
    latest: i64,
    /// The last sample before it that decoding can begin with.
    begin: Option<usize>,
}

/// The samples of a track.
#[derive(Debug, Default)]
pub(crate) struct Line {
    /// How many samples may be stored before one that is shown before them.
    depth: usize,
    /// Each sample is shown just as long as the file says, whatever comes next: so it is with text.
    is_said: bool,
    runs: Vec<Run>,
    all: Vec<Small>,
    latest: Option<i64>,
    begin: Option<usize>,
}

/// Room for one more, of the bytes of memory that are left. It grows by half, and what it takes is counted when it does.
pub(crate) fn reserve<T>(all: &mut Vec<T>, room: &mut usize) -> Result<(), Error> {
    if all.len() < all.capacity() {
        return Ok(());
    }
    let more = all.len().wrapping_div(2).max(16);
    let bytes = more.saturating_mul(size_of::<T>());
    *room = room.checked_sub(bytes).ok_or(Error::TooLarge)?;
    all.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)
}

impl Line {
    pub(crate) fn new(depth: usize) -> Self {
        Self { depth, ..Self::default() }
    }

    /// One of text.
    pub(crate) fn of_text() -> Self {
        Self { is_said: true, ..Self::default() }
    }

    /// Forgets all samples, and keeps the memory.
    pub(crate) fn clear(&mut self) {
        self.runs.clear();
        self.all.clear();
        (self.latest, self.begin) = (None, None);
    }

    pub(crate) fn count(&self) -> usize {
        self.all.len()
    }

    pub(crate) fn push(&mut self, own: One, room: &mut usize) -> Result<(), Error> {
        let number = self.all.len();
        let small = |run: &Run| {
            Some(Small {
                at: u32::try_from(own.at.checked_sub(run.at)?).ok()?,
                size: own.size,
                shown: i32::try_from(own.shown.checked_sub(run.shown)?).ok()?,
                long: own.long.min(BEGINS.wrapping_sub(1)) | if own.begins { BEGINS } else { 0 },
            })
        };
        let last = self.runs.last().filter(|run| number.saturating_sub(run.first) < RUN);
        let small = if let Some(small) = last.and_then(small) {
            small
        } else {
            let run = Run {
                first: number,
                at: own.at,
                shown: own.shown,
                latest: self.latest.unwrap_or(i64::MIN),
                begin: self.begin,
            };
            reserve(&mut self.runs, room)?;
            self.runs.push(run);
            small(&run).ok_or(Error::Invalid("a sample that is nowhere"))?
        };
        reserve(&mut self.all, room)?;
        self.all.push(small);
        self.latest = Some(self.latest.map_or(own.shown, |latest| latest.max(own.shown)));
        if own.begins {
            self.begin = Some(number);
        }
        Ok(())
    }

    /// The run that a sample is in, and where its samples lie.
    fn run(&self, number: usize) -> Option<(&Run, usize)> {
        let after = self.runs.partition_point(|run| run.first <= number);
        let end = self.runs.get(after).map_or(self.all.len(), |run| run.first);
        Some((self.runs.get(after.checked_sub(1)?)?, end))
    }

    fn within(run: &Run, own: Small) -> One {
        One {
            at: run.at.saturating_add(own.at.into()),
            size: own.size,
            shown: run.shown.saturating_add(own.shown.into()),
            long: own.long & !BEGINS,
            begins: own.long & BEGINS != 0,
        }
    }

    pub(crate) fn get(&self, number: usize) -> Option<One> {
        let own = *self.all.get(number)?;
        Some(Self::within(self.run(number)?.0, own))
    }

    fn shown(&self, number: usize) -> Option<i64> {
        self.get(number).map(|own| own.shown)
    }

    /// The last sample up to this one that decoding can begin with.
    pub(crate) fn begin(&self, number: usize) -> Option<usize> {
        let (run, _) = self.run(number).filter(|_| number < self.all.len())?;
        let own = self.all.get(run.first..=number)?;
        let last = own.iter().rposition(|own| own.long & BEGINS != 0);
        last.map(|own| run.first.saturating_add(own)).or(run.begin)
    }

    /// The first sample that is shown after a time.
    fn after(&self, time: i64) -> Option<usize> {
        let last = self.runs.partition_point(|run| run.latest <= time).checked_sub(1)?;
        let first = self.runs.get(last)?.first;
        (first..self.all.len()).take(RUN).find(|own| self.shown(*own).is_some_and(|own| own > time))
    }

    /// The sample that is shown the latest of those before `end`; the last of several.
    fn latest(&self, end: usize) -> Option<(i64, usize)> {
        let (run, _) = self.run(end.checked_sub(1)?)?;
        let best = |from: usize, end: usize| {
            let mut best: Option<(i64, usize)> = None;
            for own in (from..end).take(RUN) {
                let shown = self.shown(own)?;
                if best.is_none_or(|best| shown >= best.0) {
                    best = Some((shown, own));
                }
            }
            best
        };
        let found = best(run.first, end)?;
        if run.latest <= found.0 {
            return Some(found);
        }
        // It lies in the last run before which none is as late.
        let before = self.runs.partition_point(|own| own.latest < run.latest).checked_sub(1)?;
        let end = self.runs.get(before.checked_add(1)?)?.first;
        best(self.runs.get(before)?.first, end)
    }

    /// The sample that is shown at a time: of those shown by then the last one. Whether that is so is only certain once more samples are known that
    /// are shown later than a codec can put before one that is not.
    pub(crate) fn at(&self, time: i64, is_whole: bool) -> Shown {
        let end = self.after(time).unwrap_or(self.all.len());
        let mut best = self.latest(end);
        let mut later = 0usize;
        for number in (end..self.all.len()).take(MOST_LOOKED_AT) {
            let Some(shown) = self.shown(number) else { break };
            if shown > time {
                later = later.saturating_add(1);
                if later > self.depth {
                    break;
                }
            } else if best.is_none_or(|own| shown >= own.0) {
                best = Some((shown, number));
            }
        }
        if later <= self.depth && !is_whole {
            return Shown::NotYet;
        }
        best.map_or(Shown::Nothing, |own| Shown::Sample(own.1))
    }

    /// Until when a sample is shown: until another is, or as long as the file says of it. `None` where that is not known yet.
    pub(crate) fn until(&self, own: One, is_whole: bool) -> Option<i64> {
        let said = (own.long > 0).then(|| own.shown.saturating_add(own.long.into()));
        if self.is_said && said.is_some() {
            return said;
        }
        let mut next: Option<i64> = None;
        let mut later = 0usize;
        let from = self.after(own.shown).unwrap_or(self.all.len());
        for number in (from..self.all.len()).take(MOST_LOOKED_AT) {
            let shown = self.shown(number)?;
            if shown > own.shown {
                next = Some(next.map_or(shown, |next| next.min(shown)));
            }
            if next.is_some_and(|next| shown >= next) {
                later = later.saturating_add(1);
                if later > self.depth {
                    return next;
                }
            }
        }
        if is_whole { next.or(said) } else { None }
    }

    /// Puts the samples from this one on at equal distances up to a time, if all of them have the time of the first.
    pub(crate) fn spread(&mut self, from: usize, to: i64) {
        let Some(start) = self.shown(from) else { return };
        let count = i64::try_from(self.all.len().saturating_sub(from)).unwrap_or(i64::MAX);
        let long = to.saturating_sub(start);
        if long <= 0 {
            return;
        }
        let mut which = self.runs.partition_point(|run| run.first <= from);
        let mut number = 0i64;
        let mut place = from;
        for own in self.all.iter_mut().skip(from) {
            // (A run that begins among them has its own time, which the differences go by.)
            if let Some(run) = self.runs.get_mut(which).filter(|run| run.first == place) {
                run.latest = run.latest.max(self.latest.unwrap_or(i64::MIN));
                which = which.saturating_add(1);
            }
            let run = which.checked_sub(1).and_then(|own| self.runs.get(own));
            let far = long.saturating_mul(number).checked_div(count).unwrap_or(0);
            let shown = start.saturating_add(far);
            let far = run.and_then(|run| i32::try_from(shown.checked_sub(run.shown)?).ok());
            if let Some(far) = far {
                own.shown = far;
                self.latest = self.latest.max(Some(shown));
            }
            number = number.saturating_add(1);
            place = place.saturating_add(1);
        }
    }
}

#[cfg(test)]
#[expect(clippy::arithmetic_side_effects, reason = "a test: small numbers made here")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn line(depth: usize, times: &[(i64, bool)]) -> Line {
        let mut line = Line::new(depth);
        let mut at = 100u64;
        for (shown, begins) in times {
            let own = One { at, size: 7, shown: *shown, long: 0, begins: *begins };
            line.push(own, &mut usize::MAX.clone()).unwrap();
            at = at.wrapping_mul(3) % 90_000_000_000;
            at = at.max(1);
        }
        line
    }

    /// Times of pictures of which each is stored after no more than `depth` that are shown later.
    fn stored(depth: usize, mut later: Vec<usize>) -> Vec<(i64, bool)> {
        // Each picks one of the next so many that are to be shown, and none is passed over by more than `depth`.
        let mut waiting: Vec<(i64, usize)> = Vec::new();
        let (mut all, mut next) = (Vec::new(), 0i64);
        let count = later.len();
        while all.len() < count {
            while waiting.len() <= depth && usize::try_from(next).unwrap() < count {
                waiting.push((next * 40, 0));
                next += 1;
            }
            let pick = later.pop().unwrap_or(0) % waiting.len();
            let pick = if waiting[..pick].iter().any(|own| own.1 >= depth) { 0 } else { pick };
            for own in &mut waiting[..pick] {
                own.1 += 1;
            }
            let own = waiting.remove(pick);
            all.push((own.0, pick == 0 && own.1 == 0));
        }
        all
    }

    proptest! {
        #[test]
        fn what_is_certain_stays_so(
            depth in 0usize..5,
            later in prop::collection::vec(0usize..6, 1..300),
        ) {
            let times = stored(depth, later);
            let whole = line(depth, &times);
            let end = i64::try_from(times.len()).unwrap() * 40;
            for time in (-40..end + 80).step_by(20) {
                let wanted = times.iter().enumerate().filter(|own| own.1.0 <= time).max_by_key(|own| own.1.0);
                let wanted = wanted.map_or(Shown::Nothing, |own| Shown::Sample(own.0));
                prop_assert_eq!(whole.at(time, true), wanted);
            }
            for (number, (shown, begins)) in times.iter().enumerate() {
                let own = whole.get(number).unwrap();
                prop_assert_eq!((own.shown, own.begins, own.size), (*shown, *begins, 7));
                let begin = times[..=number].iter().rposition(|own| own.1);
                prop_assert_eq!(whole.begin(number), begin);
                let next = (shown + 40 < end).then_some(shown + 40);
                prop_assert_eq!(whole.until(own, true), next);
            }
            // With fewer it says the same, or that it is not certain.
            for known in [times.len() / 3, times.len() / 2, times.len() - 1] {
                let part = line(depth, &times[..known]);
                let mut certain = 0;
                for time in (-40..end).step_by(40) {
                    let own = part.at(time, false);
                    if own != Shown::NotYet {
                        prop_assert_eq!(own, whole.at(time, true));
                        certain += 1;
                    }
                }
                prop_assert!(certain + 2 * depth + 1 >= known, "{} of {}", certain, known);
                for number in 0..known {
                    let own = part.get(number).unwrap();
                    let until = part.until(own, false);
                    prop_assert!(until.is_none() || until == whole.until(own, true));
                }
            }
        }
    }

    #[test]
    fn a_lace_is_spread_up_to_what_follows() {
        for before in [0i64, 10, 60, 63, 64, 130] {
            let mut times: Vec<_> = (0..before).map(|own| (own, true)).collect();
            times.extend([(before, true); 8]);
            let mut line = line(0, &times);
            let from = usize::try_from(before).unwrap();
            line.spread(from, before + 80);
            let own: Vec<_> =
                (from..from + 8).map(|own| line.shown(own).unwrap() - before).collect();
            assert_eq!(own, [0, 10, 20, 30, 40, 50, 60, 70], "{before}");
            let own = One { at: 1 << 40, size: 1, shown: before + 80, long: 5, begins: false };
            line.push(own, &mut 10_000).unwrap();
            assert_eq!(line.at(before + 25, false), Shown::Sample(from + 2));
            assert_eq!(line.at(before + 70, false), Shown::Sample(from + 7));
            assert_eq!(
                (line.at(before + 80, false), line.at(before + 80, true)),
                (Shown::NotYet, Shown::Sample(from + 8))
            );
            assert_eq!(line.until(own, true), Some(before + 85));
            assert_eq!(line.begin(from + 8), Some(from + 7));
        }
    }

    #[test]
    fn memory_is_within_what_there_is() {
        let mut line = Line::new(0);
        let mut room = 4000;
        let one = One { at: 5, size: 1, shown: 0, long: 0, begins: true };
        let mut count = 0;
        while line.push(one, &mut room).is_ok() {
            count += 1;
        }
        assert!((100..260).contains(&count), "{count}");
        assert_eq!(line.push(one, &mut room), Err(Error::TooLarge));
        assert!(line.all.capacity() * 16 + line.runs.capacity() * size_of::<Run>() <= 4000);
    }
}
