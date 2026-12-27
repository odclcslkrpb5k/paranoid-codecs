//! What stands for [`Units`] where this crate is built without H.264 and HEVC: there is none.

use crate::Error;
use crate::packets::Piece;
use crate::pictures::{Found, Sequence};

/// No value of this can be made, so nothing of what follows ever runs.
#[derive(Debug)]
pub(crate) enum Units {}

impl Units {
    pub(crate) const fn new(_codec: [u8; 4]) -> Option<Self> {
        None
    }

    pub(crate) fn again(&self) -> Result<Self, Error> {
        match *self {}
    }

    pub(crate) fn held(&self) -> usize {
        match *self {}
    }

    pub(crate) fn piece(&mut self, _own: Piece) {
        match *self {}
    }

    pub(crate) fn bytes(
        &mut self,
        _bytes: &[u8],
        _found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match *self {}
    }

    pub(crate) fn end(
        &mut self,
        _found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match *self {}
    }
}
