//! Why a picture is not whole.

use crate::Error;

/// Why a picture of a drawing is not whole; more than one may be so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Missing {
    /// The file is damaged, or a picture in it is.
    pub damaged: bool,
    /// Something is over the [`Limits`](crate::Limits), so it ended early, or was left out or made coarser.
    pub limited: bool,
    /// The file may well be sound, but has something that is not drawn here, or that nobody handed in: a
    /// picture in another file, a character no font has, a kind of picture that is not read.
    pub left_out: bool,
}

impl Missing {
    pub(crate) const NOTHING: Self = Self { damaged: false, limited: false, left_out: false };
    pub(crate) const DAMAGED: Self = Self { damaged: true, ..Self::NOTHING };
    pub(crate) const LIMITED: Self = Self { limited: true, ..Self::NOTHING };
    pub(crate) const LEFT_OUT: Self = Self { left_out: true, ..Self::NOTHING };

    /// Whether nothing is: the picture is whole.
    #[must_use]
    pub fn is_nothing(self) -> bool {
        self == Self::NOTHING
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.damaged |= other.damaged;
        self.limited |= other.limited;
        self.left_out |= other.left_out;
    }

    pub(crate) fn and(mut self, other: Self) -> Self {
        self.add(other);
        self
    }

    /// `self` when a thing is so.
    pub(crate) fn when(self, so: bool) -> Self {
        if so { self } else { Self::NOTHING }
    }

    /// The same of something in a font: what is wrong with that is not the drawing's damage.
    pub(crate) fn in_font(self) -> Self {
        Self { damaged: false, left_out: self.left_out || self.damaged, ..self }
    }

    /// Of a drawing within another that gives no picture.
    pub(crate) fn of_drawing(error: Error, data: &[u8]) -> Self {
        match error {
            // (What does not even begin as one is some other kind of picture.)
            Error::NotSvg if data.trim_ascii_start().starts_with(b"<") => Self::DAMAGED,
            Error::TooLarge { .. } | Error::WorkLimit | Error::OutOfMemory => Self::LIMITED,
            Error::NotSvg | Error::NoSize | Error::Encoding | Error::NoFont => Self::LEFT_OUT,
        }
    }
}

/// Writes what each decoder's errors mean for a drawing with such a picture in it.
macro_rules! from_decoder {
    ($($decoder:ident $(, $unread:ident)?;)*) => {
        $(impl Why for $decoder::Error {
            fn why(&self) -> Missing {
                match self {
                    Self::Truncated | Self::Corrupt(_) => Missing::DAMAGED,
                    Self::TooLarge { .. } | Self::WorkLimit | Self::OutOfMemory => Missing::LIMITED,
                    $(Self::$unread(_) => Missing::LEFT_OUT,)?
                }
            }
        })*
    };
}

/// An error that says what is missing for it.
pub(crate) trait Why {
    fn why(&self) -> Missing;
}

from_decoder! {
    paranoid_png, Unsupported;
    paranoid_jpeg, Unsupported;
    paranoid_gif, Unsupported;
    paranoid_webp;
}
