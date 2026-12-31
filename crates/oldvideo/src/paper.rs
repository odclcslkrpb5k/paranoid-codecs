//! What pictures are drawn on; and a stand-in for it that only finds out whether nothing of the picture before is left.

use crate::{Error, many};

/// The side of the squares that most of these codecs draw.
pub(crate) const SIDE: usize = 4;
/// The pixels of a square, line after line.
pub(crate) type Square = [u32; SIDE * SIDE];

/// Something to draw on. What is past its edges is left out.
pub(crate) trait Paper {
    /// How many pixels a line has: a run is followed no further, however long it says that it is.
    fn wide(&self) -> usize;

    /// Pixels side by side.
    fn put(&mut self, x: usize, y: usize, line: &[u32]);
    /// So many of one colour.
    fn run(&mut self, x: usize, y: usize, count: usize, colour: u32);
    /// The square that begins there, as it is by now.
    fn square(&self, x: usize, y: usize) -> Square;

    fn put_square(&mut self, x: usize, y: usize, own: &Square) {
        for (line, down) in own.as_chunks::<SIDE>().0.iter().zip(0..SIDE) {
            self.put(x, y.saturating_add(down), line);
        }
    }

    fn fill_square(&mut self, x: usize, y: usize, colour: u32) {
        self.put_square(x, y, &[colour; SIDE * SIDE]);
    }
}

/// A picture as it is drawn: colours, or their numbers in a palette. It is as large as whole squares are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sheet {
    pub(crate) wide: usize,
    pub(crate) pixels: Vec<u32>,
}

/// The first multiple of a square's side that is no less.
pub(crate) fn whole(side: usize) -> usize {
    side.div_ceil(SIDE).saturating_mul(SIDE)
}

impl Sheet {
    pub(crate) fn new(width: usize, height: usize, colour: u32) -> Result<Self, Error> {
        let wide = whole(width);
        Ok(Self { wide, pixels: many(wide.saturating_mul(whole(height)), colour)? })
    }

    pub(crate) fn line(&self, y: usize) -> &[u32] {
        let from = y.saturating_mul(self.wide);
        self.pixels.get(from..from.saturating_add(self.wide)).unwrap_or_default()
    }

    fn part(&mut self, x: usize, y: usize, count: usize) -> &mut [u32] {
        let from = y.saturating_mul(self.wide);
        let line = self.pixels.get_mut(from..from.saturating_add(self.wide)).unwrap_or_default();
        let to = x.saturating_add(count).min(line.len());
        line.get_mut(x..to).unwrap_or_default()
    }
}

impl Paper for Sheet {
    fn wide(&self) -> usize {
        self.wide
    }

    fn put(&mut self, x: usize, y: usize, line: &[u32]) {
        for (to, own) in self.part(x, y, line.len()).iter_mut().zip(line) {
            *to = *own;
        }
    }

    fn run(&mut self, x: usize, y: usize, count: usize, colour: u32) {
        self.part(x, y, count).fill(colour);
    }

    fn square(&self, x: usize, y: usize) -> Square {
        let mut own = [0; SIDE * SIDE];
        for (to, down) in own.as_chunks_mut::<SIDE>().0.iter_mut().zip(0..SIDE) {
            let line = self.line(y.saturating_add(down)).get(x..).and_then(|own| own.first_chunk());
            *to = line.copied().unwrap_or_default();
        }
        own
    }
}

/// Counts what is drawn.
pub(crate) struct Count {
    width: usize,
    height: usize,
    pub(crate) drawn: usize,
}

impl Count {
    /// `width` and `height` are of what has to be drawn.
    pub(crate) fn new(width: usize, height: usize) -> Self {
        Self { width, height, drawn: 0 }
    }

    /// Whether all was drawn, as long as nothing was drawn twice.
    pub(crate) fn is_all(&self) -> bool {
        self.drawn >= self.width.saturating_mul(self.height)
    }
}

impl Paper for Count {
    fn wide(&self) -> usize {
        self.width
    }

    fn put(&mut self, x: usize, y: usize, line: &[u32]) {
        self.run(x, y, line.len(), 0);
    }

    fn run(&mut self, x: usize, y: usize, count: usize, _colour: u32) {
        if y < self.height {
            let count = count.min(self.width.saturating_sub(x));
            self.drawn = self.drawn.saturating_add(count);
        }
    }

    fn square(&self, _x: usize, _y: usize) -> Square {
        [0; SIDE * SIDE]
    }
}
