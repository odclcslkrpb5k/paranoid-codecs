//! A whole picture, in the smallest form that has all of it.

use crate::{Effort, Error, Facts, Form, Pixels, Samples, Writer, reserve};

/// A picture, whose samples are row by row, those of a pixel together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    /// Samples of a pixel: 1 is grey, 2 is grey and how opaque it is, 3 is red, green and blue, and 4 is these and how opaque it is.
    pub channels: u8,
    /// Of 8 bits or of 16, all of which count.
    pub samples: Samples<'a>,
}

/// Colours that a palette can have.
const COLOURS: usize = 256;
/// Places where they are looked for, and how many bits tell one: four times as many, so that few are in the way of others.
const PLACES: usize = 1024;
const PLACES_BITS: u32 = 10;

/// The colours of a picture, as long as they are few, each as one number. Found by where they are put: 0 is a free place, and others one more than the
/// colour's number.
struct Colours {
    all: [u32; COLOURS],
    count: usize,
    places: [u16; PLACES],
}

impl Colours {
    /// The number of a colour, which it is given if it has none. `None` if there are too many.
    #[inline]
    fn number(&mut self, own: u32) -> Option<u16> {
        // (An odd number, about 2^32 divided by the golden ratio, which spreads them.)
        let from = own.wrapping_mul(0x9E37_79B1).wrapping_shr(32u32.wrapping_sub(PLACES_BITS));
        let mut at = usize::try_from(from).ok()?;
        loop {
            let place = self.places.get_mut(at)?;
            if let Some(number) = place.checked_sub(1) {
                if self.all.get(usize::from(number)) == Some(&own) {
                    return Some(number);
                }
                at = at.wrapping_add(1) % PLACES;
            } else {
                let number = u16::try_from(self.count).ok()?;
                *self.all.get_mut(self.count)? = own;
                self.count = self.count.checked_add(1)?;
                *place = number.checked_add(1)?;
                return Some(number);
            }
        }
    }
}

/// A pixel as one number: red, green, blue and how opaque it is, from the lowest byte on.
#[inline]
fn pixel(own: &[u8]) -> u32 {
    u32::from_le_bytes(match *own {
        [grey] => [grey, grey, grey, 255],
        [grey, clear] => [grey, grey, grey, clear],
        [r, g, b] => [r, g, b, 255],
        [r, g, b, clear] => [r, g, b, clear],
        _ => [0; 4],
    })
}

/// What can be left out without loss.
struct Less {
    /// The colours, if a palette can have them.
    colours: Option<Colours>,
    is_grey: bool,
    is_opaque: bool,
}

impl Less {
    fn of<T: Copy + PartialEq>(samples: &[T], channels: usize, full: T) -> Self {
        let step = channels.max(1);
        let is_grey = match channels {
            3 | 4 => samples
                .chunks_exact(step)
                .all(|own| own.first() == own.get(1) && own.get(1) == own.get(2)),
            _ => true,
        };
        let is_opaque = match channels {
            2 | 4 => samples.chunks_exact(step).all(|own| own.last() == Some(&full)),
            _ => true,
        };
        Self { colours: None, is_grey, is_opaque }
    }
}

/// Makes a PNG of a picture. What is the same with fewer bits or samples is written with these: 16 bits that say no more than 8, opacity of pixels that
/// are all opaque, colours that are all grey, and up to 256 different ones as a palette.
///
/// # Errors
///
/// If there are not as many samples as it says, or there is no such PNG, or no memory.
pub fn encode(own: &Picture<'_>, facts: &Facts<'_>, effort: Effort) -> Result<Vec<u8>, Error> {
    let channels = usize::from(own.channels);
    let count = u64::from(own.width).checked_mul(own.height.into()).ok_or(Error::BadSize)?;
    let count = count.checked_mul(own.channels.into()).and_then(|own| usize::try_from(own).ok());
    let is_right = |own: usize| (1..=4).contains(&channels) && Some(own) == count && own > 0;
    match own.samples {
        Samples::Eight(all) if is_right(all.len()) => eight(own, all, facts, effort),
        Samples::Sixteen(all) if is_right(all.len()) => {
            if all.iter().all(|own| own.to_be_bytes()[0] == own.to_be_bytes()[1]) {
                let mut less = Vec::new();
                reserve(&mut less, all.len())?;
                less.extend(all.iter().map(|own| own.to_be_bytes()[0]));
                return eight(own, &less, facts, effort);
            }
            let less = Less::of(all, channels, u16::MAX);
            let (form, kept) = plain(own, &less, facts, 16);
            rows(&form, facts, effort, all, channels, kept, |own| Samples::Sixteen(own))
        }
        Samples::Eight(_) | Samples::Sixteen(_) => Err(Error::BadSamples),
    }
}

/// The form without a palette, and which samples of each pixel it has.
fn plain(
    own: &Picture<'_>,
    less: &Less,
    facts: &Facts<'_>,
    depth: u8,
) -> (Form<'static>, &'static [usize]) {
    // (A profile is for colours or for grey, and no reader takes it for the other.)
    let is_grey = own.channels < 3 || (less.is_grey && facts.icc.is_none());
    let (pixels, kept): (_, &[usize]) = match (is_grey, less.is_opaque, own.channels) {
        (true, true, _) => (Pixels::Grey, &[0]),
        (true, false, 2) => (Pixels::GreyAlpha, &[0, 1]),
        (true, false, _) => (Pixels::GreyAlpha, &[0, 3]),
        (false, true, _) => (Pixels::Rgb, &[0, 1, 2]),
        (false, false, _) => (Pixels::Rgba, &[0, 1, 2, 3]),
    };
    (Form { width: own.width, height: own.height, pixels, depth }, kept)
}

/// Writes all rows of a form, each pixel with the samples that it keeps.
fn rows<T: Copy + Default>(
    form: &Form<'_>,
    facts: &Facts<'_>,
    effort: Effort,
    all: &[T],
    channels: usize,
    kept: &[usize],
    samples: fn(&[T]) -> Samples<'_>,
) -> Result<Vec<u8>, Error> {
    let mut to = Vec::new();
    let mut writer = Writer::new(form, facts, effort, &mut to)?;
    let width = all.len().checked_div(usize::try_from(form.height).unwrap_or(0)).unwrap_or(0);
    let mut row = Vec::new();
    if kept.len() != channels {
        reserve(&mut row, width)?;
    }
    for own in all.chunks_exact(width.max(1)) {
        if kept.len() == channels {
            writer.row(samples(own), &mut to)?;
            continue;
        }
        row.clear();
        for own in own.chunks_exact(channels.max(1)) {
            row.extend(kept.iter().map(|at| own.get(*at).copied().unwrap_or_default()));
        }
        writer.row(samples(&row), &mut to)?;
    }
    writer.finish(&mut to)?;
    Ok(to)
}

/// One of 8 bits.
fn eight(
    own: &Picture<'_>,
    all: &[u8],
    facts: &Facts<'_>,
    effort: Effort,
) -> Result<Vec<u8>, Error> {
    let channels = usize::from(own.channels);
    let mut less = Less::of(all, channels, 255);
    let mut numbers = Vec::new();
    // (Grey with a profile for it cannot have a palette, which is of colours.)
    if own.channels > 2 || facts.icc.is_none() {
        let mut colours = Colours { all: [0; COLOURS], count: 0, places: [0; PLACES] };
        reserve(&mut numbers, all.len().checked_div(channels).unwrap_or(0))?;
        for own in all.chunks_exact(channels.max(1)) {
            let Some(number) = colours.number(pixel(own)) else { break };
            numbers.push(u8::try_from(number).unwrap_or(0));
        }
        if numbers.len().checked_mul(channels) == Some(all.len()) {
            less.colours = Some(colours);
        }
    }
    let (form, kept) = plain(own, &less, facts, 8);
    let few = less.colours.filter(|own| {
        // (Of grey that is opaque a palette is only smaller if its numbers are.)
        form.pixels != Pixels::Grey || own.count <= 16
    });
    let Some(colours) = few else {
        return rows(&form, facts, effort, all, channels, kept, |own| Samples::Eight(own));
    };
    let mut palette = [[0u8; 4]; COLOURS];
    palette.iter_mut().zip(colours.all).for_each(|(to, own)| *to = own.to_le_bytes());
    let used = palette.get(..colours.count).unwrap_or_default();
    let depth = match colours.count {
        ..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    };
    let form = Form { pixels: Pixels::Palette(used), depth, ..form };
    rows(&form, facts, effort, &numbers, 1, &[0], |own| Samples::Eight(own))
}
