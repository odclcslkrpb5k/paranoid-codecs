//! The way to a time of a film that is Matroska, before all of it is read: by its cues, or, where it has none, by trying places.

/// A place where decoding can begin: when, in which cluster, and of which track. (In this order they are sorted.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Cue {
    pub(crate) time: i64,
    pub(crate) at: u64,
    pub(crate) track: u64,
}

/// A part of the file so small is not cut into smaller ones: a megabyte, some seconds of a film.
const SMALL: u64 = 1 << 20;
/// So many seconds before what is looked for is near enough. Clusters are up to 5 seconds long as most programs write them.
const NEAR: i64 = 5;
/// So many clusters are gone through one after the other, as each says where it ends, before a place is guessed: some megabytes apart, a guess
/// costs as much as some of these, as the next cluster has to be looked for there.
const HOPS: u32 = 16;
/// So many places are guessed from how many bytes a second had; after them the middle is taken, which always ends.
const GUESSES: u32 = 4;

/// What is being done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// A place is tried: what time has the next cluster?
    Try,
    /// The index is made from there on.
    Read,
}

/// The way to a time.
#[derive(Debug)]
pub(crate) struct Way {
    /// The track by its place among the others, and by its number; and the time, with what the film adds to it.
    pub(crate) track: usize,
    number: u64,
    pub(crate) time: i64,
    stored: i64,
    /// The first cluster.
    first: u64,
    /// Up to here it is early enough, and what time it is there, if that is known; and from here on it is too late.
    low: (u64, Option<i64>),
    high: u64,
    /// In so many bytes so much time went by.
    rate: Option<(u64, i64)>,
    tries: u32,
    hops: u32,
    /// Where the cluster ends that is the last one early enough, if it says so.
    after: Option<u64>,
    second: i64,
    stage: Stage,
    from: u64,
    /// How far to go back if that was too late, without cues of its own.
    back: u64,
    /// The cues are of no use.
    is_blind: bool,
}

impl Way {
    pub(crate) fn new(
        track: usize,
        number: u64,
        (time, stored): (i64, i64),
        first: u64,
        end: u64,
        second: i64,
    ) -> Self {
        Self {
            track,
            number,
            time,
            stored,
            first,
            low: (first, None),
            high: end,
            rate: None,
            tries: 0,
            hops: 0,
            after: Some(first),
            second,
            stage: Stage::Try,
            from: first,
            back: SMALL,
            is_blind: false,
        }
    }

    pub(crate) fn is_reading(&self) -> bool {
        self.stage == Stage::Read
    }

    /// Whether it begins after the film does.
    pub(crate) fn is_late(&self) -> bool {
        self.from > self.first
    }

    /// The last cue of this track up to a time and before a place. If the track has none, those of all are asked.
    fn cue(&self, cues: &[Cue], before: u64) -> Option<u64> {
        let end = cues.partition_point(|own| own.time <= self.stored);
        let early = cues.get(..end)?;
        let is_own = cues.iter().any(|own| own.track == self.number);
        // (Nor may it lie past the end.)
        let before = before.min(self.high);
        let fits = |own: &&Cue| own.at < before && (!is_own || own.track == self.number);
        early.iter().rev().find(fits).map(|own| own.at.max(self.first))
    }

    /// The next place to go to, and whether the next cluster has to be looked for there.
    pub(crate) fn next(&mut self, cues: &[Cue]) -> (u64, bool) {
        if self.stage == Stage::Read {
            return (self.from, self.is_blind && self.from > self.first);
        }
        if !cues.is_empty() {
            self.stage = Stage::Read;
            self.from = self.cue(cues, u64::MAX).unwrap_or(self.first);
            return (self.from, false);
        }
        self.is_blind = true;
        let (low, then) = self.low;
        let span = self.high.saturating_sub(low);
        let left = then.map(|then| self.stored.saturating_sub(then));
        let near = self.second.saturating_mul(NEAR);
        if let Some(after) = self.after.filter(|own| *own < self.high && self.hops < HOPS) {
            self.hops = self.hops.saturating_add(1);
            self.from = after;
            return (after, false);
        }
        // (The cluster after it is too late, or all that is left is small, or it is near.)
        let is_next = self.after.is_some_and(|own| own >= self.high);
        if is_next || span <= SMALL || left.is_some_and(|left| left <= near) {
            (self.stage, self.from) = (Stage::Read, low);
            return (low, false);
        }
        let guess = left.filter(|_| self.tries < GUESSES).and_then(|left| {
            let (bytes, over) = self.rate?;
            // (Half a cluster before it, as the next one that begins is what is found.)
            let time = u128::try_from(left.saturating_sub(near.wrapping_div(2))).ok()?;
            let all = time.saturating_mul(bytes.into()).checked_div(u128::try_from(over).ok()?)?;
            Some(u64::try_from(all).unwrap_or(u64::MAX))
        });
        let half = SMALL.wrapping_div(2);
        let ahead = guess.unwrap_or(span.wrapping_div(2)).min(span.saturating_sub(half)).max(half);
        self.from = low.saturating_add(ahead);
        self.tries = self.tries.saturating_add(1);
        self.hops = 0;
        (self.from, true)
    }

    /// What time has the cluster that was found from the place that was tried on, where it lies, and where it ends if it says so. `None` if there was
    /// none.
    pub(crate) fn tried(&mut self, time: Option<i64>, at: u64, end: Option<u64>) {
        match time {
            Some(time) if time <= self.stored => {
                let far = time.saturating_sub(self.low.1.unwrap_or(time));
                if far > 0 {
                    self.rate = Some((at.saturating_sub(self.low.0), far));
                }
                self.low = (at, Some(time));
                self.after = end.filter(|end| *end > at);
            }
            _ => self.high = self.from,
        }
    }

    /// Chooses an earlier place, as this one was too late: whether there is one.
    pub(crate) fn back(&mut self, cues: &[Cue]) -> bool {
        if self.from <= self.first {
            return false;
        }
        let is_own = cues.iter().any(|own| own.track == self.number);
        self.from = if is_own && !self.is_blind {
            self.cue(cues, self.from).unwrap_or(self.first)
        } else {
            // (Cues of others say where to begin, not how far back this track has something: a text can be minutes away. Twice as far each time, all
            // that is read again is a few times what lies between.)
            let from = self.from.saturating_sub(self.back).max(self.first);
            self.back = self.back.saturating_mul(2);
            let cue = if self.is_blind { None } else { self.cue(cues, from.saturating_add(1)) };
            cue.unwrap_or(if self.is_blind { from } else { self.first })
        };
        true
    }
}
