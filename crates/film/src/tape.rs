//! Where the bytes of a stream lie in the file, whose pieces come one after another, and what times those have.

use crate::packets::Piece;

/// How many of the last pieces are known: a start code that ends in one can begin four before it, if they have a byte each.
const PIECES: usize = 6;

/// Where a piece of the stream begins: in it, and in the file; and how long it is.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    from: u64,
    at: u64,
    size: u64,
}

/// Where something begins: in the stream, and in the file, with how many bytes there are from there on in one piece; and where
/// in the file that ends which is before it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    pub(crate) from: u64,
    pub(crate) at: u64,
    pub(crate) left: u64,
    pub(crate) before: u64,
}

/// The last pieces of a stream.
#[derive(Debug, Default)]
pub(crate) struct Tape {
    /// How many bytes of the stream were seen.
    pub(crate) seen: u64,
    pieces: [Place; PIECES],
    /// The time of the last piece that has one, and where in the stream it begins; and of the one before.
    times: [Option<(u64, u64)>; 2],
}

impl Tape {
    /// The next bytes are those of a piece.
    pub(crate) fn piece(&mut self, own: Piece) {
        let [_, others @ ..] = self.pieces;
        let last = Place { from: self.seen, at: own.at, size: own.size };
        let mut all = others.iter().copied().chain([last]);
        self.pieces = std::array::from_fn(|_| all.next().unwrap_or_default());
        if let Some(time) = own.time {
            self.times = [self.times[1], Some((self.seen, time))];
        }
    }

    /// Where the byte of the stream is with this number: one of the last few.
    pub(crate) fn mark(&self, from: u64) -> Option<Mark> {
        let mut before = None;
        for own in &self.pieces {
            let into = from.checked_sub(own.from)?;
            if let Some(left) = own.size.checked_sub(into).filter(|left| *left > 0) {
                let at = own.at.saturating_add(into);
                let before = before.filter(|_| into == 0).unwrap_or(at);
                return Some(Mark { from, at, left, before });
            }
            before = Some(own.at.saturating_add(own.size));
        }
        None
    }

    /// The time of what begins there: that of the last piece that began before it. None of those is of use to what comes later.
    pub(crate) fn time(&mut self, from: u64) -> Option<u64> {
        let mut time = None;
        for own in &mut self.times {
            if let Some((_, own)) = own.take_if(|own| own.0 <= from) {
                time = Some(own);
            }
        }
        time
    }

    /// Where in the file the last byte that was seen ends. (Not where a piece ends that is cut off with the file.)
    pub(crate) fn end(&self) -> u64 {
        let last = self.pieces.last();
        last.map_or(0, |own| own.at.saturating_add(self.seen.saturating_sub(own.from)))
    }
}

/// How many bytes can be passed over, as no start code ends in them or in the three after them.
pub(crate) fn clear(bytes: &[u8]) -> usize {
    let mut at = 0usize;
    while let Some(&[_, _, third, _]) = bytes.get(at..).and_then(|own| own.first_chunk()) {
        if third <= 1 {
            break;
        }
        at = at.saturating_add(3);
    }
    at
}
