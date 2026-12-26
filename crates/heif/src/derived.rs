//! Pictures made of other pictures (ISO/IEC 23008-12, 6.6.2.1 and 6.6.2.2): one as it is (`iden`), to be cut and turned
//! again, or some laid over each other (`iovl`).
//!
//! What they are made of is given its colours first, and cut and turned: so it does not matter that the planes of
//! colours may have fewer samples, nor whether two of them are stored in the same way.

use crate::boxes::Bytes;
use crate::colour::BITS;
use crate::file::{File, IDEN, IOVL};
use crate::make::Made;
use crate::{
    Codec, Colours, Error, Format, Found, Info, Layer, Meter, Missing, PIXEL_WORK, PUT_WORK,
    Picture, Put, Said, colours, many,
};

/// How many pictures may be made of each other, the frame not counted. Each may be as large as the limits allow and is
/// held while the next is made. Conformance files have two (C039), and a picture edited twice may.
pub(crate) const DEEP: u32 = 3;
const TOO_DEEP: Error = Error::Unsupported("a picture made of others, made of others in turn");
const NOTHING: Error = Error::Corrupt("a picture made of no others");
/// All of a picture is to be seen; or as much of a colour as there is.
const ALL: u16 = u16::MAX;
/// Units of work an item, besides how long is what it is looked for in: some 250 nanoseconds were measured (2026-12-26),
/// of pictures made of each other that end in nothing.
const ITEM_WORK: u64 = 256;
/// Rows that are made at once.
const BAND: usize = 64;
/// Red, green, blue, and how much is to be seen.
const EACH: usize = 4;

/// Pictures one over the other: on what, and how large all is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Over {
    /// Red, green, blue, and how much of it is to be seen.
    fill: [u16; EACH],
    size: (u32, u32),
}

/// What an `iovl` item says, and then the places of its pictures.
fn over(data: &[u8]) -> Option<(Over, impl Iterator<Item = (i32, i32)>)> {
    let mut from = Bytes(data);
    let _version = from.number(1)?;
    let long = from.small(1)? & 1 == 1;
    let mut fill = [0; EACH];
    for slot in &mut fill {
        *slot = u16::try_from(from.small(2)?).ok()?;
    }
    let bytes = if long { 4 } else { 2 };
    let size = (from.small(bytes)?, from.small(bytes)?);
    let mut far = move || {
        let v = from.small(bytes)?;
        // (Places may be before the first column or row.)
        Some(if long { v.cast_signed() } else { u16::try_from(v).ok()?.cast_signed().into() })
    };
    let places = std::iter::from_fn(move || far().zip(far()));
    (size.0 > 0 && size.1 > 0).then_some((Over { fill, size }, places))
}

/// Where the first sample of a picture is to be, if it is said.
type Place = Option<(i32, i32)>;

/// What is made of other pictures, as far as it is.
struct Canvas {
    wide: usize,
    high: usize,
    /// Green, blue and red, as frames without a matrix have them; or only how light it is.
    planes: Vec<Layer>,
    /// How much is to be seen, in one plane; or in none, if it is all.
    seen: Vec<Layer>,
}

/// One colour over another, of each so much as is to be seen; and how much is then to be seen of both.
fn blend(over: (u16, u16), under: (u16, u16)) -> (u16, u16) {
    let all = u64::from(ALL);
    let (much, less) = (u64::from(over.1), all.wrapping_sub(over.1.into()));
    // (In parts of `ALL` times `ALL`.)
    let (first, second) = (much.wrapping_mul(all), u64::from(under.1).wrapping_mul(less));
    let seen = first.wrapping_add(second);
    let sum = u64::from(over.0)
        .wrapping_mul(first)
        .wrapping_add(u64::from(under.0).wrapping_mul(second))
        .wrapping_add(seen / 2);
    let nearest = |v: Option<u64>| u16::try_from(v.unwrap_or(0)).unwrap_or(ALL);
    (nearest(sum.checked_div(seen)), nearest(seen.wrapping_add(all / 2).checked_div(all)))
}

/// Of a sample that has 255 with [`BITS`] after the point for all there is, one that has [`ALL`].
fn whole(v: i32) -> u16 {
    let v = i64::from(v).wrapping_mul(257).wrapping_add(1 << (BITS - 1)).wrapping_shr(BITS);
    u16::try_from(v.max(0)).unwrap_or(ALL)
}

impl Canvas {
    fn new(
        size: (u32, u32),
        colours: usize,
        fill: [u16; EACH],
        alpha: bool,
    ) -> Result<Self, Error> {
        let long = |v: u32| usize::try_from(v).map_err(|_e| Error::OutOfMemory);
        let (wide, high) = (long(size.0)?, long(size.1)?);
        let count = wide.checked_mul(high).ok_or(Error::OutOfMemory)?;
        let [red, green, blue, much] = fill;
        let plane = |v| Ok(Layer { width: wide, height: high, samples: many(count, v)? });
        let (mut planes, mut seen) = (Vec::new(), Vec::new());
        planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
        for v in [green, blue, red].into_iter().take(colours) {
            planes.push(plane(v)?);
        }
        if alpha {
            seen.try_reserve_exact(1).map_err(|_e| Error::OutOfMemory)?;
            seen.push(plane(much)?);
        }
        Ok(Self { wide, high, planes, seen })
    }

    /// Puts a picture on it, with its first sample at a place: `mix` is whether what was there shows through it.
    fn put(
        &mut self,
        own: &Found,
        (left, top): (i32, i32),
        mix: bool,
        meter: &mut Meter<'_>,
    ) -> Result<(), Error> {
        let pixels = u64::from(own.picture.width).saturating_mul(own.picture.height.into());
        meter.spend(pixels.saturating_mul(PIXEL_WORK.saturating_add(PUT_WORK)))?;
        let long = |v: u32| usize::try_from(v).unwrap_or(0);
        let (wide, high) = (long(own.picture.width), long(own.picture.height));
        let stride = wide.saturating_mul(EACH);
        let mut band = many(stride.checked_mul(BAND.min(high)).ok_or(Error::OutOfMemory)?, 0u16)?;
        // (A place that is not on it is none.)
        let place = |v: u32, far: i32, most: usize| {
            usize::try_from(i64::from(v).saturating_add(far.into())).ok().filter(|v| *v < most)
        };
        for first in (0..high).step_by(BAND) {
            own.rows(first, &mut band, EACH, |stored, alpha, out| {
                let [red, green, blue] = stored.map(whole);
                out.iter_mut()
                    .zip([red, green, blue, whole(alpha)])
                    .for_each(|(slot, v)| *slot = v);
            })?;
            for (y, row) in (first..high).zip(band.chunks_exact(stride.max(1))) {
                for (x, pixel) in (0..wide).zip(row.as_chunks::<EACH>().0) {
                    let Some((x, y)) = own.put.to(x, y) else { continue };
                    let place = place(x, left, self.wide).zip(place(y, top, self.high));
                    let Some((x, y)) = place else { continue };
                    self.pixel(y.saturating_mul(self.wide).saturating_add(x), *pixel, mix);
                }
            }
        }
        Ok(())
    }

    fn pixel(&mut self, at: usize, [red, green, blue, much]: [u16; EACH], mix: bool) {
        let seen = self.seen.first_mut().and_then(|all| all.samples.get_mut(at));
        let under = seen.as_ref().map_or(ALL, |own| **own);
        for (plane, v) in self.planes.iter_mut().zip([green, blue, red]) {
            let Some(slot) = plane.samples.get_mut(at) else { continue };
            *slot = if mix && much < ALL { blend((v, much), (*slot, under)).0 } else { v };
        }
        if let Some(slot) = seen {
            *slot = if mix { blend((0, much), (0, under)).1 } else { much };
        }
    }

    /// As frames are, with samples of 16 bits: the picture, and how much of it is to be seen.
    fn pictures(self, colours: Colours) -> (Picture, Option<(Picture, Colours)>) {
        let Self { wide, high, planes, seen } = self;
        let colours = Colours { matrix: 0, full: true, ..colours };
        let side = |v: usize| u32::try_from(v).unwrap_or(0);
        let made = |planes: Vec<Layer>| {
            let format =
                Format { depth: 16, grey: planes.len() < 3, halved: (false, false), colours };
            let (width, height) = (side(wide), side(high));
            Picture { width, height, format, planes, complete: true, more: None }
        };
        let seen = (!seen.is_empty()).then(|| (made(seen), colours));
        (made(planes), seen)
    }
}

/// Whether what is on a canvas is of the same colours as all of it. A colour to begin with is one of sRGB, and black, white and
/// what is between them are so everywhere, as long as white is.
fn is_same_fill([red, green, blue, seen]: [u16; EACH], colours: Colours, profile: bool) -> bool {
    let black = red.max(green).max(blue) == 0;
    seen == 0
        || black
        || !profile && colours.is_srgb()
        || red == green && green == blue && !colours.is_bright()
}

/// Whether an item is a picture made of others.
pub(crate) fn is_derived(kind: [u8; 4]) -> bool {
    matches!(kind, IDEN | IOVL)
}

/// What an item is made of.
enum Parts {
    One(u32),
    Over(Over, Vec<(u32, Place)>),
}

/// The pictures an item is made of, in order, and how many may be made of each other after it; `None` if it is made of no
/// other pictures.
fn parts(
    file: &File<'_>,
    id: u32,
    deep: u32,
    meter: &mut Meter<'_>,
) -> Result<Option<(Parts, u32)>, Error> {
    meter.spend(ITEM_WORK)?;
    let kind = file.kind(id, meter)?;
    if !kind.is_some_and(is_derived) {
        return Ok(None);
    }
    let deep = deep.checked_sub(1).ok_or(TOO_DEEP)?;
    let mut items = file.linked(id, *b"dimg", meter)?;
    if kind == Some(IDEN) {
        return Ok(Some((Parts::One(items.next().ok_or(NOTHING)?), deep)));
    }
    let (data, _) = file.data(id, meter)?;
    let (over, mut places) =
        over(&data).ok_or(Error::Corrupt("pictures over each other, of no size"))?;
    meter.allow(over.size.0, over.size.1)?;
    let mut all = Vec::new();
    for id in items {
        all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        all.push((id, places.next()));
    }
    Ok(Some((Parts::Over(over, all), deep)))
}

/// The profile of a picture's colours: its own, or that of the first it is made of.
pub(crate) fn profile<'a>(
    file: &File<'a>,
    mut id: u32,
    meter: &mut Meter<'_>,
) -> Result<Option<&'a [u8]>, Error> {
    for _ in 0..=DEEP {
        let own = file.said(id, meter)?.profile;
        if own.is_some() || !file.kind(id, meter)?.is_some_and(is_derived) {
            return Ok(own);
        }
        let first = file.linked(id, *b"dimg", meter)?.next();
        let Some(first) = first else { break };
        id = first;
    }
    Ok(None)
}

/// What an item says of its picture.
pub(crate) fn probe<'a, C: Codec>(
    file: &File<'a>,
    id: u32,
    deep: u32,
    meter: &mut Meter<'_>,
) -> Result<(Info, Said<'a>), Error> {
    let said = file.said(id, meter)?;
    let (size, info) = match parts(file, id, deep, meter)? {
        None => {
            let made = Made::find::<C>(file, id, meter)?;
            let alpha = made.alpha::<C>(file, id, meter)?.is_some();
            let info = made.probe::<C>(file, meter)?;
            ((info.width, info.height), Info::new(&said, info, alpha))
        }
        Some((parts, deep)) => {
            let (size, mut info) = match parts {
                Parts::One(of) => {
                    let (info, _) = probe::<C>(file, of, deep, meter)?;
                    ((info.width, info.height), info)
                }
                Parts::Over(over, all) => {
                    let first = first_of(&all, |of| probe::<C>(file, of, deep, meter))?.0;
                    (over.size, Info { grey: false, alpha: over.fill[3] < ALL, ..first })
                }
            };
            info.alpha |= file.alpha_of(id, meter)?.is_some();
            info.colours = colours_of(&said, info.colours);
            info.bright = info.colours.is_bright();
            (size, info)
        }
    };
    meter.allow(size.0, size.1)?;
    let (width, height) = Put::new(size, &said).0.size();
    Ok((Info { width, height, ..info }, said))
}

/// The first that is there.
fn first_of<T>(
    all: &[(u32, Place)],
    mut ask: impl FnMut(u32) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut last = NOTHING;
    for (id, _) in all {
        match ask(*id) {
            Err(why) if !why.is_limit() => last = why,
            own => return own,
        }
    }
    Err(last)
}

/// The colours that are said, or else those of what a picture is made of.
fn colours_of(said: &Said<'_>, of: Colours) -> Colours {
    said.colours.map_or(of, |(primaries, transfer, ..)| Colours { primaries, transfer, ..of })
}

/// The picture of an item, with what is said of it.
pub(crate) fn read<C: Codec>(
    file: &File<'_>,
    id: u32,
    deep: u32,
    meter: &mut Meter<'_>,
) -> Result<Found, Error> {
    let said = file.said(id, meter)?;
    let Some((parts, deep)) = parts(file, id, deep, meter)? else {
        let made = Made::find::<C>(file, id, meter)?;
        let (picture, missing) = made.picture::<C>(file, meter)?;
        let colours = colours(&said, picture.format);
        let mut found = Found::new(picture, colours, &said, missing);
        if let Some((made, own)) = made.alpha::<C>(file, id, meter)? {
            found.see::<C>(file, id, (&made, own), meter)?;
        }
        return Ok(found);
    };
    let profile = profile(file, id, meter)?;
    let mut missing = Missing::default();
    let (canvas, colours) = match parts {
        Parts::One(of) => {
            let own = read::<C>(file, of, deep, meter)?;
            missing.join(own.missing);
            let count = if own.picture.format.grey { 1 } else { 3 };
            let mut canvas = Canvas::new(own.put.size(), count, [0; EACH], own.alpha.is_some())?;
            canvas.put(&own, (0, 0), false, meter)?;
            (canvas, colours_of(&said, own.colours))
        }
        Parts::Over(over, all) => {
            lay::<C>(file, (over, &all), (&said, profile, deep), &mut missing, meter)?
        }
    };
    let (picture, alpha) = canvas.pictures(colours);
    let colours = picture.format.colours;
    let mut found = Found { alpha, ..Found::new(picture, colours, &said, missing) };
    found.profile = profile.is_some();
    if let Some(own) = file.alpha_of(id, meter)? {
        let made = Made::find::<C>(file, own, meter)?;
        found.see::<C>(file, id, (&made, own), meter)?;
    }
    Ok(found)
}

/// Pictures over each other, the first undermost.
fn lay<C: Codec>(
    file: &File<'_>,
    (over, all): (Over, &[(u32, Place)]),
    (said, profile, deep): (&Said<'_>, Option<&[u8]>, u32),
    missing: &mut Missing,
    meter: &mut Meter<'_>,
) -> Result<(Canvas, Colours), Error> {
    let pixels = u64::from(over.size.0).saturating_mul(over.size.1.into());
    meter.spend(pixels.saturating_mul(PUT_WORK))?;
    let mut made: Option<(Canvas, Colours)> = None;
    let mut why = NOTHING;
    for &(id, place) in all {
        let own = match read::<C>(file, id, deep, meter) {
            Ok(own) => own,
            Err(error) if error.is_limit() => return Err(error),
            Err(error) => {
                missing.unread(error);
                why = error;
                continue;
            }
        };
        missing.join(own.missing);
        let Some(place) = place else {
            missing.damage(true);
            continue;
        };
        let (canvas, colours) = match &mut made {
            Some(made) => made,
            none => {
                let colours = colours_of(said, own.colours);
                missing.leave_out(!is_same_fill(over.fill, colours, profile.is_some()));
                let canvas = Canvas::new(over.size, 3, over.fill, over.fill[3] < ALL)?;
                none.insert((canvas, colours))
            }
        };
        // (It is laid there all the same: other colours are nearer than none.)
        let same = (own.colours.primaries(), own.colours.transfer)
            == (colours.primaries(), colours.transfer);
        let of = self::profile(file, id, meter)?;
        meter.spend(crate::length(of.unwrap_or_default()))?;
        missing.leave_out(!same && profile.is_none() || of != profile);
        canvas.put(&own, place, true, meter)?;
    }
    made.ok_or(why)
}

#[cfg(test)]
mod tests {
    use super::{ALL, Colours, Over, blend, is_same_fill, over, whole};
    use crate::colour::ONE;

    #[test]
    fn places_may_be_before_the_first() {
        // Of Nokia's file C019, the second place changed.
        let short =
            b"\0\0\0\x01\0\x02\0\x03\xff\xff\x05\xa0\x03\xc0\0\0\0\x07\xfe\xc0\xff\x4c\0\x01";
        let (own, places) = over(short).unwrap();
        assert_eq!(own, Over { fill: [1, 2, 3, ALL], size: (1440, 960) });
        assert_eq!(places.collect::<Vec<_>>(), [(0, 7), (-320, -180)]);
        let long = b"\0\x01\0\0\0\0\0\0\0\0\0\x01\0\0\0\0\0\x05\xff\xff\xff\xff\0\x01\0\0";
        let (own, places) = over(long).unwrap();
        assert_eq!(own, Over { fill: [0; 4], size: (0x1_0000, 5) });
        assert_eq!(places.collect::<Vec<_>>(), [(-1, 0x1_0000)]);
        for none in
            [&b"\0\0\0\0\0\0\0\0\0\0\0\0\0\x05"[..], b"\0\0\0\0\0\0\0\0\0\0\0\x05\0\0", b"\0"]
        {
            assert!(over(none).is_none(), "{none:?}");
        }
    }

    #[test]
    fn what_is_over_covers_as_much_as_it_is_to_be_seen() {
        const HALF: u16 = 0x8000;
        for (over, under, wanted) in [
            ((900, ALL), (100, ALL), (900, ALL)),
            ((900, 0), (100, ALL), (100, ALL)),
            ((900, 0), (100, 300), (100, 300)),
            ((900, HALF), (100, ALL), (500, ALL)),
            // Under it is nothing: it is as it was.
            ((900, HALF), (100, 0), (900, HALF)),
            // Of the first a half, of the second half of what is left: two parts and one.
            ((900, HALF), (300, HALF), (700, 0xC000)),
            ((900, 0), (100, 0), (0, 0)),
        ] {
            assert_eq!(blend(over, under), wanted, "{over:?} {under:?}");
        }
    }

    #[test]
    fn samples_have_all_there_is_and_no_more() {
        for (v, wanted) in [(0, 0), (-9, 0), (ONE, ALL), (i32::MAX, ALL), (128 << 20, 128 * 257)] {
            assert_eq!(whole(v), wanted, "{v}");
        }
    }

    #[test]
    fn a_colour_to_begin_with_is_of_srgb() {
        let with = |primaries, transfer| Colours { primaries, transfer, matrix: 6, full: true };
        let (red, white) = ([9, 0, 0, 1], [9, 9, 9, 1]);
        for (fill, colours, profile, wanted) in [
            (red, with(1, 13), false, true),
            (red, with(1, 13), true, false),
            (red, with(12, 13), false, false),
            ([9, 0, 0, 0], with(12, 13), false, true),
            (white, with(12, 13), true, true),
            (white, with(9, 16), false, false),
            ([0, 0, 0, 1], with(9, 16), false, true),
            ([9, 9, 0, 1], with(12, 13), false, false),
        ] {
            assert_eq!(is_same_fill(fill, colours, profile), wanted, "{fill:?} {colours:?}");
        }
    }
}
