//! A bitmap's pixels: rows of numbers or colours, or runs of them.

use crate::Error;
use crate::header::{Field, Header, Packing};

/// One of a pixel's colours, brought to eight bits.
struct Level {
    mask: u32,
    down: u32,
    /// What each value is, when they are few; else the most there is.
    table: [u8; 256],
    most: u32,
}

impl Level {
    fn of(field: Field, without: u8) -> Self {
        let mask = field.0;
        let down = mask.trailing_zeros().min(31);
        let most = mask.wrapping_shr(down);
        let mut own = Self { mask, down, table: [without; 256], most };
        if most > 0 {
            for (slot, v) in own.table.iter_mut().zip(0..=most) {
                *slot = nearest(v, most);
            }
        }
        own
    }

    #[inline]
    fn read(&self, pixel: u32) -> u8 {
        let v = (pixel & self.mask).wrapping_shr(self.down);
        if self.most < 256 {
            return usize::try_from(v).ok().and_then(|v| self.table.get(v)).copied().unwrap_or(0);
        }
        nearest(v, self.most)
    }
}

/// `v` of `most` as so much of 255, to the nearest.
fn nearest(v: u32, most: u32) -> u8 {
    let sum = u64::from(v).wrapping_mul(255).wrapping_add(u64::from(most / 2));
    u8::try_from(sum.checked_div(u64::from(most)).unwrap_or(0)).unwrap_or(u8::MAX)
}

/// The colours, `each` bytes a pixel, 3 or 4, from the top down; and whether all of them were there.
pub(crate) fn read(
    header: &Header<'_>,
    data: &[u8],
    each: usize,
) -> Result<(Vec<u8>, bool), Error> {
    let long = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
    let line = long(header.size.0).saturating_mul(each);
    let len = line.saturating_mul(long(header.size.1));
    let mut samples = Vec::new();
    samples.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    samples.resize(len, 0u8);
    let mut whole = if each == 4 {
        into(header, data, samples.as_chunks_mut::<4>().0)
    } else {
        into(header, data, samples.as_chunks_mut::<3>().0)
    };
    whole &= !header.palette.is_empty() || header.bits > 8;
    Ok((samples, whole))
}

fn some<const N: usize>(pixel: [u8; 4]) -> [u8; N] {
    pixel.first_chunk::<N>().copied().unwrap_or([0; N])
}

/// Makes a row from its bytes.
type ReadRow<'r, const N: usize> = dyn FnMut(&[u8], &mut [[u8; N]]) + 'r;

fn into<const N: usize>(header: &Header<'_>, data: &[u8], out: &mut [[u8; N]]) -> bool {
    // Every number's colour; those the palette does not have are black.
    let mut palette = [some::<N>([0, 0, 0, 255]); 256];
    let entries = header.palette.chunks_exact(header.entry.max(1));
    let known = entries.len();
    for (slot, entry) in palette.iter_mut().zip(entries) {
        if let &[blue, green, red, ..] = entry {
            *slot = some([red, green, blue, 255]);
        }
    }
    let width = usize::try_from(header.size.0).unwrap_or(usize::MAX).max(1);
    if header.packing == Packing::Runs {
        return Runs { width, out, header, palette: &palette, x: 0, y: 0 }.read(data);
    }
    let line = header.line();
    let whole = data.len() >= header.stored();
    let mut rest = data;
    let mut next = || {
        let (own, after) = rest.split_at_checked(line).unwrap_or((rest, &[]));
        rest = after;
        own
    };
    let mut good = true;
    let mut rows = out.chunks_mut(width);
    let mut each_row = |read: &mut ReadRow<'_, N>| {
        while let Some(row) = if header.from_top { rows.next() } else { rows.next_back() } {
            read(next(), row);
        }
    };
    match header.bits {
        bits @ (1 | 2 | 4 | 8) => {
            let mask = u8::MAX.wrapping_shr(8u32.wrapping_sub(u32::from(bits)));
            let many = usize::from(8u8.checked_div(bits).unwrap_or(1)).max(1);
            each_row(&mut |raw, row| {
                for (slots, &byte) in row.chunks_mut(many).zip(raw) {
                    let mut down = 8u32;
                    for slot in slots {
                        down = down.wrapping_sub(u32::from(bits));
                        let number = usize::from(byte.wrapping_shr(down) & mask);
                        good &= number < known;
                        *slot = palette.get(number).copied().unwrap_or([0; N]);
                    }
                }
            });
        }
        24 => each_row(&mut |raw, row| {
            for (slot, &[blue, green, red]) in row.iter_mut().zip(raw.as_chunks::<3>().0) {
                *slot = some([red, green, blue, 255]);
            }
        }),
        bits => {
            let [red, green, blue, alpha] = header.fields;
            let (red, green, blue) = (Level::of(red, 0), Level::of(green, 0), Level::of(blue, 0));
            let alpha = Level::of(alpha, 255);
            let whole = |v: u32| some([red.read(v), green.read(v), blue.read(v), alpha.read(v)]);
            if bits == 16 {
                each_row(&mut |raw, row| {
                    for (slot, &two) in row.iter_mut().zip(raw.as_chunks::<2>().0) {
                        *slot = whole(u32::from(u16::from_le_bytes(two)));
                    }
                });
            } else {
                each_row(&mut |raw, row| {
                    for (slot, &four) in row.iter_mut().zip(raw.as_chunks::<4>().0) {
                        *slot = whole(u32::from_le_bytes(four));
                    }
                });
            }
        }
    }
    whole && good
}

/// Runs being put in their places. What they pass over is the palette's first colour.
struct Runs<'r, const N: usize> {
    width: usize,
    out: &'r mut [[u8; N]],
    header: &'r Header<'r>,
    palette: &'r [[u8; N]; 256],
    x: usize,
    /// Rows from the first that is stored.
    y: usize,
}

impl<const N: usize> Runs<'_, N> {
    /// Pixels on the row from the next place on, `count` or as many as there is room for.
    fn next(&mut self, count: usize) -> &mut [[u8; N]] {
        let height = usize::try_from(self.header.size.1).unwrap_or(usize::MAX);
        let row = if self.header.from_top {
            Some(self.y)
        } else {
            height.checked_sub(1).and_then(|last| last.checked_sub(self.y))
        };
        let from = self.x.min(self.width);
        let to = self.x.saturating_add(count).min(self.width);
        self.x = self.x.saturating_add(count);
        let Some(row) = row.filter(|&row| row < height) else { return &mut [] };
        let start = row.saturating_mul(self.width);
        self.out.get_mut(start.saturating_add(from)..start.saturating_add(to)).unwrap_or_default()
    }

    fn read(mut self, data: &[u8]) -> bool {
        let bits = self.header.bits;
        let ground = if bits <= 8 { self.palette[0] } else { some([0, 0, 0, 255]) };
        self.out.fill(ground);
        let whole = self.runs(data, bits);
        if whole.is_none() {
            // What comes after the end of the data is nothing.
            let height = usize::try_from(self.header.size.1).unwrap_or(usize::MAX);
            let done = self.y.saturating_add(1).min(height).saturating_mul(self.width);
            let missing = if self.header.from_top {
                self.out.get_mut(done..)
            } else {
                let to = self.out.len().saturating_sub(done);
                self.out.get_mut(..to)
            };
            missing.unwrap_or_default().fill([0; N]);
        }
        whole.is_some()
    }

    /// Follows the runs to their end; `None` if the data ends before.
    fn runs(&mut self, data: &[u8], bits: u8) -> Option<()> {
        let palette = self.palette;
        let of = |number: u8| palette.get(usize::from(number)).copied().unwrap_or([0; N]);
        let colour = |[blue, green, red]: [u8; 3]| some([red, green, blue, 255]);
        let height = usize::try_from(self.header.size.1).unwrap_or(usize::MAX);
        let mut rest = data;
        while self.y < height {
            let (&[count, value], after) = rest.split_first_chunk::<2>()?;
            rest = after;
            if count > 0 {
                let own = usize::from(count);
                match bits {
                    4 => {
                        let pair = [of(value.wrapping_shr(4)), of(value & 15)];
                        for (slot, pixel) in self.next(own).iter_mut().zip(pair.iter().cycle()) {
                            *slot = *pixel;
                        }
                    }
                    8 => self.next(own).fill(of(value)),
                    _ => {
                        let (&[green, red], after) = rest.split_first_chunk::<2>()?;
                        rest = after;
                        self.next(own).fill(some([red, green, value, 255]));
                    }
                }
                continue;
            }
            match value {
                0 => (self.x, self.y) = (0, self.y.saturating_add(1)),
                1 => return Some(()),
                2 => {
                    let (&[right, up], after) = rest.split_first_chunk::<2>()?;
                    rest = after;
                    self.x = self.x.saturating_add(usize::from(right));
                    self.y = self.y.saturating_add(usize::from(up));
                }
                // So many pixels by themselves, in a whole number of twos.
                _ => {
                    let own = usize::from(value);
                    let len = own.wrapping_mul(usize::from(bits)).div_ceil(8);
                    let (raw, after) = match rest.split_at_checked(len) {
                        Some((raw, after)) => (raw, after.get(len & 1..).unwrap_or_default()),
                        None => (rest, &[][..]),
                    };
                    let slots = self.next(own).iter_mut();
                    match bits {
                        4 => {
                            let numbers = raw.iter().flat_map(|&v| [v.wrapping_shr(4), v & 15]);
                            slots.zip(numbers).for_each(|(slot, v)| *slot = of(v));
                        }
                        8 => slots.zip(raw).for_each(|(slot, &v)| *slot = of(v)),
                        _ => slots.zip(raw.as_chunks().0).for_each(|(slot, &v)| *slot = colour(v)),
                    }
                    if raw.len() < len {
                        return None;
                    }
                    rest = after;
                }
            }
        }
        Some(())
    }
}

/// Makes the pixels of an icon clear that its mask says are, a bit each, and all others opaque. What of a mask
/// is not there makes nothing clear.
pub(crate) fn mask(header: &Header<'_>, mask: &[u8], out: &mut [[u8; 4]]) {
    for pixel in &mut *out {
        pixel[3] = 255;
    }
    let width = usize::try_from(header.size.0).unwrap_or(usize::MAX).max(1);
    let line = width.div_ceil(32).saturating_mul(4);
    let mut rest = mask;
    let mut rows = out.chunks_mut(width);
    while let Some(row) = if header.from_top { rows.next() } else { rows.next_back() } {
        let (own, after) = rest.split_at_checked(line).unwrap_or((rest, &[]));
        rest = after;
        for (slots, &byte) in row.chunks_mut(8).zip(own) {
            for (slot, bit) in slots.iter_mut().zip([128u8, 64, 32, 16, 8, 4, 2, 1]) {
                if byte & bit != 0 {
                    slot[3] = 0;
                }
            }
        }
    }
}
