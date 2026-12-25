//! Why a picture is not whole.

/// Why a picture is not whole; more than one may be so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Missing {
    /// The file is damaged: some of it cannot be read, and is clear or left out.
    pub damaged: bool,
    /// Something is over the [`Limits`](crate::Limits), or groups are deeper in each other than is done here.
    pub limited: bool,
    /// The file may well be sound, but has something that is not done here: an effect on a layer, which is shown
    /// without it, or a mode that is not known.
    pub left_out: bool,
}

impl Missing {
    const NOTHING: Self = Self { damaged: false, limited: false, left_out: false };
    const DAMAGED: Self = Self { damaged: true, ..Self::NOTHING };
    const LIMITED: Self = Self { limited: true, ..Self::NOTHING };
    const LEFT_OUT: Self = Self { left_out: true, ..Self::NOTHING };

    /// Whether nothing is: the picture is whole.
    #[must_use]
    pub fn is_nothing(self) -> bool {
        self == Self::NOTHING
    }

    fn add(&mut self, other: Self, so: bool) {
        if so {
            self.damaged |= other.damaged;
            self.limited |= other.limited;
            self.left_out |= other.left_out;
        }
    }

    pub(crate) fn join(&mut self, other: Self) {
        self.add(other, true);
    }

    pub(crate) fn damage(&mut self, so: bool) {
        self.add(Self::DAMAGED, so);
    }

    pub(crate) fn limit(&mut self, so: bool) {
        self.add(Self::LIMITED, so);
    }

    pub(crate) fn leave_out(&mut self, so: bool) {
        self.add(Self::LEFT_OUT, so);
    }
}
