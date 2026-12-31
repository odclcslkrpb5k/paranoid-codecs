//! Pictures in a drawing: those it carries itself, in `data:` addresses, and those the caller has.

use crate::canvas::{Pattern, part};
use crate::draw::{Drawing, Place};
use crate::effects::{Plane, whole};
use crate::keys::{ByKey, Key};
use crate::missing::Missing;
use crate::missing::Why as _;
use crate::paint::Ink;
use crate::values::{Of, ViewBox};
use crate::{Error, Limits};
use paranoid_pixels::{Raster, Size};
use paranoid_vector::{Meter, Path, Point, Transform};
use std::borrow::Cow;

/// Units a byte of an address decoded, and a sample taken in.
const BYTE_WORK: u64 = 8;
const SAMPLE_WORK: u64 = 2;
/// Units of work a question for a picture: the caller's own work is not known.
const FIND_WORK: u64 = 1 << 14;
/// The most pixels of pictures kept, to be drawn again.
const MAX_KEPT: usize = 1 << 25;
/// Levels of nesting one drawing within another uses up, beside its own.
const LEVELS: usize = 16;
/// The most a compressed drawing may come to.
const MAX_INFLATED: usize = 1 << 26;

/// Where pictures come from that a drawing only names.
///
/// What this does is outside the drawing's work: a fixed sum is charged for a question. Each picture is asked for some times:
/// for its size, and again each time it is drawn in another one.
pub trait Pictures {
    /// The file at `address`, as the drawing has it: PNG, JPEG, GIF, WebP or SVG; `None` if there is none, or it may not be had.
    /// (Neither `data:` addresses nor parts of the drawing itself are asked for.) A drawing found so gets no pictures by address:
    /// nothing goes round in a circle.
    fn find(&self, address: &str) -> Option<Cow<'_, [u8]>>;
}

/// No pictures but those a drawing carries itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPictures;

impl Pictures for NoPictures {
    fn find(&self, _address: &str) -> Option<Cow<'_, [u8]>> {
        None
    }
}

/// What a picture belongs to: an element, or a letter of a font, by numbers, in a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Element(usize),
    Letter(usize, u16, [u8; 4]),
}

/// A picture read, as large as it is first wanted.
#[derive(Debug)]
pub(crate) struct Kept {
    of: Owner,
    wanted: (usize, usize),
    picture: Picture,
}

#[derive(Debug, Default)]
pub(crate) struct Picture {
    pub(crate) plane: Plane,
    /// Its own size, of which the plane may be a smaller copy.
    pub(crate) size: (f64, f64),
    pub(crate) missing: Missing,
}

/// What was looked for in a drawing, or why it is not to be had.
pub(crate) type Had<T> = Result<T, Missing>;

/// Bytes, inflated or as they were, and what of them is missing.
type Inflated<'d> = (Cow<'d, [u8]>, Missing);

/// Reads a picture, no smaller than so many pixels.
pub(crate) type Read<'r, 's> =
    &'r dyn Fn(&mut Drawing<'s>, (usize, usize)) -> Result<Had<Picture>, Error>;

/// The bytes of a `data:` address.
fn address(text: &str) -> Result<Had<Vec<u8>>, Error> {
    let Some(own) = text.trim().strip_prefix("data:") else { return Ok(Err(Missing::LEFT_OUT)) };
    let Some((kind, data)) = own.split_once(',') else { return Ok(Err(Missing::DAMAGED)) };
    let mut out = Vec::new();
    out.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
    // Either way `%2B` is a byte.
    let mut bytes = data.bytes();
    let mut next = || {
        let byte = bytes.next()?;
        let mut two = bytes.clone();
        let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
        if byte == b'%'
            && let (Some(high), Some(low)) = (digit(two.next()), digit(two.next()))
        {
            bytes = two;
            return u8::try_from(high.wrapping_mul(16).wrapping_add(low)).ok();
        }
        Some(byte)
    };
    if !kind.trim_end().ends_with(";base64") {
        while let Some(byte) = next() {
            out.push(byte);
        }
        return Ok(Ok(out));
    }
    let (mut held, mut bits) = (0u32, 0u32);
    while let Some(byte) = next() {
        let v = match byte {
            b'A'..=b'Z' => byte.wrapping_sub(b'A'),
            b'a'..=b'z' => byte.wrapping_sub(b'a').wrapping_add(26),
            b'0'..=b'9' => byte.wrapping_sub(b'0').wrapping_add(52),
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' | 0x0C => continue,
            _ => return Ok(Err(Missing::DAMAGED)),
        };
        held = held.wrapping_shl(6) | u32::from(v);
        bits = bits.wrapping_add(6);
        if bits >= 8 {
            bits = bits.wrapping_sub(8);
            out.push(u8::try_from(held.wrapping_shr(bits) & 0xFF).unwrap_or(0));
        }
    }
    Ok(Ok(out))
}

/// The deflated data of a gzip file, past its header.
fn unwrapped(data: &[u8]) -> Option<&[u8]> {
    let (head, mut rest) = data.split_first_chunk::<10>()?;
    let how = head[3];
    if how & 4 != 0 {
        let (len, after) = rest.split_first_chunk::<2>()?;
        rest = after.get(usize::from(u16::from_le_bytes(*len))..)?;
    }
    // A name and a remark, each up to a 0.
    for flag in [8, 16] {
        if how & flag != 0 {
            let end = rest.iter().position(|&b| b == 0)?;
            rest = rest.get(end.checked_add(1)?..)?;
        }
    }
    if how & 2 != 0 { rest.get(2..) } else { Some(rest) }
}

/// Pixels of a raster, their colours multiplied by alpha, in boxes of `by` pixels each averaged.
pub(crate) fn taken(
    raster: &Raster,
    by: (usize, usize),
    meter: &mut Meter,
) -> Result<Plane, Error> {
    let side = |v: u32| usize::try_from(v).unwrap_or(0);
    let (width, height) = (side(raster.size().width()), side(raster.size().height()));
    let count = raster.channels().count().max(1);
    // Four inks, stored as how much of each is not there: a colour is that of its ink and of black.
    let inks = count == 4 && !raster.channels().alpha();
    let samples = raster.samples();
    meter.spend(u64::try_from(samples.len()).unwrap_or(u64::MAX).saturating_mul(SAMPLE_WORK))?;
    let (bx, by) = (by.0.max(1), by.1.max(1));
    let mut out = Plane::new(width.div_ceil(bx), height.div_ceil(by), meter)?;
    let mut sums: Vec<[u64; 5]> = Vec::new();
    sums.try_reserve_exact(out.width).map_err(|_e| Error::OutOfMemory)?;
    let mut rows = samples.chunks(width.saturating_mul(count).max(1));
    for y in 0..out.height {
        meter
            .spend(u64::try_from(width.saturating_mul(by)).unwrap_or(u64::MAX).saturating_mul(4))?;
        sums.clear();
        sums.resize(out.width, [0; 5]);
        for row in rows.by_ref().take(by) {
            let pixels = row.chunks(count);
            for (i, pixel) in (0..usize::MAX).zip(pixels) {
                let (rgb, alpha) = match *pixel {
                    [v] => ([v; 3], 255),
                    [v, a] => ([v; 3], a),
                    [r, g, b] => ([r, g, b], 255),
                    [c, m, y, k] if inks => ([c, m, y].map(|v| part(v, k)), 255),
                    [r, g, b, a] => ([r, g, b], a),
                    _ => ([0; 3], 0),
                };
                let own = |v: u8| u64::from(if alpha == 255 { v } else { part(v, alpha) });
                let Some(sum) = i.checked_div(bx).and_then(|i| sums.get_mut(i)) else { continue };
                let all = [own(rgb[0]), own(rgb[1]), own(rgb[2]), u64::from(alpha), 1];
                for (sum, v) in sum.iter_mut().zip(all) {
                    *sum = sum.wrapping_add(v);
                }
            }
        }
        for (slot, [r, g, b, a, n]) in out.row_mut(y).iter_mut().zip(&sums) {
            let of = |v: &u64| {
                let v = v.wrapping_add(n / 2).checked_div(*n).unwrap_or(0);
                u8::try_from(v).unwrap_or(u8::MAX)
            };
            *slot = [of(r), of(g), of(b), of(a)];
        }
    }
    Ok(out)
}

impl<'s> Drawing<'s> {
    /// The picture an `image` or `feImage` carries, in a rectangle of `size` at `corner`; a side that
    /// is not said comes from the picture.
    pub(crate) fn image(
        &mut self,
        element: usize,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        let measure = place.measure();
        let length = |key, of| given.get(key).and_then(|v| measure.length(v.trim(), of));
        let corner = Point::new(
            length(Key::X, Of::Width).unwrap_or(0.0),
            length(Key::Y, Of::Height).unwrap_or(0.0),
        );
        let size = (length(Key::Width, Of::Width), length(Key::Height, Of::Height));
        self.picture(element, given, corner, size, place, given)
    }

    /// The picture `carried` in what an element is given, drawn as `given` has it.
    pub(crate) fn picture(
        &mut self,
        element: usize,
        given: &ByKey<&'s str>,
        corner: Point,
        size: (Option<f64>, Option<f64>),
        place: &Place<'s, '_>,
        carried: &ByKey<&'s str>,
    ) -> Result<(), Error> {
        let gone = |v: Option<f64>| v.is_some_and(|v| v <= 0.0);
        if gone(size.0) || gone(size.1) || (!place.style.visible && self.measured.is_none()) {
            return Ok(());
        }
        let Some(href) = carried.get(Key::Href) else { return Ok(()) };
        let (width, height) = match self.own_size(element, href, place)? {
            Ok(size) => size,
            Err(missing) => {
                self.missing.add(missing);
                return Ok(());
            }
        };
        let size = match size {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * height / width),
            (None, Some(h)) => (h * width / height, h),
            (None, None) => (width, height),
        };
        let whole_box = ViewBox { x: 0.0, y: 0.0, width, height };
        let fit = whole_box.fit(size.0, size.1, carried.get(Key::PreserveAspectRatio));
        let to_local = Transform::translate(corner.x, corner.y).after(&fit);
        // What shows: the picture, and of it what is within its rectangle.
        let (low, high) =
            (to_local.apply(Point::default()), to_local.apply(Point::new(width, height)));
        let low = Point::new(low.x.max(corner.x), low.y.max(corner.y));
        let high = Point::new(high.x.min(corner.x + size.0), high.y.min(corner.y + size.1));
        let mut path = Path::new();
        path.move_to(low)?;
        for (x, y) in [(high.x, low.y), (high.x, high.y), (low.x, high.y)] {
            path.line_to(Point::new(x, y))?;
        }
        path.close()?;
        self.apart(given, place, true, &|this, place| {
            if this.measured.is_some() {
                return this.measure(&path, place);
            }
            let read = |this: &mut Self, wanted| {
                let (data, missing) = match this.data(href)? {
                    Ok(data) => data,
                    Err(missing) => return Ok(Err(missing)),
                };
                let read = this.read(&data, wanted, place)?;
                Ok(match read {
                    Ok(picture) => Ok(Picture { missing: picture.missing.and(missing), ..picture }),
                    Err(own) => Err(own.and(missing)),
                })
            };
            this.show(Owner::Element(element), (width, height), &to_local, &path, place, &read)
        })
    }

    /// Paints a picture of `size`, which `to_local` puts in its place, on `path`. It is what was kept, or
    /// what `read` gives, no smaller than it is seen.
    pub(crate) fn show(
        &mut self,
        of: Owner,
        (width, height): (f64, f64),
        to_local: &Transform,
        path: &Path,
        place: &Place<'s, '_>,
        read: Read<'_, 's>,
    ) -> Result<(), Error> {
        let to_pixels = place.to_pixels.after(to_local);
        // As large as it is seen, up to twice the picture that is made.
        let seen = |long: f64, scale: f64, most: usize| {
            whole((long * scale).round(), most.saturating_mul(2)).max(1)
        };
        let wanted = (
            seen(width, to_pixels.a.hypot(to_pixels.b), self.side.0),
            seen(height, to_pixels.c.hypot(to_pixels.d), self.side.1),
        );
        self.meter
            .spend(u64::try_from(self.pictures.len()).unwrap_or(u64::MAX).saturating_add(1))?;
        let same = |kept: &Kept| kept.of == of && kept.wanted == wanted;
        let found = (0..self.pictures.len()).find(|&i| self.pictures.get(i).is_some_and(same));
        let picture = if let Some(kept) = found.and_then(|i| self.pictures.remove(i)) {
            kept.picture
        } else {
            match read(self, wanted)? {
                Ok(picture) => picture,
                Err(missing) => {
                    self.missing.add(missing);
                    return Ok(());
                }
            }
        };
        self.missing.add(picture.missing);
        let count = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let small = Transform::scale(
            count(picture.plane.width) / width,
            count(picture.plane.height) / height,
        );
        let Some(back) = to_pixels.inverse().map(|back| small.after(&back)) else {
            return Ok(());
        };
        let Picture { plane, size, missing } = picture;
        let sharp = place.style.sharp;
        let ink = Ink::Pattern(Pattern { tile: plane, back, wraps: false, sharp }, 255);
        let outline = path.flatten(&place.to_pixels, 0.05, &mut self.meter)?;
        let mut place = *place;
        place.style.crisp = false;
        let result = self.cover(&outline, paranoid_vector::Rule::NonZero, &ink, &place);
        // Back to be drawn again.
        if let Ink::Pattern(Pattern { tile: plane, .. }, _) = ink {
            self.keep(of, wanted, Picture { plane, size, missing })?;
        }
        result
    }

    /// Lets a picture be used again, in the place of older ones if there is no room.
    fn keep(&mut self, of: Owner, wanted: (usize, usize), picture: Picture) -> Result<(), Error> {
        if picture.plane.pixels.len() > MAX_KEPT {
            return Ok(());
        }
        // (The oldest is the first. A small one counts for some pixels too.)
        loop {
            let kept = self.pictures.iter().map(|kept| kept.picture.plane.pixels.len().max(1024));
            let all = kept.fold(picture.plane.pixels.len(), usize::saturating_add);
            if all <= MAX_KEPT || self.pictures.pop_front().is_none() {
                break;
            }
        }
        self.pictures.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.pictures.push_back(Kept { of, wanted, picture });
        Ok(())
    }

    /// A picture's own size.
    fn own_size(
        &mut self,
        element: usize,
        href: &str,
        place: &Place<'s, '_>,
    ) -> Result<Had<(f64, f64)>, Error> {
        self.meter
            .spend(u64::try_from(self.pictures.len()).unwrap_or(u64::MAX).saturating_add(1))?;
        if let Some(kept) = self.pictures.iter().find(|kept| kept.of == Owner::Element(element)) {
            return Ok(Ok(kept.picture.size));
        }
        match self.data(href)? {
            // (Bytes that are damaged and then give nothing give nothing for that.)
            Ok((data, missing)) => Ok(self.size_of(&data, place)?.map_err(|own| own.and(missing))),
            Err(missing) => Ok(Err(missing)),
        }
    }

    fn size_of(&mut self, data: &[u8], place: &Place<'s, '_>) -> Result<Had<(f64, f64)>, Error> {
        let left = self.meter.max.saturating_sub(self.meter.spent);
        let pixels = self.limits.max_pixels;
        // (Reading a header is paid for by what the file is.)
        self.meter.spend(u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(2))?;
        let of = |width: u32, height: u32| (f64::from(width), f64::from(height));
        let size = match Kind::of(data) {
            Kind::Png => {
                let limits = paranoid_png::Limits {
                    max_pixels: pixels,
                    max_work: left,
                    ..Default::default()
                };
                let info = paranoid_png::probe(data, limits).map_err(|e| e.why());
                info.map(|info| of(info.width, info.height))
            }
            Kind::Jpeg => {
                let limits = paranoid_jpeg::Limits {
                    max_pixels: pixels,
                    max_work: left,
                    ..Default::default()
                };
                let info = paranoid_jpeg::probe(data, limits).map_err(|e| e.why());
                info.map(|info| of(info.width, info.height))
            }
            Kind::Gif => {
                let limits = paranoid_gif::Limits {
                    max_pixels: pixels,
                    max_work: left,
                    ..Default::default()
                };
                let info = paranoid_gif::probe(data, limits).map_err(|e| e.why());
                info.map(|info| of(info.width.into(), info.height.into()))
            }
            Kind::Webp => {
                let limits = paranoid_webp::Limits {
                    max_pixels: pixels,
                    max_work: left,
                    ..Default::default()
                };
                let info = paranoid_webp::probe(data, limits).map_err(|e| e.why());
                info.map(|info| of(info.width, info.height))
            }
            Kind::Drawing => {
                let mut work = 0;
                let info = crate::probe(data, self.within_limits(place), &mut work);
                self.meter.did(work)?;
                let info = info.map_err(|error| Missing::of_drawing(error, data));
                info.map(|info| (info.width, info.height))
            }
        };
        let good = |size: (f64, f64)| size.0 > 0.0 && size.1 > 0.0;
        Ok(size.and_then(|size| if good(size) { Ok(size) } else { Err(Missing::LEFT_OUT) }))
    }

    /// What a drawing within this one may use.
    pub(crate) fn within_limits(&self, place: &Place<'s, '_>) -> Limits {
        Limits {
            max_work: self.meter.max.saturating_sub(self.meter.spent),
            max_depth: self.limits.max_depth.saturating_sub(place.depth).saturating_sub(LEVELS),
            max_layers: self.limits.max_layers.saturating_sub(self.layers.len()),
            ..self.limits
        }
    }

    /// The bytes an address holds or stands for, inflated if they are compressed, and what of them is missing.
    fn data(&mut self, href: &str) -> Result<Had<Inflated<'s>>, Error> {
        let length = u64::try_from(href.len()).unwrap_or(u64::MAX);
        self.meter.spend(length.saturating_mul(BYTE_WORK))?;
        let href = href.trim();
        let data = if href.starts_with("data:") || href.starts_with('#') || href.is_empty() {
            address(href)?.map(Cow::Owned)
        } else {
            self.meter.spend(FIND_WORK)?;
            self.sources.pictures.find(href).ok_or(Missing::LEFT_OUT)
        };
        let data: Cow<'s, [u8]> = match data {
            Ok(data) => data,
            Err(missing) => return Ok(Err(missing)),
        };
        // (Compressed, they are other bytes; otherwise they are given back as they are.)
        let (inflated, missing) = match self.inflated(&data)? {
            Ok((Cow::Owned(inflated), missing)) => (Some(inflated), missing),
            Ok((Cow::Borrowed(_), missing)) => (None, missing),
            Err(missing) => return Ok(Err(missing)),
        };
        Ok(Ok((inflated.map_or(data, Cow::Owned), missing)))
    }

    /// Bytes as they are, or inflated if they are compressed, and what of them is missing.
    pub(crate) fn inflated<'d>(&mut self, data: &'d [u8]) -> Result<Had<Inflated<'d>>, Error> {
        if !data.starts_with(&[0x1F, 0x8B, 8]) {
            return Ok(Ok((Cow::Borrowed(data), Missing::NOTHING)));
        }
        let Some(inside) = unwrapped(data) else { return Ok(Err(Missing::DAMAGED)) };
        let mut work = 0;
        let left = self.meter.max.saturating_sub(self.meter.spent);
        let out = paranoid_inflate::inflate_metered(inside, MAX_INFLATED, left, &mut work);
        self.meter.did(work)?;
        let missing = match out.problem {
            None => Missing::NOTHING,
            Some(
                paranoid_inflate::Error::OutputLimit { .. }
                | paranoid_inflate::Error::AllocationFailed
                | paranoid_inflate::Error::WorkLimit,
            ) => Missing::LIMITED,
            Some(_) => Missing::DAMAGED,
        };
        Ok(Ok((Cow::Owned(out.data), missing)))
    }

    /// The picture in a file's bytes, no smaller than `wanted` unless it is itself.
    pub(crate) fn read(
        &mut self,
        data: &[u8],
        wanted: (usize, usize),
        place: &Place<'s, '_>,
    ) -> Result<Had<Picture>, Error> {
        let size = match self.size_of(data, place)? {
            Ok(size) => size,
            Err(missing) => return Ok(Err(missing)),
        };
        let left = self.meter.max.saturating_sub(self.meter.spent);
        let (max_pixels, max_work) = (self.limits.max_pixels, left);
        let mut work = 0;
        let damage = |complete: bool| Missing::DAMAGED.when(!complete);
        // Whether one stopped at the work that was left: what it then asked for is not work done.
        let mut refused = false;
        let read = match Kind::of(data) {
            Kind::Png => {
                let limits = paranoid_png::Limits { max_pixels, max_work, ..Default::default() };
                let read = paranoid_png::decode_metered(data, limits, &mut work);
                refused = read.as_ref().err() == Some(&paranoid_png::Error::WorkLimit);
                read.map_err(|e| e.why()).map(|image| (image.raster, damage(image.complete)))
            }
            Kind::Jpeg => {
                let limits = paranoid_jpeg::Limits { max_pixels, max_work, ..Default::default() };
                let long = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
                let own = (long(whole(size.0, usize::MAX)), long(whole(size.1, usize::MAX)));
                let (wide, high) = (long(wanted.0), long(wanted.1));
                let scale = paranoid_jpeg::Scale::covering(own, wide, high);
                let auto = paranoid_jpeg::Transform::Auto;
                let read =
                    paranoid_jpeg::decode_metered(data, scale, auto, false, limits, &mut work);
                refused = read.as_ref().err() == Some(&paranoid_jpeg::Error::WorkLimit);
                // (Inks are what they look like without a profile; what one says of them is not known here.)
                read.map_err(|e| e.why()).map(|image| {
                    let limits = paranoid_jpeg::Limits::default();
                    let inks = image.raster.channels().count() == 4
                        && paranoid_jpeg::probe(data, limits).is_ok_and(|info| info.icc.is_some());
                    let mut missing = damage(image.complete);
                    missing.add(Missing::LEFT_OUT.when(inks));
                    (image.raster, missing)
                })
            }
            Kind::Gif => {
                let limits = paranoid_gif::Limits { max_pixels, max_work, ..Default::default() };
                Self::first_frame(data, limits, &mut work, &mut refused)?
            }
            Kind::Webp => {
                let limits = paranoid_webp::Limits { max_pixels, max_work, ..Default::default() };
                let read = paranoid_webp::decode_metered(data, limits, &mut work);
                refused = read.as_ref().err() == Some(&paranoid_webp::Error::WorkLimit);
                read.map_err(|e| e.why()).map(|image| (image.raster, damage(image.complete)))
            }
            Kind::Drawing => {
                let long = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
                let limits = self.within_limits(place);
                // (Without a level left it is not drawn.)
                match Size::new(long(wanted.0), long(wanted.1)).filter(|_| limits.max_depth > 0) {
                    Some(size) => {
                        match crate::render(data, size, self.sources.fonts, limits, &mut work) {
                            Ok(image) => Ok((image.raster, image.missing)),
                            Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
                            Err(error) => Err(Missing::of_drawing(error, data)),
                        }
                    }
                    None => Err(Missing::LIMITED),
                }
            }
        };
        self.meter.did(if refused { work.min(left) } else { work })?;
        let (raster, missing) = match read {
            Ok(read) => read,
            Err(missing) => return Ok(Err(missing)),
        };
        // So many of its pixels are seen as one: averaged, they are what they look like.
        let long = |v: u32| usize::try_from(v).unwrap_or(1);
        let by = (
            long(raster.size().width()).checked_div(wanted.0).unwrap_or(1),
            long(raster.size().height()).checked_div(wanted.1).unwrap_or(1),
        );
        let by = if place.style.sharp { (1, 1) } else { by };
        let pixels = taken(&raster, by, &mut self.meter)?;
        Ok(Ok(Picture { plane: pixels, size, missing }))
    }

    /// A GIF's first frame, on its whole screen.
    fn first_frame(
        data: &[u8],
        limits: paranoid_gif::Limits,
        work: &mut u64,
        refused: &mut bool,
    ) -> Result<Had<(Raster, Missing)>, Error> {
        let mut frames = match paranoid_gif::Frames::new(data, limits) {
            Ok(frames) => frames,
            Err(error) => return Ok(Err(error.why())),
        };
        let frame = frames.next_frame();
        *work = frames.spent();
        *refused = frame.as_ref().err() == Some(&paranoid_gif::Error::WorkLimit);
        let screen = frames.info();
        let frame = match frame {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(Err(Missing::DAMAGED)),
            Err(error) => return Ok(Err(error.why())),
        };
        let long = |v: u16| usize::from(v);
        let (width, height) = (long(screen.width), long(screen.height));
        let Some(size) = Size::new(screen.width.into(), screen.height.into()) else {
            return Ok(Err(Missing::DAMAGED));
        };
        let Ok(own) = frame.rgba() else { return Ok(Err(Missing::LIMITED)) };
        let rect = frame.rect;
        let len = width.saturating_mul(height).saturating_mul(4);
        // (From the same allowance as the reading.)
        *work = work.saturating_add(u64::try_from(len).unwrap_or(u64::MAX));
        if *work > limits.max_work {
            *refused = true;
            return Ok(Err(Missing::LIMITED));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
        out.resize(len, 0);
        let line = long(rect.width).saturating_mul(4).max(1);
        let mut rows = out.chunks_mut(width.saturating_mul(4).max(1));
        for _ in 0..rect.top {
            rows.next();
        }
        let mut lines = own.samples().chunks(line);
        for row in rows {
            let Some(own) = lines.next() else { break };
            for (slot, &v) in row.iter_mut().skip(long(rect.left).saturating_mul(4)).zip(own) {
                *slot = v;
            }
        }
        let raster =
            Raster::new(size, crate::Channels::RGBA, out).map_err(|_e| Error::OutOfMemory)?;
        Ok(Ok((raster, Missing::DAMAGED.when(!frame.complete()))))
    }
}

/// What data is, by how it begins, whatever its address says.
enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Drawing,
}

impl Kind {
    fn of(data: &[u8]) -> Self {
        if data.starts_with(b"\x89PNG") {
            Self::Png
        } else if data.starts_with(&[0xFF, 0xD8]) {
            Self::Jpeg
        } else if data.starts_with(b"GIF8") {
            Self::Gif
        } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
            Self::Webp
        } else {
            Self::Drawing
        }
    }
}
