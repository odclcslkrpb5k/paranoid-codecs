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

pub mod crew;
mod places;

pub use places::Places;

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

impl<F> Held<F> {
    /// What is lowest goes first.
    fn rank(&self, worth: &Worth) -> (u64, u64, usize) {
        (worth.of(self.number), self.turn, self.number)
    }
}

/// What each frame is worth: see [`Reel::worth`]. By default all are the same, so that only their last use counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worth {
    all: Vec<u64>,
}

impl Worth {
    /// What a frame is worth by this.
    #[must_use]
    pub fn of(&self, number: usize) -> u64 {
        self.all.get(number).copied().unwrap_or(0)
    }
}

/// Frames that are not held yet, as they are still being made: see [`Reel::make_room_beside`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    pub frames: usize,
    /// How many pixels they have together.
    pub pixels: u64,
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

    /// Lets go of what is worth least, and of that what was of no use for longest, until no more than so many pixels are held.
    pub fn let_go(&mut self, pixels: u64, worth: &Worth) {
        while self.pixels() > pixels {
            let least = self.held.iter().min_by_key(|own| own.rank(worth));
            let Some(number) = least.map(|own| own.number) else { return };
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

    /// What frames are worth, `own` saying what each of the first so many is worth by itself. One that is held is also worth as much
    /// as any that is not, and would be decoded from it: or, of those near to what is wanted, the frames that all others are made
    /// of would go first. `next` is what the frame after all of these is worth, of which nothing is known yet; and so is each of `kept` at least, which are
    /// those that it can be made of. `work` grows by one for each frame, to `most` at the most.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`].
    pub fn worth(
        &self,
        film: &impl Film,
        (count, own): (usize, impl Fn(usize) -> u64),
        (next, kept): (u64, impl IntoIterator<Item = usize>),
        (work, most): (&mut u64, u64),
    ) -> Result<Worth, Error> {
        let units = u64::try_from(count).unwrap_or(u64::MAX);
        *work = work.checked_add(units).filter(|own| *own <= most).ok_or(Error::WorkLimit)?;
        let mut all = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        all.resize(count, (0, false));
        for (number, to) in (0..usize::MAX).zip(&mut all) {
            to.0 = own(number);
        }
        for number in kept {
            if let Some(to) = all.get_mut(number) {
                to.0 = to.0.max(next);
            }
        }
        for own in &self.held {
            if let Some(to) = all.get_mut(own.number) {
                to.1 = true;
            }
        }
        for number in (0..count).rev() {
            let Some(&(worth, false)) = all.get(number) else { continue };
            for used in film.uses(number).flatten().filter(|used| *used < number) {
                if let Some(to) = all.get_mut(used) {
                    to.0 = to.0.max(worth);
                }
            }
        }
        let mut worth = Worth::default();
        worth.all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for own in all {
            worth.all.push(own.0);
        }
        Ok(worth)
    }

    /// Those that are held and needed are of use now, and all that are put in until the next call.
    pub fn begin(&mut self, plan: &Plan) {
        self.turn = self.turn.saturating_add(1);
        for own in self.held.iter_mut().filter(|own| plan.needs(own.number, 0)) {
            own.turn = self.turn;
        }
    }

    /// Lets go of frames until there is room for one more, with no more than `most` pixels held: of those that neither it nor one
    /// after it needs, the one that is worth least, as [`Self::let_go`] has it. The last of them is given back: its memory is there, and
    /// can be used for the one that comes.
    ///
    /// # Errors
    /// [`Error::Full`] if all are needed, [`Error::Missing`] if there is no such frame, and [`Error::OutOfMemory`].
    pub fn make_room(
        &mut self,
        film: &impl Film,
        (number, plan): (usize, &Plan),
        most: u64,
        worth: &Worth,
    ) -> Result<Option<F>, Error> {
        self.make_room_beside(film, (number, plan), most, worth, (Beside::default(), &|_| false))
    }

    /// [`Self::make_room`] while others are still being made, for which there has to be room too; and those that they need are kept,
    /// as `is_kept` says.
    ///
    /// # Errors
    /// As [`Self::make_room`].
    pub fn make_room_beside(
        &mut self,
        film: &impl Film,
        (number, plan): (usize, &Plan),
        most: u64,
        worth: &Worth,
        (beside, is_kept): (Beside, &dyn Fn(usize) -> bool),
    ) -> Result<Option<F>, Error> {
        let own = film.pixels(number).ok_or(Error::Missing)?.saturating_add(beside.pixels);
        let mut free = None;
        // (Room for all of them, so that none is needed when they are put in.)
        let count = beside.frames.saturating_add(1);
        self.held.try_reserve(count).map_err(|_e| Error::OutOfMemory)?;
        while self.pixels().saturating_add(own) > most
            || self.held.len().saturating_add(beside.frames) >= HELD
        {
            let spare = self.held.iter();
            let spare = spare.filter(|own| !plan.needs(own.number, number) && !is_kept(own.number));
            let least = spare.min_by_key(|own| own.rank(worth));
            let gone = least.map(|own| own.number).ok_or(Error::Full)?;
            let at = self.held.iter().position(|own| own.number == gone).ok_or(Error::Full)?;
            free = Some(self.held.swap_remove(at).frame);
        }
        Ok(free)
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
            reel.make_room(film, (number, &plan), most, &Worth::default()).unwrap();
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
            reel.make_room(&film, (number, &plan), 20, &Worth::default()).unwrap();
            reel.put(&film, number, Vec::new());
        }
        for (number, wanted) in [(3, Error::Full), (7, Error::Missing)] {
            let room = reel.make_room(&film, (number, &plan), 20, &Worth::default());
            assert_eq!(room, Err(wanted));
        }
    }

    /// While others are being made there is less room, and what they need stays.
    #[test]
    fn there_is_room_beside_what_is_being_made() {
        let film = made(&[&[], &[], &[], &[], &[]]);
        let mut reel = Reel::default();
        for wanted in 0..3 {
            decode(&mut reel, &film, wanted, NO_LIMIT);
        }
        let plan = reel.plan(&film, 3, (&mut 0, NO_LIMIT)).unwrap();
        let held = |reel: &Reel<_>| [0, 1, 2].map(|own| reel.get(own).is_some());
        let beside = Beside { frames: 1, pixels: 10 };
        let none = Worth::default();
        let mut room = |most, kept: &dyn Fn(usize) -> bool| {
            reel.make_room_beside(&film, (3, &plan), most, &none, (beside, kept))
                .map(|_| held(&reel))
        };
        assert_eq!(room(50, &|_| false), Ok([true; 3]));
        // (The first would go first.)
        assert_eq!(room(40, &|own| own == 0), Ok([true, false, true]));
        assert_eq!(room(30, &|own| own != 1), Err(Error::Full));
        assert_eq!(room(20, &|_| false), Ok([false; 3]));
        assert_eq!(room(19, &|_| false), Err(Error::Full));
        let far = |own: usize| u64::try_from(own).unwrap();
        let worth = reel.worth(&film, (3, far), (0, None), (&mut 0, NO_LIMIT)).unwrap();
        assert_eq!([0, 2, 7].map(|own| worth.of(own)), [0, 2, 0]);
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
        reel.let_go(20, &Worth::default());
        assert_eq!([0, 2, 3].map(|own| reel.get(own).is_some()), [true, false, true]);
        reel.let_go(19, &Worth::default());
        assert_eq!(reel.pixels(), 10);
        reel.let_go(0, &Worth::default());
        assert!(reel.is_empty());
    }

    /// What is worth least goes first, whenever it was of use; but never what is needed.
    #[test]
    fn what_is_worth_least_goes_first() {
        let film = made(&[&[], &[], &[], &[], &[0], &[]]);
        let mut reel = Reel::default();
        for wanted in 0..4 {
            decode(&mut reel, &film, wanted, NO_LIMIT);
        }
        // (As when a film goes back: what comes next was of use longest ago.)
        let far = |own: usize| u64::try_from(own).unwrap();
        let near = |own: usize| 9 - far(own);
        let plan = reel.plan(&film, 4, (&mut 0, NO_LIMIT)).unwrap();
        let worth = reel.worth(&film, (6, far), (0, None), (&mut 0, NO_LIMIT)).unwrap();
        reel.make_room(&film, (4, &plan), 40, &worth).unwrap();
        assert_eq!([0, 1, 2, 3].map(|own| reel.get(own).is_some()), [true, false, true, true]);
        let worth = reel.worth(&film, (6, near), (0, None), (&mut 0, NO_LIMIT)).unwrap();
        reel.let_go(20, &worth);
        assert_eq!([0, 2, 3].map(|own| reel.get(own).is_some()), [true, true, false]);
        reel.let_go(10, &worth);
        assert!(reel.get(0).is_some());
        let mut work = 0;
        assert_eq!(reel.worth(&film, (6, far), (0, None), (&mut work, 5)), Err(Error::WorkLimit));
        assert!(reel.worth(&film, (6, far), (0, None), (&mut work, 6)).is_ok());
        assert_eq!(work, 6);
    }

    /// One is worth as much as what would have to be decoded from it, and is not held.
    #[test]
    fn what_others_are_made_of_is_worth_as_much() {
        let film = made(&[&[], &[0], &[1], &[2], &[3], &[]]);
        let mut reel = Reel::default();
        decode(&mut reel, &film, 3, NO_LIMIT);
        let own = |number: usize| [1, 2, 3, 4, 9, 5][number];
        let worth = |reel: &Reel<_>| {
            reel.worth(&film, (6, own), (0, None), (&mut 0, NO_LIMIT)).unwrap().all
        };
        // (All that the fifth needs before the fourth is of no more use for it.)
        assert_eq!(worth(&reel), [1, 2, 3, 9, 9, 5]);
        reel.forget(3);
        assert_eq!(worth(&reel), [1, 2, 9, 9, 9, 5]);
    }

    /// What a frame that is not known yet can be made of is worth as much as that, held or not; and no less than it was.
    #[test]
    fn what_the_next_can_be_made_of_is_worth_as_much() {
        let film = made(&[&[], &[0], &[1], &[2]]);
        let mut reel = Reel::default();
        decode(&mut reel, &film, 1, NO_LIMIT);
        let own = |number: usize| [1, 8, 3, 4][number];
        let kept = [0, 1, 2, 9];
        let worth = reel.worth(&film, (4, own), (6, kept), (&mut 0, NO_LIMIT)).unwrap();
        assert_eq!(worth.all, [6, 8, 6, 4]);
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
