//! Why a picture is not whole.

use crate::Error;

/// Why a picture is not whole; more than one may be so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Missing {
    /// The file is damaged: some of it cannot be read, and is grey, or without its alpha.
    pub damaged: bool,
    /// A sharper picture is over the [`Limits`](crate::Limits), and a smaller one that comes before it is shown.
    pub limited: bool,
    /// The file may well be sound, but has something that is not done here: something is said of the picture that is
    /// not known, or it is in layers and only the first, the least sharp, is shown.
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

    /// What is missing for not having been read.
    pub(crate) fn unread(&mut self, why: Error) {
        match why {
            Error::Unsupported(_) => self.leave_out(true),
            Error::TooLarge { .. } | Error::WorkLimit | Error::OutOfMemory => {
                self.add(Self::LIMITED, true);
            }
            Error::Truncated | Error::Corrupt(_) => self.damage(true),
        }
    }

    /// Both what is missing here and what is there.
    pub(crate) fn join(&mut self, other: Self) {
        self.add(other, true);
    }

    pub(crate) fn damage(&mut self, so: bool) {
        self.add(Self::DAMAGED, so);
    }

    pub(crate) fn leave_out(&mut self, so: bool) {
        self.add(Self::LEFT_OUT, so);
    }
}
