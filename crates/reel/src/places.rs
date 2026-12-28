//! In which place each sample of a film is shown, where the film's file does not say it, as AVI: known as soon as no sample that is still to come can be
//! shown earlier.

use crate::Error;

/// The most pictures that a codec lets wait for others, which is as many as H.264 and HEVC may hold.
const LATE: usize = 16;
/// So many samples wait at the most: a picture more than that, and each may have its second field in a sample of its own.
const WAITING: usize = 2 * (LATE + 1);

/// A sample that waits: when it is shown, which it is, and whether it has a picture of its own.
type Waiting = ((u32, i32), usize, bool);

/// The places of a film's samples, told as its headers are read.
#[derive(Debug)]
pub struct Places {
    all: Vec<Option<u32>>,
    waiting: [Option<Waiting>; WAITING],
    /// The place that is given next.
    next: u32,
    /// When the last sample is shown.
    last: (u32, i32),
}

impl Default for Places {
    fn default() -> Self {
        Self { all: Vec::new(), waiting: [None; WAITING], next: 0, last: (0, 0) }
    }
}

impl Places {
    /// Has room for one more: after that, [`Self::add`] needs none.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn reserve(&mut self) -> Result<(), Error> {
        self.all.try_reserve(1).map_err(|_e| Error::OutOfMemory)
    }

    /// The next sample: when its picture is shown, by which part of the film it is of, as these are shown one after the other, and by its order in that; or none, if it
    /// has no picture of its own, and it is taken to belong to the one before. And how many pictures there may be, stored before one and shown after it.
    pub fn add(&mut self, turn: Option<(u32, i32)>, late: usize) {
        let (sample, own) = (self.all.len(), turn.unwrap_or(self.last));
        if own.0 != self.last.0 {
            self.end();
        }
        self.last = own;
        self.all.push(None);
        if self.waiting.iter().all(Option::is_some) {
            self.settle();
        }
        if let Some(free) = self.waiting.iter_mut().find(|own| own.is_none()) {
            *free = Some((own, sample, turn.is_some()));
        }
        // (Of so many and one more, the first is shown before all that come.)
        let has_own = |own: &&Waiting| own.2;
        while self.waiting.iter().flatten().filter(has_own).nth(late.min(LATE)).is_some() {
            self.settle();
        }
    }

    /// No more samples come, or none that is shown before one of these.
    pub fn end(&mut self) {
        while self.settle() {}
    }

    /// Gives the first of those that wait its place, if there is one.
    fn settle(&mut self) -> bool {
        let Some(first) = self.waiting.iter().flatten().min().copied() else { return false };
        for own in self.waiting.iter_mut().filter(|own| **own == Some(first)) {
            *own = None;
        }
        if let Some(to) = self.all.get_mut(first.1) {
            *to = Some(self.next);
            self.next = self.next.saturating_add(1);
        }
        true
    }

    /// Which of all samples this one is shown as; or `None` if it is not known yet.
    #[must_use]
    pub fn place(&self, sample: usize) -> Option<usize> {
        usize::try_from((*self.all.get(sample)?)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Films drawn by lot, in which each picture is shown after at most `late` that are stored before it and shown after it.
    #[test]
    fn places_are_told_as_soon_as_they_are_certain_and_not_before() {
        let mut state = 1u64;
        let mut lot = |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(state >> 33).unwrap() % below
        };
        for round in 0..300usize {
            let late = round % 17;
            // Turns in the order of storing: a picture may only be put before so many that are there.
            let mut shown: Vec<usize> = Vec::new();
            for number in 0..60 {
                let back = lot(late + 1).min(shown.len());
                shown.insert(shown.len() - back, number);
            }
            let turn = |number| shown.iter().position(|own| *own == number).unwrap();
            let mut places = Places::default();
            for number in 0..60 {
                places.reserve().unwrap();
                places.add(Some((0, i32::try_from(turn(number)).unwrap())), late);
                for before in 0..=number {
                    // Certain if there are more than so many that are shown no earlier.
                    let after = (0..=number).filter(|own| turn(*own) >= turn(before)).count();
                    let wanted = (after > late).then(|| turn(before));
                    assert_eq!(places.place(before), wanted, "{late}: {before} of {number}");
                }
            }
            places.end();
            assert!((0..60).all(|own| places.place(own) == Some(turn(own))));
            assert_eq!(places.place(60), None);
        }
    }

    #[test]
    fn what_begins_anew_comes_after_all_before() {
        let mut places = Places::default();
        for turn in [Some((0, 0)), Some((0, 8)), Some((0, 4)), Some((1, -2)), None, Some((1, 2))] {
            places.reserve().unwrap();
            places.add(turn, 3);
        }
        let told = |places: &Places| (0..6).map(|own| places.place(own)).collect::<Vec<_>>();
        assert_eq!(told(&places), [Some(0), Some(2), Some(1), None, None, None]);
        places.end();
        // (What has no picture comes right after the one before.)
        assert_eq!(told(&places), [Some(0), Some(2), Some(1), Some(3), Some(4), Some(5)]);
    }

    /// Whatever is told of them, each gets a place of its own.
    #[test]
    fn a_film_that_breaks_its_word_still_has_all_places() {
        let mut places = Places::default();
        for number in 0..500i32 {
            places.reserve().unwrap();
            let turn = (number * 7919) % 501 - 250;
            places
                .add((number % 5 > 1).then_some((0, turn)), usize::try_from(number % 40).unwrap());
        }
        places.end();
        let mut all: Vec<_> = (0..500).map(|own| places.place(own).unwrap()).collect();
        all.sort_unstable();
        assert!(all.into_iter().eq(0..500));
    }
}
