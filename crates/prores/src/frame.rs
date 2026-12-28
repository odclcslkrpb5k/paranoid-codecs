//! The slices of a frame, and where each goes (§5.2, §6.2).

use crate::header::Header;
use crate::slice::{Goal, slice};
use crate::{Error, Plane, many, parallel};
use std::sync::atomic::{AtomicBool, Ordering};

/// How high and wide a macroblock is.
const SIDE: usize = 16;

/// One of a frame's two fields, or all of it.
#[derive(Clone, Copy, Debug)]
struct Field<'a> {
    /// The first of its lines, and how far it is to the next.
    first: usize,
    skip: usize,
    /// How many it has.
    high: usize,
    /// How many bytes each slice has, and then all slices.
    sizes: &'a [u8],
    slices: &'a [u8],
}

/// Slices of a row, from the left: the largest first, and what is left over in ever smaller ones.
fn widths(across: usize, largest: usize) -> impl Iterator<Item = usize> + Clone {
    let mut left = across;
    let mut size = largest;
    std::iter::from_fn(move || {
        while size > left {
            size = size.wrapping_shr(1);
        }
        left = left.wrapping_sub(size);
        (size > 0).then_some(size)
    })
}

impl<'a> Field<'a> {
    /// Reads its header: with that, how wide slices are, and all that comes after it.
    fn read(
        data: &'a [u8],
        (first, skip, high): (usize, usize, usize),
        across: usize,
    ) -> Result<(Self, usize, &'a [u8]), Error> {
        let &[long, s0, s1, s2, s3, _, _, sizes, ..] = data else { return Err(Error::Truncated) };
        let size = usize::try_from(u32::from_be_bytes([s0, s1, s2, s3])).unwrap_or(usize::MAX);
        let (own, rest) = data.split_at_checked(size).unwrap_or((data, &[]));
        let largest = 1usize.wrapping_shl((sizes.wrapping_shr(4) & 3).into());
        let count = widths(across, largest).fold(0usize, |all, _| all.saturating_add(1));
        let table = count.saturating_mul(high.div_ceil(SIDE)).saturating_mul(2);
        let own = own.get(usize::from(long.wrapping_shr(3))..).ok_or(Error::Truncated)?;
        let (sizes, slices) = own.split_at_checked(table).ok_or(Error::Truncated)?;
        Ok((Self { first, skip, high, sizes, slices }, largest, rest))
    }

    /// The slices of one of its rows, each with how wide it is.
    fn row(
        &self,
        row: usize,
        widths: impl Iterator<Item = usize> + Clone,
    ) -> impl Iterator<Item = (usize, &'a [u8])> {
        let count = widths.clone().fold(0usize, |all, _| all.saturating_add(1));
        let sizes = self.sizes.as_chunks::<2>().0;
        let size = |own: &[u8; 2]| usize::from(u16::from_be_bytes(*own));
        let before = row.saturating_mul(count);
        let mut at =
            sizes.iter().take(before).fold(0usize, |all, own| all.saturating_add(size(own)));
        let slices = self.slices;
        widths.zip(sizes.iter().skip(before)).map(move |(wide, own)| {
            let start = at;
            at = at.saturating_add(size(own));
            (wide, slices.get(start..at).unwrap_or_default())
        })
    }
}

/// Some rows of a frame that one thread makes: their lines of each plane.
#[derive(Debug)]
struct Band<'a> {
    first: usize,
    rows: usize,
    planes: [&'a mut [u16]; 3],
    alpha: Option<&'a mut [u16]>,
    is_done: bool,
    is_whole: bool,
}

/// What a frame is made of.
#[derive(Debug)]
pub(crate) struct Made {
    pub(crate) planes: [Plane; 3],
    pub(crate) alpha: Option<Plane>,
    pub(crate) is_whole: bool,
}

/// A frame of what comes after its header.
pub(crate) fn make(
    header: &Header,
    data: &[u8],
    threads: usize,
    stop: &AtomicBool,
) -> Result<Made, Error> {
    let (width, height) = (usize::from(header.size.0), usize::from(header.size.1));
    let across = width.div_ceil(SIDE);
    let mut fields = [None; 2];
    let largest;
    let mut is_whole = true;
    if let Some(top_first) = header.fields {
        let upper = (0, 2, height.div_ceil(2));
        let lower = (1, 2, height.wrapping_div(2));
        let order = if top_first { [upper, lower] } else { [lower, upper] };
        let [first, second] = order;
        let (own, wide, rest) = Field::read(data, first, across)?;
        // (Each says it for itself. If the second is not there, the first is shown.)
        let other = Field::read(rest, second, across).ok();
        largest = [wide, other.map_or(wide, |own| own.1)];
        is_whole = other.is_some();
        fields = [Some(own), other.map(|own| own.0)];
    } else {
        let (own, wide, _) = Field::read(data, (0, 1, height), across)?;
        fields[0] = Some(own);
        largest = [wide; 2];
    }
    let plane = |width: usize| {
        let grey = 1u16.wrapping_shl(header.depth().wrapping_sub(1));
        Ok(Plane { width, height, samples: many(width.saturating_mul(height), grey)? })
    };
    let colour = if header.is_full { width } else { width.div_ceil(2) };
    let mut planes = [plane(width)?, plane(colour)?, plane(colour)?];
    let mut alpha = if header.alpha > 0 { Some(plane(width)?) } else { None };
    // Of a row of macroblocks, or of one in each field.
    let lines = if header.fields.is_some() { 2 * SIDE } else { SIDE };
    let rows = height.div_ceil(lines);
    let each = rows.div_ceil(threads.max(1)).max(1);
    let mut bands = Vec::new();
    bands.try_reserve_exact(rows.div_ceil(each)).map_err(|_e| Error::OutOfMemory)?;
    {
        let part = |plane: &Plane| plane.width.saturating_mul(lines).saturating_mul(each).max(1);
        let [light, blue, red] = &mut planes;
        let sizes = [part(light), part(blue)];
        let [size, colour_size] = sizes;
        let mut alphas = alpha.as_mut().map(|own| own.samples.chunks_mut(size));
        let light = light.samples.chunks_mut(size);
        let colours = blue.samples.chunks_mut(colour_size).zip(red.samples.chunks_mut(colour_size));
        for ((light, (blue, red)), number) in light.zip(colours).zip(0..usize::MAX) {
            bands.push(Band {
                first: number.saturating_mul(each),
                rows: each,
                planes: [light, blue, red],
                alpha: alphas.as_mut().and_then(Iterator::next),
                is_done: false,
                is_whole: true,
            });
        }
    }
    let one = |band: &mut Band<'_>| {
        for row in 0..band.rows {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            for (field, largest) in fields.iter().zip(largest) {
                if let Some(field) = field {
                    let widths = widths(across, largest);
                    read(header, field, (row, widths), band);
                }
            }
        }
        band.is_done = true;
    };
    parallel::run(&mut bands, one);
    // (Where there was no thread for it.)
    for band in bands.iter_mut().filter(|own| !own.is_done) {
        one(band);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    is_whole &= bands.iter().all(|own| own.is_whole);
    drop(bands);
    Ok(Made { planes, alpha, is_whole })
}

/// One row of slices of a field.
fn read(
    header: &Header,
    field: &Field<'_>,
    (row, widths): (usize, impl Iterator<Item = usize> + Clone),
    band: &mut Band<'_>,
) {
    let of_all = band.first.saturating_add(row);
    let above = of_all.saturating_mul(SIDE);
    let Some(high) = field.high.checked_sub(above).filter(|own| *own > 0) else { return };
    let high = high.min(SIDE);
    let width = usize::from(header.size.0);
    let colour = if header.is_full { width } else { width.div_ceil(2) };
    let top = row.saturating_mul(SIDE).saturating_mul(field.skip).saturating_add(field.first);
    let mut left = 0usize;
    for (macroblocks, data) in field.row(of_all, widths) {
        let goal = |samples: &mut [u16], width: usize, side: usize| {
            let x = left.saturating_mul(side);
            let start = top.saturating_mul(width).saturating_add(x);
            (start.min(samples.len()), width.saturating_sub(x))
        };
        let step = field.skip;
        let side = if header.is_full { SIDE } else { SIDE / 2 };
        let [light, blue, red] = &mut band.planes;
        let place = |samples: &'_ mut [u16], width: usize, side: usize| goal(samples, width, side);
        let (at, wide) = place(light, width, SIDE);
        let (colour_at, colour_wide) = place(blue, colour, side);
        let mut goals = [
            Goal {
                samples: light.get_mut(at..).unwrap_or_default(),
                step: width.saturating_mul(step),
                wide,
                high,
            },
            Goal {
                samples: blue.get_mut(colour_at..).unwrap_or_default(),
                step: colour.saturating_mul(step),
                wide: colour_wide,
                high,
            },
            Goal {
                samples: red.get_mut(colour_at..).unwrap_or_default(),
                step: colour.saturating_mul(step),
                wide: colour_wide,
                high,
            },
        ];
        let mut alpha = band.alpha.as_mut().map(|own| Goal {
            samples: own.get_mut(at..).unwrap_or_default(),
            step: width.saturating_mul(step),
            wide,
            high,
        });
        band.is_whole &= slice(header, data, macroblocks, &mut goals, alpha.as_mut());
        left = left.saturating_add(macroblocks);
    }
}
