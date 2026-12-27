//! Films: tracks of a file (ISO/IEC 14496-12, `moov`), whose samples are the pictures one after the other.
//!
//! As with items nothing is kept of the boxes: they are gone through again for each picture, but where in the tables it
//! was is.

use crate::boxes::{Boxes, Bytes};
use crate::file::File;
use crate::{
    ALPHA, Codec, Error, Found, Image, Info, Limits, Meter, Missing, Picture, Put, Said, Way,
    check_begin, colours, length,
};
use std::fmt;

/// Units of work for each box that is looked at, and each step in a table.
const STEP_WORK: u64 = 16;
/// How long what is said of a track's pictures is before the boxes in it (`VisualSampleEntry`).
const ENTRY_HEAD: usize = 78;

/// The boxes of some data, each paid for.
fn boxes<'a>(data: &'a [u8], meter: &mut Meter<'_>) -> Result<Boxes<'a>, Error> {
    let count = Boxes(data).fold(0u64, |count, _| count.wrapping_add(1));
    meter.spend(count.saturating_mul(STEP_WORK))?;
    Ok(Boxes(data))
}

/// The first box of a kind, of those in some data; if there is none, nothing.
fn inside<'a>(data: &'a [u8], kind: [u8; 4], meter: &mut Meter<'_>) -> Result<&'a [u8], Error> {
    Ok(boxes(data, meter)?.find(|own| own.0 == kind).map(|own| own.1).unwrap_or_default())
}

/// What reads the pictures of a track one after the other, in the order in which they are shown.
pub trait Player: Codec {
    /// What it keeps from one picture to the next.
    type Own: fmt::Debug;
    /// Why there is no picture in a file that has neither one by itself nor a film.
    const NEITHER: &'static str;

    /// For a track of which nothing was read yet.
    fn begin(meter: &Meter<'_>) -> Self::Own;

    /// The same, on up to so many threads from now on.
    #[cfg(feature = "threads")]
    fn on_threads(own: Self::Own, threads: usize) -> Self::Own;

    /// The next picture; `None` after the last.
    ///
    /// # Errors
    /// Why there are no more: that of the picture itself is in [`Came`].
    fn next(
        own: &mut Self::Own,
        whole: &[u8],
        track: &Track<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<Option<Came>, Error>;
}

/// One track: pictures, and when each is shown.
#[derive(Default, Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Track<'a> {
    id: u32,
    /// The track these pictures say more of, if they are not for themselves.
    of: Option<u32>,
    /// The track by which these colours are mixed already.
    mixed_by: Option<u32>,
    /// How many ticks a second has.
    clock: u32,
    /// How often it plays: 0 is for ever.
    plays: u32,
    pub said: Said<'a>,
    /// How large its pictures are to be shown, if it says so.
    size: Option<(u32, u32)>,
    /// How many samples there are, how long each is if all are the same, and else a table of that.
    count: u32,
    each: u32,
    lengths: &'a [u8],
    /// Where parts begin, each number of so many bytes; how many samples are in each; how many ticks each is shown.
    parts: &'a [u8],
    wide: usize,
    in_parts: &'a [u8],
    times: &'a [u8],
    /// How many ticks later than they are stored samples are shown, if that is told (`ctts`).
    later: &'a [u8],
}

/// A table's row of so many numbers of four bytes.
fn row<const N: usize>(table: &[u8], which: usize) -> Option<[u32; N]> {
    let long = N.saturating_mul(4);
    let mut from = Bytes(table.get(which.checked_mul(long)?..)?);
    let mut out = [0; N];
    for slot in &mut out {
        *slot = from.small(4)?;
    }
    Some(out)
}

/// A table without what is before its rows: a version, and how many there are.
fn table(data: &[u8]) -> &[u8] {
    data.get(8..).unwrap_or_default()
}

impl<'a> Track<'a> {
    /// The track of colours, and that of how much of them is to be seen; if there is any.
    fn both<C: Codec>(
        whole: &'a [u8],
        meter: &mut Meter<'_>,
    ) -> Result<Option<(Self, Option<Self>)>, Error> {
        let film = inside(whole, *b"moov", meter)?;
        let mut all = boxes(film, meter)?.filter(|(kind, _)| kind == b"trak");
        // (One that is for another may come before it.)
        let mut found = None;
        for (_, data) in all.by_ref() {
            if let Some(own) = Self::read::<C>(data, meter)?
                && own.of.is_none()
            {
                found = Some(own);
                break;
            }
        }
        let Some(found) = found else { return Ok(None) };
        for (_, data) in Boxes(film).filter(|(kind, _)| kind == b"trak") {
            if let Some(own) = Self::read::<C>(data, meter)?
                && own.of == Some(found.id)
                && own.said.role.is_none_or(|role| ALPHA.contains(&role))
            {
                return Ok(Some((found, Some(own))));
            }
        }
        Ok(Some((found, None)))
    }

    /// What there is to say of it as a film; its size only if the limits allow a picture of that.
    fn film(&self, own: Info, meter: &Meter<'_>) -> Info {
        let film_size = self.size.filter(|own| meter.allow(own.0, own.1).is_ok());
        Info { plays: Some(self.plays), film_size, ..own }
    }

    /// `None`: it has no frames of this kind.
    fn read<C: Codec>(data: &'a [u8], meter: &mut Meter<'_>) -> Result<Option<Self>, Error> {
        let media = inside(data, *b"mdia", meter)?;
        let tables = inside(inside(media, *b"minf", meter)?, *b"stbl", meter)?;
        let kinds = table(inside(tables, *b"stsd", meter)?);
        let entry = boxes(kinds, meter)?.find(|(kind, _)| C::FRAMES.contains(kind));
        let entry = entry.map(|own| own.1).unwrap_or_default();
        let mut own = Self { wide: 4, ..Self::default() };
        for (kind, data) in boxes(tables, meter)? {
            match &kind {
                b"stsz" => {
                    let mut from = Bytes(data);
                    let _version = from.version();
                    (own.each, own.count) =
                        (from.small(4).unwrap_or(0), from.small(4).unwrap_or(0));
                    own.lengths = from.0;
                }
                b"stco" => own.parts = table(data),
                b"co64" => (own.parts, own.wide) = (table(data), 8),
                b"stsc" => own.in_parts = table(data),
                b"stts" => own.times = table(data),
                b"ctts" => own.later = table(data),
                _ => {}
            }
        }
        if entry.is_empty() || own.count == 0 || own.parts.is_empty() {
            return Ok(None);
        }
        for (kind, data) in boxes(entry.get(ENTRY_HEAD..).unwrap_or_default(), meter)? {
            // (How frames are cut or turned is said of items only.)
            if matches!(&kind, b"colr" | b"auxi" | b"hvcC") {
                let _known = own.said.take(kind, data);
            }
        }
        let mut head = Bytes(inside(data, *b"tkhd", meter)?);
        let long = if head.version().is_some_and(|own| own.0 == 1) { 8usize } else { 4 };
        let _times = head.take(long.saturating_mul(2));
        own.id = head.small(4).unwrap_or(0);
        let _reserved = head.take(4);
        let ticks = head.number(long).unwrap_or(0);
        let for_ever = u64::MAX.wrapping_shr(if long == 8 { 0 } else { 32 });
        // (After what is of no use here: layers, sound, and how it is turned.)
        let _more = head.take(52);
        // Pixels, with 16 bits after the point.
        let mut side = || head.small(4).map(|own| own.wrapping_shr(16)).filter(|own| *own > 0);
        own.size = side().zip(side());
        let edits = inside(inside(data, *b"edts", meter)?, *b"elst", meter)?;
        own.plays = plays(edits, Some(ticks).filter(|own| *own != for_ever)).unwrap_or(0);
        let mut head = Bytes(inside(media, *b"mdhd", meter)?);
        let long = if head.version().is_some_and(|own| own.0 == 1) { 16 } else { 8 };
        let _times = head.take(long);
        own.clock = head.small(4).unwrap_or(0);
        for (kind, data) in boxes(inside(data, *b"tref", meter)?, meter)? {
            let id = Bytes(data).small(4);
            match &kind {
                b"auxl" => own.of = id,
                b"prem" => own.mixed_by = id,
                _ => {}
            }
        }
        Ok(Some(own))
    }
}

/// How often a list of edits says that a film plays (0 is for ever), of which all times together are so many ticks if they
/// end; `None` if it says nothing.
fn plays(edits: &[u8], all: Option<u64>) -> Option<u32> {
    let mut from = Bytes(edits);
    let (version, flags) = from.version()?;
    let _count = from.take(4)?;
    if flags & 1 == 0 {
        return Some(1);
    }
    let once = from.number(if version == 1 { 8 } else { 4 }).filter(|own| *own > 0)?;
    u32::try_from(all?.div_ceil(once)).ok()
}

/// Where in a track's tables it is.
#[derive(Default, Debug, Clone, Copy)]
pub struct Place {
    sample: u32,
    /// The part after this one, how many samples are left in this one, and where the next of them is.
    part: usize,
    left: u32,
    at: u64,
    /// The rows of the other tables, and how many samples more the row of times is for.
    in_parts: usize,
    times: Runs,
    later: Runs,
}

/// Where in a table it is whose rows are each for so many samples: the row, and how many of its samples were before.
#[derive(Default, Debug, Clone, Copy)]
struct Runs {
    row: usize,
    same: u32,
}

impl Runs {
    /// What is said of the next sample; `None` after the last row.
    fn next(&mut self, table: &[u8], meter: &mut Meter<'_>) -> Result<Option<u32>, Error> {
        while let Some([count, own]) = row::<2>(table, self.row) {
            if self.same < count {
                self.same = self.same.saturating_add(1);
                return Ok(Some(own));
            }
            meter.spend(STEP_WORK)?;
            (self.row, self.same) = (self.row.saturating_add(1), 0);
        }
        Ok(None)
    }
}

/// A sample: where it is, how long, how many ticks it takes until the next is read, and how many later it is shown.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Sample {
    pub at: u64,
    pub len: u32,
    pub ticks: u32,
    pub later: i32,
}

impl Place {
    /// The next sample; `None` after the last.
    ///
    /// # Errors
    /// If there is no more work left.
    pub fn next(
        &mut self,
        track: &Track<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<Option<Sample>, Error> {
        meter.spend(STEP_WORK)?;
        if self.sample >= track.count {
            return Ok(None);
        }
        while self.left == 0 {
            meter.spend(STEP_WORK)?;
            let start = self.part.checked_mul(track.wide).and_then(|at| track.parts.get(at..));
            let Some(at) = start.and_then(|own| Bytes(own).number(track.wide)) else {
                return Ok(None);
            };
            self.part = self.part.saturating_add(1);
            // (Each row is for all parts from the one it names on, up to the next row's; they are numbered from 1.)
            let next = |own: &Self| {
                row::<1>(track.in_parts.get(own.in_parts.checked_mul(12)?..)?, 3).map(|own| own[0])
            };
            while next(self).is_some_and(|first| size(first) <= self.part) {
                meter.spend(STEP_WORK)?;
                self.in_parts = self.in_parts.saturating_add(1);
            }
            let Some([_, count, _]) = row::<3>(track.in_parts, self.in_parts) else {
                return Ok(None);
            };
            (self.at, self.left) = (at, count);
        }
        let len = if track.each > 0 {
            track.each
        } else {
            let Some([len]) = row::<1>(track.lengths, size(self.sample)) else { return Ok(None) };
            len
        };
        let ticks = self.times.next(track.times, meter)?.unwrap_or(0);
        // (Files whose table says that it has no signs have them all the same.)
        let later = self.later.next(track.later, meter)?.unwrap_or(0).cast_signed();
        let at = self.at;
        self.at = at.saturating_add(len.into());
        self.left = self.left.saturating_sub(1);
        self.sample = self.sample.saturating_add(1);
        Ok(Some(Sample { at, len, ticks, later }))
    }
}

fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

impl Sample {
    /// As much of it as there is, and whether that is all; `None` where the file ends before it.
    #[must_use]
    pub fn data<'a>(&self, whole: &'a [u8]) -> Option<(&'a [u8], bool)> {
        let rest = whole.get(usize::try_from(self.at).ok()?..).filter(|own| !own.is_empty())?;
        Some(rest.get(..size(self.len)).map_or((rest, false), |own| (own, true)))
    }
}

/// What came of a sample: its picture, how many ticks it is shown, and whether all of its data was there.
#[derive(Debug)]
pub struct Came {
    pub picture: Result<Picture, Error>,
    pub ticks: u32,
    pub whole: bool,
}

/// What reads the pictures of a film.
#[derive(Debug)]
struct Reel<P: Player> {
    colours: P::Own,
    alpha: P::Own,
}

/// What comes of one picture, and for how many milliseconds it is shown.
type Shown = (Result<Found, Error>, u32);

impl<P: Player> Reel<P> {
    fn new(meter: &Meter<'_>) -> Self {
        Self { colours: P::begin(meter), alpha: P::begin(meter) }
    }

    /// The same, on up to so many threads from now on.
    #[cfg(feature = "threads")]
    fn on_threads(self, threads: usize) -> Self {
        let on = |own: P::Own| P::on_threads(own, threads);
        Self { colours: on(self.colours), alpha: on(self.alpha) }
    }

    /// The next picture; `None` after the last there is. An error is one after which there are no more.
    fn next(&mut self, whole: &[u8], meter: &mut Meter<'_>) -> Result<Option<Shown>, Error> {
        let Some((track, alpha_track)) = Track::both::<P>(whole, meter)? else { return Ok(None) };
        let Some(came) = P::next(&mut self.colours, whole, &track, meter)? else {
            return Ok(None);
        };
        let time = u64::from(came.ticks).saturating_mul(1000);
        let time = time.saturating_add(u64::from(track.clock / 2)).checked_div(track.clock.into());
        let time = time.map_or(0, |time| u32::try_from(time).unwrap_or(u32::MAX));
        // (Both are read whatever comes of one, for those after them need them.)
        let own = match &alpha_track {
            Some(track) => {
                let own = P::next(&mut self.alpha, whole, track, meter)?;
                Some(own.map_or(Err(Error::Corrupt("no alpha for a picture")), |own| {
                    own.picture.map(|picture| (picture, own.whole))
                }))
            }
            None => None,
        };
        let picture = match came.picture {
            Ok(own) => own,
            Err(why) => return Ok(Some((Err(why), time))),
        };
        let mut missing = Missing::default();
        let mut less = |own: &Picture, all: bool| {
            missing.damage(!own.complete || !all);
            if let Some(why) = own.more {
                missing.unread(why);
            }
        };
        less(&picture, came.whole);
        let mut alpha = None;
        if let Some((own, track)) = own.zip(alpha_track) {
            match own {
                Ok((own, whole)) => {
                    less(&own, whole);
                    let colours = colours(&track.said, own.format);
                    alpha = Some((own, colours));
                }
                Err(why) if why.is_limit() => return Err(why),
                // (It is shown all the same, and all of it is seen.)
                Err(why) => missing.unread(why),
            }
        }
        let mixed = alpha.is_some() && track.mixed_by.is_some();
        let colours = colours(&track.said, picture.format);
        let (put, _) = Put::new((picture.width, picture.height), &Said::default());
        let profile = track.said.profile.is_some();
        let found = Found { picture, colours, profile, alpha, mixed, put, missing };
        Ok(Some((Ok(found), time)))
    }
}

/// What a file says of its picture and of its film.
///
/// # Errors
/// As [`Error`] says.
pub fn probe<P: Player>(whole: &[u8], meter: &mut Meter<'_>) -> Result<Info, Error> {
    if let Some((info, _)) = crate::probe::<P>(whole, meter)? {
        let film = Track::both::<P>(whole, meter)?;
        return Ok(film.map_or(info, |(track, _)| track.film(info, meter)));
    }
    let (track, alpha) = Track::both::<P>(whole, meter)?.ok_or(Error::Unsupported(P::NEITHER))?;
    let sample = Place::default().next(&track, meter)?;
    let (data, _) = sample.and_then(|own| own.data(whole)).ok_or(Error::Truncated)?;
    meter.spend(length(data).saturating_mul(P::PROBE_WORK))?;
    let first = P::probe(data, &track.said, meter.frame_limits())?;
    meter.allow(first.width, first.height)?;
    Ok(track.film(Info::new(&track.said, first, alpha.is_some()), meter))
}

/// The profile of the colours of a file's picture, or else of its film, if it has one.
///
/// # Errors
/// As [`Error`] says.
pub fn profile<'a, P: Player>(
    whole: &'a [u8],
    meter: &mut Meter<'_>,
) -> Result<Option<&'a [u8]>, Error> {
    if let Some(file) = File::read::<P>(whole, meter)? {
        return file.profile(meter);
    }
    Ok(Track::both::<P>(whole, meter)?.and_then(|(track, _)| track.said.profile))
}

/// The picture of a file; or, if it has none by itself, the first of its film.
///
/// # Errors
/// As [`Error`] says.
pub fn read<P: Player>(whole: &[u8], meter: &mut Meter<'_>) -> Result<Found, Error> {
    if let Some(found) = Found::read::<P>(whole, meter)? {
        return Ok(found);
    }
    let first = Reel::<P>::new(meter).next(whole, meter)?;
    first.map_or(Err(Error::Truncated), |(found, _)| found)
}

/// How many pictures [`Frames`] would give: of which there is some data.
///
/// # Errors
/// As [`Error`] says.
pub fn count<P: Player>(whole: &[u8], meter: &mut Meter<'_>) -> Result<u32, Error> {
    check_begin(whole)?;
    let Some((track, _)) = Track::both::<P>(whole, meter)? else {
        return probe::<P>(whole, meter).map(|_| 1);
    };
    let mut place = Place::default();
    while let Some(sample) = place.next(&track, meter)? {
        if sample.data(whole).is_none() {
            return Ok(place.sample.saturating_sub(1));
        }
    }
    Ok(place.sample)
}

/// The pictures of a film one after the other, from the first; a file with none has its picture, once.
pub struct Frames<D, P: Player> {
    data: D,
    way: Way,
    limits: Limits,
    spent: u64,
    /// The most each picture may take.
    most: u64,
    /// On how many threads at most.
    threads: usize,
    /// What reads the film, if it is one.
    reel: Option<Reel<P>>,
    ended: bool,
}

impl<D, P: Player> fmt::Debug for Frames<D, P> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reel = self.reel.as_ref().map(|own| (&own.colours, &own.alpha));
        let mut own = f.debug_struct("Frames");
        own.field("spent", &self.spent).field("threads", &self.threads).field("reel", &reel);
        own.finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>, P: Player> Frames<D, P> {
    /// The limit of work is for all of them together.
    ///
    /// # Errors
    /// As [`probe`], for what comes before the pictures.
    pub fn new(data: D, way: Way, limits: Limits) -> Result<Self, Error> {
        let mut spent = 0;
        let mut meter = Meter::new(&mut spent, limits, 1);
        check_begin(data.as_ref())?;
        let film = Track::both::<P>(data.as_ref(), &mut meter)?.is_some();
        let reel = film.then(|| Reel::new(&meter));
        Ok(Self { data, way, limits, spent, most: u64::MAX, threads: 1, reel, ended: false })
    }

    /// With a limit of work for each picture too.
    #[must_use]
    pub fn each_within(self, most: u64) -> Self {
        Self { most, ..self }
    }

    /// On up to so many threads.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        let threads = threads.get();
        Self { threads, reel: self.reel.map(|own| own.on_threads(threads)), ..self }
    }

    /// The work done so far.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.spent
    }

    /// The next, and for how many milliseconds it is shown; or none after the last.
    ///
    /// # Errors
    /// Why there is nothing to see of the next. After an error that is of the limits there are no more.
    pub fn next_frame(&mut self) -> Result<Option<(Image, u32)>, Error> {
        if self.ended {
            return Ok(None);
        }
        let max_work = self.limits.max_work.min(self.spent.saturating_add(self.most));
        let limits = Limits { max_work, ..self.limits };
        let mut meter = Meter::from(&mut self.spent, limits, self.threads);
        let data = self.data.as_ref();
        let own = if let Some(reel) = &mut self.reel {
            reel.next(data, &mut meter)
        } else {
            self.ended = true;
            read::<P>(data, &mut meter).map(|own| Some((Ok(own), 0)))
        };
        let own = own.and_then(|own| {
            let Some((found, time)) = own else { return Ok(None) };
            Ok(Some((found?.image(self.way, &mut meter)?, time)))
        });
        self.ended |= match &own {
            Ok(own) => own.is_none(),
            Err(why) => why.is_limit(),
        };
        own
    }
}

#[cfg(test)]
mod tests {
    use super::{Bytes, Meter, Track, plays};
    use crate::{Codec, Error, FrameInfo, Limits, Picture, Said};

    /// A codec that has frames, and reads none.
    enum Blind {}

    impl Codec for Blind {
        const FRAMES: &'static [[u8; 4]] = &[*b"some", *b"more"];
        const NONE: &'static str = "";
        const PROBE_WORK: u64 = 0;

        fn probe(_: &[u8], _: &Said<'_>, _: Limits) -> Result<FrameInfo, Error> {
            Err(Error::Truncated)
        }

        fn decode(
            _: &[u8],
            _: &Said<'_>,
            _: Limits,
            _: &mut u64,
            _: usize,
        ) -> Result<Picture, Error> {
            Err(Error::Truncated)
        }
    }

    #[test]
    fn a_film_plays_as_often_as_is_said() {
        // A version, flags (of which 1 is that it begins again), how many there are, and how long once is.
        for (edits, all, wanted) in [
            (&b"\0\0\0\x01\0\0\0\x01\0\0\0\x0A"[..], Some(30), Some(3)),
            (b"\0\0\0\x01\0\0\0\x01\0\0\0\x0A", Some(31), Some(4)),
            (b"\0\0\0\x01\0\0\0\x01\0\0\0\x0A", None, None),
            (b"\0\0\0\0\0\0\0\x01\0\0\0\x0A", Some(30), Some(1)),
            (b"\0\0\0\x02\0\0\0\x01\0\0\0\x0A", Some(30), Some(1)),
            (b"\x01\0\0\x01\0\0\0\x01\0\0\0\0\0\0\0\x0A", Some(30), Some(3)),
            (b"\0\0\0\x01\0\0\0\x01\0\0\0\0", Some(30), None),
            (b"", Some(30), None),
        ] {
            assert_eq!(plays(edits, all), wanted, "{edits:?}");
        }
    }

    fn boxed(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
        let len = u32::try_from(data.len().wrapping_add(8)).unwrap();
        [&len.to_be_bytes(), &kind[..], data].concat()
    }

    /// A track whose heads are of a version, with what is said of its samples.
    fn track(version: u8, kind: [u8; 4], count: u8, parts: &[u8]) -> Vec<u8> {
        let long = if version == 1 { 8usize } else { 4 };
        let zeros = |count: usize| vec![0; count];
        let number = |v: u8| [&zeros(long.wrapping_sub(1))[..], &[v]].concat();
        let head = [
            &[version, 0, 0, 0][..],
            &zeros(long.wrapping_mul(2)),
            &[0, 0, 0, 7, 0, 0, 0, 0],
            &number(30),
            &zeros(52),
            &[0, 90, 0, 0, 0, 60, 0, 0],
        ];
        let clock =
            [&[version, 0, 0, 0][..], &zeros(long.wrapping_mul(2)), &[0, 0, 0, 25], &number(10)];
        let edits = [&[version, 0, 0, 1, 0, 0, 0, 1][..], &number(10)];
        let tables = [
            boxed(*b"stsd", &[&zeros(8)[..], &boxed(kind, &zeros(78))].concat()),
            boxed(*b"stsz", &[&zeros(4)[..], &[0, 0, 0, 5, 0, 0, 0, count]].concat()),
            boxed(*b"stco", &[&zeros(8)[..], parts].concat()),
        ];
        let media =
            [boxed(*b"mdhd", &clock.concat()), boxed(*b"minf", &boxed(*b"stbl", &tables.concat()))];
        [
            boxed(*b"tkhd", &head.concat()),
            boxed(*b"edts", &boxed(*b"elst", &edits.concat())),
            boxed(*b"mdia", &media.concat()),
        ]
        .concat()
    }

    #[test]
    fn a_track_is_one_of_frames_that_are_somewhere() {
        let mut spent = 0;
        let mut meter = Meter::new(&mut spent, Limits::default(), 1);
        for (version, kind) in [(0, *b"some"), (1, *b"more")] {
            let data = track(version, kind, 3, &[0, 0, 0, 100]);
            let own = Track::read::<Blind>(&data, &mut meter).unwrap().unwrap();
            assert_eq!((own.id, own.clock, own.plays), (7, 25, 3), "version {version}");
            assert_eq!((own.size, own.count, own.each), (Some((90, 60)), 3, 5));
            assert_eq!(Bytes(own.parts).small(4), Some(100));
            // How long all of it is comes after the box's own 8 bytes, the version, two times and the number. (All ones: for ever.)
            let (at, len) = if version == 1 { (36, 8) } else { (28, 4) };
            let mut data = data.clone();
            data.get_mut(at..).unwrap().get_mut(..len).unwrap().fill(0xFF);
            assert_eq!(Track::read::<Blind>(&data, &mut meter).unwrap().unwrap().plays, 0);
        }
        for (kind, count, parts) in
            [(*b"none", 3, &[0, 0, 0, 100][..]), (*b"some", 0, &[0, 0, 0, 100]), (*b"some", 3, &[])]
        {
            let data = track(0, kind, count, parts);
            assert!(Track::read::<Blind>(&data, &mut meter).unwrap().is_none(), "{kind:?} {count}");
        }
    }

    #[test]
    fn samples_may_all_be_as_long() {
        let mut spent = 0;
        let mut meter = Meter::new(&mut spent, Limits::default(), 1);
        let track = Track {
            count: 3,
            each: 5,
            parts: &[0, 0, 0, 100],
            wide: 4,
            in_parts: &[0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 1],
            ..Track::default()
        };
        let mut place = super::Place::default();
        for at in [100, 105, 110] {
            let own = place.next(&track, &mut meter).unwrap().unwrap();
            assert_eq!((own.at, own.len), (at, 5));
        }
        assert!(place.next(&track, &mut meter).unwrap().is_none());
    }

    #[test]
    fn samples_are_shown_later_by_as_many_ticks_as_is_told() {
        let mut spent = 0;
        let mut meter = Meter::new(&mut spent, Limits::default(), 1);
        let track = Track {
            count: 4,
            each: 5,
            parts: &[0, 0, 0, 100],
            wide: 4,
            in_parts: &[0, 0, 0, 1, 0, 0, 0, 4, 0, 0, 0, 1],
            times: &[0, 0, 0, 3, 0, 0, 0, 10],
            later: &[
                0, 0, 0, 1, 0, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0, 2, 255, 255, 255, 246,
            ],
            ..Track::default()
        };
        let mut place = super::Place::default();
        for wanted in [(10, 20), (10, -10), (10, -10), (0, 0)] {
            let own = place.next(&track, &mut meter).unwrap().unwrap();
            assert_eq!((own.ticks, own.later), wanted);
        }
    }
}
