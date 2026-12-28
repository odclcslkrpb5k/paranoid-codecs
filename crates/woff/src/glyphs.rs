//! Outlines, their places and their metrics, put together again (WOFF2, §5.1 to §5.4).

use crate::sfnt::Sfnt;
use crate::{Bytes, Error, Meter, append};

/// Work for an outline, and for each of its points.
const GLYPH_WORK: u64 = 60;
const POINT_WORK: u64 = 16;

// What a flag of an outline's point says (OpenType, `glyf`).
const ON_CURVE: u8 = 1;
/// The step across, and down, has one byte.
const SHORT_X: u8 = 2;
const SHORT_Y: u8 = 4;
/// So many more points have this flag as the next byte says.
const REPEATS: u8 = 8;
/// A short step is a positive one; and of others, that there is none.
const SAME_X: u8 = 16;
const SAME_Y: u8 = 32;
/// Contours lie on each other: said at the first point.
const OVERLAPS: u8 = 64;

// What a part of an outline that is made of others says.
const WORDS: u16 = 1;
const SCALE: u16 = 8;
const MORE: u16 = 32;
const TWO_SCALES: u16 = 64;
const MATRIX: u16 = 128;
const INSTRUCTIONS: u16 = 256;

/// Where each outline begins, and the last one ends.
pub(crate) struct Loca {
    places: Vec<u32>,
    /// Whether they had four bytes each in the font that this was made of.
    was_long: bool,
}

impl Loca {
    /// How many bytes they had.
    pub(crate) fn plain(&self) -> usize {
        self.places.len().saturating_mul(if self.was_long { 4 } else { 2 })
    }

    /// Writes them, and says whether with four bytes each: so too if they had two, but the outlines came out larger.
    pub(crate) fn write(&self, font: &mut Sfnt, meter: &mut Meter<'_>) -> Result<bool, Error> {
        let halves = self.places.last().map_or(0, |end| end / 2);
        let is_long = self.was_long || u16::try_from(halves).is_err();
        meter.bytes(self.places.len().saturating_mul(4))?;
        for place in &self.places {
            if is_long {
                font.write(&place.to_be_bytes())?;
            } else {
                // (The last is the largest, and it was looked at.)
                font.write(&u16::try_from(place / 2).unwrap_or(u16::MAX).to_be_bytes())?;
            }
        }
        Ok(is_long)
    }
}

/// The parts that all outlines are spread over, each read from its front.
struct Streams<'a> {
    contours: Bytes<'a>,
    counts: Bytes<'a>,
    flags: Bytes<'a>,
    points: Bytes<'a>,
    composites: Bytes<'a>,
    boxes: Bytes<'a>,
    instructions: Bytes<'a>,
}

impl Bytes<'_> {
    /// A number that has one byte if it is below 253 (`255UInt16`).
    fn short(&mut self) -> Result<u16, Error> {
        Ok(match self.u8()? {
            253 => self.u16()?,
            254 => u16::from(self.u8()?).saturating_add(506),
            255 => u16::from(self.u8()?).saturating_add(253),
            small => small.into(),
        })
    }
}

/// One bit for each outline, the highest first.
fn has_bit(bits: &[u8], at: u16) -> bool {
    let byte = bits.get(usize::from(at / 8)).copied().unwrap_or(0);
    byte & 0x80u8.wrapping_shr(u32::from(at % 8)) != 0
}

/// Writes the outlines, and says where each is.
pub(crate) fn outlines(
    mut data: Bytes<'_>,
    font: &mut Sfnt,
    meter: &mut Meter<'_>,
) -> Result<Loca, Error> {
    data.take(2)?;
    let options = data.u16()?;
    let count = data.u16()?;
    let was_long = match data.u16()? {
        0 => false,
        1 => true,
        _ => return Err(Error::Wrong("places of outlines have two bytes or four")),
    };
    let mut lengths = [0usize; 7];
    for length in &mut lengths {
        *length = data.length()?;
    }
    let mut part = |length: usize| data.take(length).map(Bytes);
    let [contours, counts, flags, points, composites, boxes, instructions] = lengths;
    let mut streams = Streams {
        contours: part(contours)?,
        counts: part(counts)?,
        flags: part(flags)?,
        points: part(points)?,
        composites: part(composites)?,
        boxes: part(boxes)?,
        instructions: part(instructions)?,
    };
    let has_box = streams.boxes.take(usize::from(count).div_ceil(32).saturating_mul(4))?;
    let overlaps: &[u8] =
        if options & 1 == 1 { data.take(usize::from(count).div_ceil(8))? } else { &[] };
    let mut places = Vec::new();
    places
        .try_reserve_exact(usize::from(count).saturating_add(1))
        .map_err(|_e| Error::OutOfMemory)?;
    let mut outline = Outline::default();
    let place = |font: &Sfnt| u32::try_from(font.length()).map_err(|_e| Error::TooLarge);
    for at in 0..count {
        meter.spend(GLYPH_WORK)?;
        places.push(place(font)?);
        let contours = streams.contours.u16()?;
        let given = if has_bit(has_box, at) { Some(streams.boxes.array::<8>()?) } else { None };
        match (contours, given) {
            (0, None) => continue,
            (0, Some(_)) => return Err(Error::Wrong("nothing has no box around it")),
            (u16::MAX, Some(given)) => composite(&mut streams, given, font, meter)?,
            (u16::MAX, None) => {
                return Err(Error::Wrong("an outline made of others lacks its box"));
            }
            (contours, given) => {
                if contours > i16::MAX.unsigned_abs() {
                    return Err(Error::Wrong("an outline has less than no contours"));
                }
                outline.read(&mut streams, contours, has_bit(overlaps, at), meter)?;
                outline.write(contours, given, &mut streams, font, meter)?;
            }
        }
        if !font.length().is_multiple_of(2) {
            font.write(&[0])?;
        }
    }
    places.push(place(font)?);
    Ok(Loca { places, was_long })
}

/// Writes instructions, whose number stands among the points.
fn instructions(
    streams: &mut Streams<'_>,
    font: &mut Sfnt,
    meter: &mut Meter<'_>,
) -> Result<(), Error> {
    let count = streams.points.short()?;
    let bytes = streams.instructions.take(count.into())?;
    meter.bytes(bytes.len())?;
    font.write(&count.to_be_bytes())?;
    font.write(bytes)
}

/// An outline that is made of others stands as it was.
fn composite(
    streams: &mut Streams<'_>,
    given: [u8; 8],
    font: &mut Sfnt,
    meter: &mut Meter<'_>,
) -> Result<(), Error> {
    font.write(&u16::MAX.to_be_bytes())?;
    font.write(&given)?;
    let mut has_instructions = false;
    loop {
        meter.spend(POINT_WORK)?;
        let flags = streams.composites.u16()?;
        let place = if flags & WORDS == 0 { 2 } else { 4 };
        let scale = match flags & (SCALE | TWO_SCALES | MATRIX) {
            0 => 0usize,
            SCALE => 2,
            TWO_SCALES => 4,
            MATRIX => 8,
            _ => return Err(Error::Wrong("an outline is scaled in two ways")),
        };
        font.write(&flags.to_be_bytes())?;
        // Which outline it is has two bytes.
        font.write(streams.composites.take(scale.saturating_add(place).saturating_add(2))?)?;
        has_instructions |= flags & INSTRUCTIONS != 0;
        if flags & MORE == 0 {
            break;
        }
    }
    if has_instructions { instructions(streams, font, meter) } else { Ok(()) }
}

/// An outline of points, as a font has it: kept from one to the next, for its room.
#[derive(Default)]
struct Outline {
    /// The last point of each contour, two bytes each.
    ends: Vec<u8>,
    flags: Vec<u8>,
    across: Vec<u8>,
    down: Vec<u8>,
    /// From the left and lowest to the right and highest.
    bounds: [i16; 4],
}

impl Outline {
    fn read(
        &mut self,
        streams: &mut Streams<'_>,
        contours: u16,
        overlaps: bool,
        meter: &mut Meter<'_>,
    ) -> Result<(), Error> {
        for list in [&mut self.ends, &mut self.flags, &mut self.across, &mut self.down] {
            list.clear();
        }
        let mut points = 0u16;
        for _ in 0..contours {
            meter.spend(POINT_WORK)?;
            let count = streams.counts.short()?;
            points =
                points.checked_add(count).ok_or(Error::Wrong("an outline has too many points"))?;
            // (An empty contour at the very beginning would end before the first point.)
            let end =
                points.checked_sub(1).ok_or(Error::Wrong("an outline has an empty contour"))?;
            append(&mut self.ends, &end.to_be_bytes())?;
        }
        meter.spend(u64::from(points).saturating_mul(POINT_WORK))?;
        let (mut x, mut y) = (0i16, 0i16);
        let mut bounds = [i16::MAX, i16::MAX, i16::MIN, i16::MIN];
        // The flag that was written last, and how many points more have it.
        let mut last = None;
        for i in 0..points {
            let flag = streams.flags.u8()?;
            let (dx, dy) = step(flag, &mut streams.points)?;
            let far = Error::Wrong("a point is too far away");
            x = i16::try_from(dx).ok().and_then(|dx| x.checked_add(dx)).ok_or(far)?;
            y = i16::try_from(dy).ok().and_then(|dy| y.checked_add(dy)).ok_or(far)?;
            let [left, low, right, high] = bounds;
            bounds = [left.min(x), low.min(y), right.max(x), high.max(y)];
            // The highest bit is for points that are not on the curve.
            let mut seen = if flag & 0x80 == 0 { ON_CURVE } else { 0 };
            if i == 0 && overlaps {
                seen |= OVERLAPS;
            }
            seen |= coordinate(dx, SHORT_X, SAME_X, &mut self.across)?;
            seen |= coordinate(dy, SHORT_Y, SAME_Y, &mut self.down)?;
            last = self.flag(seen, last)?;
        }
        self.bounds = bounds;
        Ok(())
    }

    /// Writes a flag, or that the last one counts for one point more.
    fn flag(&mut self, flag: u8, last: Option<(u8, u8)>) -> Result<Option<(u8, u8)>, Error> {
        if let Some((same, count)) = last
            && same == flag
            && let Some(more) = count.checked_add(1)
        {
            if count == 0 {
                if let Some(written) = self.flags.last_mut() {
                    *written |= REPEATS;
                }
                append(&mut self.flags, &[more])?;
            } else if let Some(written) = self.flags.last_mut() {
                *written = more;
            }
            return Ok(Some((flag, more)));
        }
        append(&mut self.flags, &[flag])?;
        Ok(Some((flag, 0)))
    }

    fn write(
        &self,
        contours: u16,
        given: Option<[u8; 8]>,
        streams: &mut Streams<'_>,
        font: &mut Sfnt,
        meter: &mut Meter<'_>,
    ) -> Result<(), Error> {
        font.write(&contours.to_be_bytes())?;
        match given {
            Some(given) => font.write(&given)?,
            None => {
                for bound in self.bounds {
                    font.write(&bound.to_be_bytes())?;
                }
            }
        }
        font.write(&self.ends)?;
        instructions(streams, font, meter)?;
        font.write(&self.flags)?;
        font.write(&self.across)?;
        font.write(&self.down)
    }
}

/// How far a point is from the one before it (§5.2): seven bits of its flag say what the bytes are.
fn step(flag: u8, points: &mut Bytes<'_>) -> Result<(i32, i32), Error> {
    let flag = flag & 0x7F;
    // The bits above three: with a byte below them a number from 0 to 1,279.
    let high = |flag: u8| (flag & 0b1110).wrapping_shr(1);
    let number = |high: u8, low: u8| i32::from(u16::from_be_bytes([high, low]));
    let (x, y) = match flag {
        0..10 => (0, number(high(flag), points.u8()?)),
        10..20 => (number(high(flag.wrapping_sub(10)), points.u8()?), 0),
        20..84 => {
            let (group, byte) = (flag.wrapping_sub(20), points.u8()?);
            let x = (group & 0x30) | byte.wrapping_shr(4);
            let y = (group & 0x0C).wrapping_shl(2) | (byte & 0x0F);
            (number(0, x).saturating_add(1), number(0, y).saturating_add(1))
        }
        84..120 => {
            let (group, [x, y]) = (flag.wrapping_sub(84), points.array()?);
            (number(group / 12, x).saturating_add(1), number(group % 12 / 4, y).saturating_add(1))
        }
        120..124 => {
            let [x, both, y] = points.array()?;
            let low = x.wrapping_shl(4) | both.wrapping_shr(4);
            (number(x.wrapping_shr(4), low), number(both & 0x0F, y))
        }
        _ => {
            let [x, x_low, y, y_low] = points.array()?;
            (number(x, x_low), number(y, y_low))
        }
    };
    let signed = |bit: u8, v: i32| if flag & bit == 0 { v.wrapping_neg() } else { v };
    // The lowest bit says which way it goes across, and the next one down; where it goes only down, the lowest.
    Ok(if flag < 10 { (0, signed(1, y)) } else { (signed(1, x), signed(2, y)) })
}

/// Writes a step as short as it can be, and says what the point's flag has of it.
fn coordinate(step: i32, short: u8, same: u8, out: &mut Vec<u8>) -> Result<u8, Error> {
    if step == 0 {
        return Ok(same);
    }
    if let Ok(byte) = u8::try_from(step.unsigned_abs()) {
        append(out, &[byte])?;
        return Ok(if step > 0 { short | same } else { short });
    }
    // (It is known to fit in two bytes.)
    append(out, &i16::try_from(step).unwrap_or(0).to_be_bytes())?;
    Ok(0)
}

/// Writes how wide letters are, and where each begins, which may be left out where its outline says it (§5.4). All other
/// tables are there. `is_long` says how the places of outlines are written, if they are ours.
pub(crate) fn metrics(
    mut data: Bytes<'_>,
    is_long: Option<bool>,
    font: &mut Sfnt,
    meter: &mut Meter<'_>,
) -> Result<(), Error> {
    /// Where `hhea` says for how many letters there is a width (`numberOfHMetrics`), and `head` how places are written.
    const WIDTHS: usize = 34;
    const FORMAT: usize = 50;
    let flags = data.u8()?;
    if !(1..4).contains(&flags) {
        return Err(Error::Wrong("metrics are changed in a way nobody knows"));
    }
    let (first_missing, rest_missing) = (flags & 1 != 0, flags & 2 != 0);
    let number = |tag: &[u8; 4], at: usize| {
        let table = font.table(*tag).and_then(|table| table.get(at..));
        Bytes(table.unwrap_or_default()).u16()
    };
    let widths = usize::from(number(b"hhea", WIDTHS)?);
    let is_long = match is_long {
        Some(is_long) => is_long,
        None => number(b"head", FORMAT)? != 0,
    };
    let (glyf, loca) = (font.table(*b"glyf"), font.table(*b"loca"));
    let (Some(glyf), Some(loca)) = (glyf, loca) else {
        return Err(Error::Wrong("metrics are left out, and there are no outlines"));
    };
    let count = if is_long { loca.len() / 4 } else { loca.len() / 2 };
    let count = count.saturating_sub(1);
    let rest =
        count.checked_sub(widths).ok_or(Error::Wrong("there are more widths than letters"))?;
    if widths == 0 {
        return Err(Error::Wrong("no letter has a width"));
    }
    meter.spend(u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(POINT_WORK))?;
    let place = |i: usize| {
        if is_long {
            let (places, _) = loca.as_chunks::<4>();
            places.get(i).map(|place| crate::size(u32::from_be_bytes(*place)))
        } else {
            let (places, _) = loca.as_chunks::<2>();
            places.get(i).map(|place| usize::from(u16::from_be_bytes(*place)).saturating_mul(2))
        }
    };
    // Where an outline begins on the left; nothing begins at 0.
    let left = |i: usize| {
        let (from, to) = (place(i)?, place(i.checked_add(1)?)?);
        glyf.get(from..to)?.get(2..4)?.first_chunk::<2>().copied()
    };
    let mut advances = Bytes(data.take(widths.saturating_mul(2))?);
    let mut firsts = Bytes(if first_missing { &[] } else { data.take(widths.saturating_mul(2))? });
    let mut rests = Bytes(if rest_missing { &[] } else { data.take(rest.saturating_mul(2))? });
    let mut out = Vec::new();
    for i in 0..count {
        let given = if i < widths {
            append(&mut out, &advances.array::<2>()?)?;
            if first_missing { None } else { Some(firsts.array()?) }
        } else if rest_missing {
            None
        } else {
            Some(rests.array()?)
        };
        append(&mut out, &given.or_else(|| left(i)).unwrap_or_default())?;
    }
    font.write(&out)
}
