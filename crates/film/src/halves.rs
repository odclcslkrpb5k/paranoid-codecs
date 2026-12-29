//! The way to a time of a film that has times at each piece, before there is an index of all of it: by halves, or from where the film says.

/// A part of the file so small is read, and not cut into smaller ones: half a megabyte.
const SMALL: u64 = 1 << 19;

/// The way to a time of a track: between these places it begins, and one was tried.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Way {
    pub(crate) track: usize,
    pub(crate) time: i64,
    /// Nothing lies before it.
    first: u64,
    low: u64,
    high: u64,
    /// The index is made, from this place on; or it is tried.
    pub(crate) is_reading: bool,
    pub(crate) from: u64,
    /// How far to go back if that was too late; or to where, if the film says that decoding can begin there.
    back: u64,
    before: Option<u64>,
}

impl Way {
    /// Between two places. Where the film says from where on to decode, and what comes before that, those are taken.
    pub(crate) fn new(
        (track, time): (usize, i64),
        (first, end): (u64, u64),
        said: (Option<u64>, Option<u64>),
    ) -> Self {
        let (low, high) = said.0.map_or((first, end), |own| (own, own));
        let own = Self {
            track,
            time,
            first,
            low,
            high,
            is_reading: false,
            from: first,
            back: SMALL,
            before: said.1.filter(|_| said.0.is_some()),
        };
        own.halved()
    }

    /// Tries the place in the middle, or begins where it is not later, if that is close.
    fn halved(self) -> Self {
        let span = self.high.saturating_sub(self.low);
        let is_reading = span <= SMALL;
        let half = if is_reading { 0 } else { span.wrapping_shr(1) };
        Self { is_reading, from: self.low.saturating_add(half), ..self }
    }

    /// The place that was tried is early enough, or it is not.
    pub(crate) fn tried(self, is_early: bool) -> Self {
        let from = self.from;
        if is_early { Self { low: from, ..self } } else { Self { high: from, ..self } }.halved()
    }

    /// From an earlier place on; `None` if there is none.
    pub(crate) fn earlier(self) -> Option<Self> {
        (self.from > self.first).then_some(())?;
        let before = self.before.filter(|own| *own < self.from);
        let from = before.unwrap_or(self.from.saturating_sub(self.back)).max(self.first);
        Some(Self { from, before: None, back: self.back.saturating_mul(2), ..self })
    }

    /// Whether it is read from the beginning of all.
    pub(crate) fn is_at_first(&self) -> bool {
        self.from <= self.first
    }
}
