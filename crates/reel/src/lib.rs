#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Which frames of a film a picture is made of, and which of those that are decoded to keep: the same for every codec of
//! films, whose headers say what each frame is made of.
//!
//! A codec numbers its frames as they come, so that each is made only of some with lower numbers, and says of each what
//! [`Film`] asks. A [`Reel`] holds decoded frames; [`Reel::plan`] says what is still to be decoded for one, and
//! [`Reel::make_room`] lets go of what is needed least.

/// The most frames that are held, however small they are, as each is looked for among all.
pub const HELD: usize = 512;
/// Work for each frame that is needed, as it is looked for among all that are held (at most [`HELD`], a nanosecond each).
pub const LOOK_WORK: u64 = 512;

/// Why there is no plan, or no room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// It would be more work than is left.
    WorkLimit,
    /// Memory for it could not be had.
    OutOfMemory,
    /// A frame that is needed is not known.
    Missing,
    /// What is needed at once is more than may be held.
    Full,
}

/// What a codec knows of its frames before they are decoded.
pub trait Film {
    /// The frames that one is made of; `None` in place of one that is not there and cannot be done without.
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>>;
    /// How many pixels one has; none if there is no such frame.
    fn pixels(&self, number: usize) -> Option<u64>;
}

/// What is to be decoded for a frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The frames that are not held, in their order; the last is the one that is wanted.
    pub todo: Vec<usize>,
    /// For each frame up to that one, the last that needs it: 0 if none does.
    last: Vec<usize>,
}

impl Plan {
    /// How many pixels there are to decode.
    #[must_use]
    pub fn pixels(&self, film: &impl Film) -> u64 {
        let each = self.todo.iter().filter_map(|&number| film.pixels(number));
        each.fold(0, u64::saturating_add)
    }

    /// Whether a frame is needed for one of so high a number, or for one after it.
    fn needs(&self, frame: usize, number: usize) -> bool {
        self.last.get(frame).is_some_and(|own| *own >= number.max(1))
    }
}

struct Held<F> {
    number: usize,
    /// When it was last of use.
    turn: u64,
    pixels: u64,
    frame: F,
}

/// Frames that are decoded.
pub struct Reel<F> {
    held: Vec<Held<F>>,
    turn: u64,
}

impl<F> std::fmt::Debug for Reel<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reel").field("held", &self.held.len()).finish_non_exhaustive()
    }
}

impl<F> Default for Reel<F> {
    fn default() -> Self {
        Self { held: Vec::new(), turn: 0 }
    }
}

impl<F> Reel<F> {
    /// A frame, if it is held.
    #[must_use]
    pub fn get(&self, number: usize) -> Option<&F> {
        self.held.iter().find(|own| own.number == number).map(|own| &own.frame)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn pixels(&self) -> u64 {
        self.held.iter().fold(0, |sum, own| sum.saturating_add(own.pixels))
    }

    /// Lets go of one: it was made of what it should not have been.
    pub fn forget(&mut self, number: usize) {
        self.held.retain(|own| own.number != number);
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held.
    pub fn let_go(&mut self, pixels: u64) {
        while self.pixels() > pixels {
            let oldest = self.held.iter().min_by_key(|own| (own.turn, own.number));
            let Some(number) = oldest.map(|own| own.number) else { return };
            self.forget(number);
        }
    }

    /// What is to be decoded for a frame, and before it. `work` grows by one for each frame before it and by [`LOOK_WORK`] for
    /// each that is needed, to `most` at the most.
    ///
    /// # Errors
    /// As [`Error`] says, but for [`Error::Full`].
    pub fn plan(
        &self,
        film: &impl Film,
        wanted: usize,
        (work, most): (&mut u64, u64),
    ) -> Result<Plan, Error> {
        let mut spend = |units: u64| {
            *work = work.checked_add(units).filter(|own| *own <= most).ok_or(Error::WorkLimit)?;
            Ok(())
        };
        spend(u64::try_from(wanted).unwrap_or(u64::MAX))?;
        let mut last = Vec::new();
        let long = wanted.saturating_add(1);
        last.try_reserve_exact(long).map_err(|_e| Error::OutOfMemory)?;
        last.resize(long, 0usize);
        if let Some(slot) = last.last_mut() {
            *slot = usize::MAX;
        }
        let mut todo = Vec::new();
        // (Each is only made of some before it: so all that need it are seen before it is.)
        for number in (0..=wanted).rev() {
            if last.get(number).is_none_or(|own| *own == 0) {
                continue;
            }
            spend(LOOK_WORK)?;
            if self.get(number).is_some() {
                continue;
            }
            for used in film.uses(number) {
                let used = used.filter(|used| *used < number).ok_or(Error::Missing)?;
                let slot = last.get_mut(used).ok_or(Error::Missing)?;
                *slot = (*slot).max(number);
            }
            todo.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            todo.push(number);
        }
        todo.reverse();
        Ok(Plan { todo, last })
    }

    /// Those that are held and needed are of use now, and all that are put in until the next call.
    pub fn begin(&mut self, plan: &Plan) {
        self.turn = self.turn.saturating_add(1);
        for own in self.held.iter_mut().filter(|own| plan.needs(own.number, 0)) {
            own.turn = self.turn;
        }
    }

    /// Lets go of frames until there is room for one more, with no more than `most` pixels held: of those that neither it nor one
    /// after it needs, the one that was of no use for longest.
    ///
    /// # Errors
    /// [`Error::Full`] if all are needed, [`Error::Missing`] if there is no such frame, and [`Error::OutOfMemory`].
    pub fn make_room(
        &mut self,
        film: &impl Film,
        (number, plan): (usize, &Plan),
        most: u64,
    ) -> Result<(), Error> {
        let own = film.pixels(number).ok_or(Error::Missing)?;
        self.held.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        while self.pixels().saturating_add(own) > most || self.held.len() >= HELD {
            let spare = self.held.iter().filter(|own| !plan.needs(own.number, number));
            let oldest = spare.min_by_key(|own| (own.turn, own.number));
            let gone = oldest.map(|own| own.number).ok_or(Error::Full)?;
            self.forget(gone);
        }
        Ok(())
    }

    /// Keeps a frame, for which there is room.
    pub fn put(&mut self, film: &impl Film, number: usize, frame: F) {
        let pixels = film.pixels(number).unwrap_or(0);
        self.held.push(Held { number, turn: self.turn, pixels, frame });
    }
}

#[cfg(test)]
#[expect(
    clippy::arithmetic_side_effects,
    reason = "tests: a made film, where a failure is a test failure"
)]
mod tests {
    use super::*;

    /// What each frame is made of. Each has 10 pixels, but for the last, which has 25.
    struct Made(Vec<Vec<Option<usize>>>);

    impl Film for Made {
        fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
            self.0.get(number).into_iter().flatten().copied()
        }

        fn pixels(&self, number: usize) -> Option<u64> {
            (number < self.0.len()).then_some(if number + 1 == self.0.len() { 25 } else { 10 })
        }
    }

    fn made(all: &[&[usize]]) -> Made {
        Made(all.iter().map(|own| own.iter().map(|&own| Some(own)).collect()).collect())
    }

    const NO_LIMIT: u64 = u64::MAX;

    /// Decodes one, a frame being its number and those that were there when it was made.
    fn decode(reel: &mut Reel<Vec<usize>>, film: &Made, wanted: usize, most: u64) -> Vec<usize> {
        let plan = reel.plan(film, wanted, (&mut 0, NO_LIMIT)).unwrap();
        reel.begin(&plan);
        for &number in &plan.todo {
            reel.make_room(film, (number, &plan), most).unwrap();
            let used: Vec<_> = film.uses(number).flatten().collect();
            assert!(used.iter().all(|&used| reel.get(used).is_some()), "{number} needs {used:?}");
            reel.put(film, number, used);
            assert!(reel.pixels() <= most, "{number}");
        }
        assert_eq!(reel.get(wanted), Some(&film.uses(wanted).flatten().collect()));
        plan.todo
    }

    #[test]
    fn only_what_is_needed_and_is_not_held_is_to_do() {
        let film = made(&[&[], &[0], &[1, 0], &[], &[3], &[4, 1], &[]]);
        let mut reel = Reel::default();
        assert!(reel.is_empty());
        assert_eq!(decode(&mut reel, &film, 4, 100), [3, 4]);
        assert_eq!(decode(&mut reel, &film, 5, 100), [0, 1, 5]);
        assert_eq!(decode(&mut reel, &film, 2, 100), [2]);
        assert_eq!(decode(&mut reel, &film, 2, 100), []);
        reel.forget(1);
        let plan = reel.plan(&film, 1, (&mut 0, NO_LIMIT)).unwrap();
        assert_eq!((plan.todo.as_slice(), plan.pixels(&film)), (&[1][..], 10));
        let plan = reel.plan(&film, 6, (&mut 0, NO_LIMIT)).unwrap();
        assert_eq!(plan.pixels(&film), 25);
        reel.clear();
        assert!(reel.is_empty());
    }

    /// With room for no more than what is needed at once, what is needed no more goes, and nothing else.
    #[test]
    fn there_is_room_for_what_is_needed() {
        let film = made(&[&[], &[0], &[1], &[2, 1], &[3], &[4, 3], &[]]);
        let mut reel = Reel::default();
        assert_eq!(decode(&mut reel, &film, 5, 30), [0, 1, 2, 3, 4, 5]);
        assert!(reel.get(5).is_some() && reel.get(4).is_some() && reel.get(3).is_some());
        // Too little for the three.
        let mut reel = Reel::<Vec<usize>>::default();
        let plan = reel.plan(&film, 5, (&mut 0, NO_LIMIT)).unwrap();
        for number in 0..3 {
            reel.make_room(&film, (number, &plan), 20).unwrap();
            reel.put(&film, number, Vec::new());
        }
        assert_eq!(reel.make_room(&film, (3, &plan), 20), Err(Error::Full));
        assert_eq!(reel.make_room(&film, (7, &plan), 20), Err(Error::Missing));
    }

    #[test]
    fn what_was_of_no_use_for_longest_goes_first() {
        let film = made(&[&[], &[], &[], &[], &[]]);
        let mut reel = Reel::default();
        for wanted in [0, 1, 2, 0] {
            decode(&mut reel, &film, wanted, 30);
        }
        // (The first was of use again.)
        decode(&mut reel, &film, 3, 30);
        assert_eq!([0, 1, 2, 3].map(|own| reel.get(own).is_some()), [true, false, true, true]);
        reel.let_go(20);
        assert_eq!([0, 2, 3].map(|own| reel.get(own).is_some()), [true, false, true]);
        reel.let_go(19);
        assert_eq!(reel.pixels(), 10);
        reel.let_go(0);
        assert!(reel.is_empty());
    }

    #[test]
    fn there_are_never_more_than_so_many() {
        let film = Made(vec![Vec::new(); HELD + 9]);
        let mut reel = Reel::default();
        for wanted in 0..HELD + 5 {
            decode(&mut reel, &film, wanted, NO_LIMIT);
        }
        assert_eq!(reel.held.len(), HELD);
        assert!(reel.get(4).is_none() && reel.get(5).is_some());
    }

    #[test]
    fn work_is_counted_and_what_is_missing_is_told() {
        let film = made(&[&[], &[0], &[1]]);
        let reel = Reel::<()>::default();
        let mut work = 5;
        let least = 2 + 3 * LOOK_WORK;
        assert!(reel.plan(&film, 2, (&mut work, 5 + least)).is_ok());
        assert_eq!(work, 5 + least);
        assert_eq!(reel.plan(&film, 2, (&mut 0, least - 1)), Err(Error::WorkLimit));
        // One that is not there; one that is made of itself, or of a later one.
        for used in [None, Some(1), Some(2)] {
            let film = Made(vec![Vec::new(), vec![used], Vec::new()]);
            assert_eq!(reel.plan(&film, 1, (&mut 0, NO_LIMIT)), Err(Error::Missing), "{used:?}");
        }
    }

    /// Each made of all before it: which takes no longer for that.
    #[test]
    fn a_long_film_is_planned_at_once() {
        let film = Made(
            (0..2000).map(|own: usize| (own.saturating_sub(3)..own).map(Some).collect()).collect(),
        );
        let reel = Reel::<()>::default();
        assert_eq!(reel.plan(&film, 1999, (&mut 0, NO_LIMIT)).unwrap().todo.len(), 2000);
    }
}
