//! Films: tracks of a file (ISO/IEC 14496-12, `moov`), whose samples are the pictures one after the other.
//!
//! As with items nothing is kept of the boxes: they are gone through again for each picture, but where in the tables it
//! was is.

use crate::frames::{self, FRAME, as_av1};
use paranoid_av1::Decoder;
use paranoid_heif::boxes::{Boxes, Bytes};
use paranoid_heif::{
    ALPHA, Error, Found, FrameInfo, Meter, Missing, Picture, Put, Said, colours, length,
};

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

/// One track: pictures, and when each is shown.
#[derive(Default, Clone, Copy)]
pub(crate) struct Track<'a> {
    id: u32,
    /// The track these pictures say more of, if they are not for themselves.
    of: Option<u32>,
    /// The track by which these colours are mixed already.
    mixed_by: Option<u32>,
    /// How many ticks a second has.
    clock: u32,
    /// How often it plays: 0 is for ever.
    plays: u32,
    pub(crate) said: Said<'a>,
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
}

/// What is said of a film.
#[derive(Clone, Copy)]
pub(crate) struct Film {
    pub(crate) plays: u32,
    pub(crate) size: Option<(u32, u32)>,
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
    pub(crate) fn both(
        whole: &'a [u8],
        meter: &mut Meter<'_>,
    ) -> Result<Option<(Self, Option<Self>)>, Error> {
        let film = inside(whole, *b"moov", meter)?;
        let mut all = boxes(film, meter)?.filter(|(kind, _)| kind == b"trak");
        // (One that is for another may come before it.)
        let mut found = None;
        for (_, data) in all.by_ref() {
            if let Some(own) = Self::read(data, meter)?
                && own.of.is_none()
            {
                found = Some(own);
                break;
            }
        }
        let Some(found) = found else { return Ok(None) };
        for (_, data) in Boxes(film).filter(|(kind, _)| kind == b"trak") {
            if let Some(own) = Self::read(data, meter)?
                && own.of == Some(found.id)
                && own.said.role.is_none_or(|role| ALPHA.contains(&role))
            {
                return Ok(Some((found, Some(own))));
            }
        }
        Ok(Some((found, None)))
    }

    /// What there is to say of it as a film; its size only if the limits allow a picture of that.
    pub(crate) fn film(&self, meter: &Meter<'_>) -> Film {
        let size = self.size.filter(|own| meter.allow(own.0, own.1).is_ok());
        Film { plays: self.plays, size }
    }

    /// `None`: it has no AV1 frames.
    fn read(data: &'a [u8], meter: &mut Meter<'_>) -> Result<Option<Self>, Error> {
        let media = inside(data, *b"mdia", meter)?;
        let tables = inside(inside(media, *b"minf", meter)?, *b"stbl", meter)?;
        let kinds = table(inside(tables, *b"stsd", meter)?);
        let entry = inside(kinds, FRAME, meter)?;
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
                _ => {}
            }
        }
        if entry.is_empty() || own.count == 0 || own.parts.is_empty() {
            return Ok(None);
        }
        for (kind, data) in boxes(entry.get(ENTRY_HEAD..).unwrap_or_default(), meter)? {
            // (How frames are cut or turned is said of items only.)
            if matches!(&kind, b"colr" | b"auxi") {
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
struct Place {
    sample: u32,
    /// The part after this one, how many samples are left in this one, and where the next of them is.
    part: usize,
    left: u32,
    at: u64,
    /// The rows of the other tables, and how many samples more the row of times is for.
    in_parts: usize,
    times: usize,
    same: u32,
}

/// A sample: where it is, how long, and how many ticks it is shown.
struct Sample {
    at: u64,
    len: u32,
    ticks: u32,
}

impl Place {
    /// The next sample; `None` after the last.
    fn next(&mut self, track: &Track<'_>, meter: &mut Meter<'_>) -> Result<Option<Sample>, Error> {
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
        let mut ticks = 0;
        while let Some([count, own]) = row::<2>(track.times, self.times) {
            if self.same < count {
                self.same = self.same.saturating_add(1);
                ticks = own;
                break;
            }
            meter.spend(STEP_WORK)?;
            (self.times, self.same) = (self.times.saturating_add(1), 0);
        }
        let at = self.at;
        self.at = at.saturating_add(len.into());
        self.left = self.left.saturating_sub(1);
        self.sample = self.sample.saturating_add(1);
        Ok(Some(Sample { at, len, ticks }))
    }
}

fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

impl Sample {
    /// As much of it as there is, and whether that is all; `None` where the file ends before it.
    fn data<'a>(&self, whole: &'a [u8]) -> Option<(&'a [u8], bool)> {
        let rest = whole.get(usize::try_from(self.at).ok()?..).filter(|own| !own.is_empty())?;
        Some(rest.get(..size(self.len)).map_or((rest, false), |own| (own, true)))
    }
}

/// What came of a sample: its picture, how many ticks it is shown, and whether all of its data was there.
struct Came {
    picture: Result<Picture, Error>,
    ticks: u32,
    whole: bool,
}

/// The same, on up to so many threads; without the feature on one.
fn on_threads(decoder: Decoder, threads: usize) -> Decoder {
    #[cfg(feature = "threads")]
    let decoder = match std::num::NonZeroUsize::new(threads) {
        Some(threads) => decoder.on_threads(threads),
        None => decoder,
    };
    #[cfg(not(feature = "threads"))]
    let _: usize = threads;
    decoder
}

/// What reads the pictures of one track.
#[derive(Debug)]
struct Own {
    place: Place,
    decoder: Decoder,
}

impl Own {
    fn new(meter: &Meter<'_>) -> Self {
        let decoder = Decoder::new(as_av1(meter.frame_limits()));
        Self { place: Place::default(), decoder: on_threads(decoder, meter.threads()) }
    }

    /// The next picture; `None` after the last.
    fn next(
        &mut self,
        whole: &[u8],
        track: &Track<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<Option<Came>, Error> {
        let Some(sample) = self.place.next(track, meter)? else { return Ok(None) };
        let Some((data, whole)) = sample.data(whole) else { return Ok(None) };
        let before = self.decoder.spent();
        self.decoder.allow(meter.frame_limits().max_work);
        let own = self.decoder.picture(data);
        meter.spend(self.decoder.spent().saturating_sub(before))?;
        let picture = match own {
            Ok(own) => own
                .ok_or(Error::Corrupt("a time at which nothing is shown"))
                .and_then(frames::picture),
            Err(why) => Err(frames::why(why)),
        };
        Ok(Some(Came { picture, ticks: sample.ticks, whole }))
    }
}

/// What reads the pictures of a film.
#[derive(Debug)]
pub(crate) struct Reel {
    colours: Own,
    alpha: Own,
}

/// What comes of one picture, and for how many milliseconds it is shown.
pub(crate) type Shown = (Result<Found, Error>, u32);

impl Reel {
    pub(crate) fn new(meter: &Meter<'_>) -> Self {
        Self { colours: Own::new(meter), alpha: Own::new(meter) }
    }

    /// The same, on up to so many threads from now on.
    #[cfg(feature = "threads")]
    pub(crate) fn on_threads(self, threads: usize) -> Self {
        let on = |own: Own| Own { decoder: on_threads(own.decoder, threads), ..own };
        Self { colours: on(self.colours), alpha: on(self.alpha) }
    }

    /// The next picture; `None` after the last there is. An error is one after which there are no more.
    pub(crate) fn next(
        &mut self,
        whole: &[u8],
        meter: &mut Meter<'_>,
    ) -> Result<Option<Shown>, Error> {
        let Some((track, alpha_track)) = Track::both(whole, meter)? else { return Ok(None) };
        let Some(came) = self.colours.next(whole, &track, meter)? else {
            return Ok(None);
        };
        let time = u64::from(came.ticks).saturating_mul(1000);
        let time = time.saturating_add(u64::from(track.clock / 2)).checked_div(track.clock.into());
        let time = time.map_or(0, |time| u32::try_from(time).unwrap_or(u32::MAX));
        // (Both are read whatever comes of one, for those after them need them.)
        let own = match &alpha_track {
            Some(track) => {
                let own = self.alpha.next(whole, track, meter)?;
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

/// What is said of a film's first picture, and of the film.
pub(crate) struct Begun<'a> {
    pub(crate) track: Track<'a>,
    pub(crate) alpha: bool,
    /// How large the first is, and how it is stored.
    pub(crate) first: FrameInfo,
}

pub(crate) fn probe<'a>(whole: &'a [u8], meter: &mut Meter<'_>) -> Result<Begun<'a>, Error> {
    let nothing = Error::Unsupported("neither a picture nor a film of AV1 frames");
    let (track, alpha) = Track::both(whole, meter)?.ok_or(nothing)?;
    let sample = Place::default().next(&track, meter)?;
    let (data, _) = sample.and_then(|own| own.data(whole)).ok_or(Error::Truncated)?;
    meter.spend(length(data).saturating_mul(paranoid_av1::PROBE_WORK))?;
    let first =
        frames::info(paranoid_av1::probe(data, as_av1(meter.frame_limits())).map_err(frames::why)?);
    Ok(Begun { track, alpha: alpha.is_some(), first })
}

/// How many pictures there are of which there is some data.
pub(crate) fn count(whole: &[u8], meter: &mut Meter<'_>) -> Result<u32, Error> {
    let Some((track, _)) = Track::both(whole, meter)? else { return Ok(0) };
    let mut place = Place::default();
    while let Some(sample) = place.next(&track, meter)? {
        if sample.data(whole).is_none() {
            return Ok(place.sample.saturating_sub(1));
        }
    }
    Ok(place.sample)
}

#[cfg(test)]
mod tests {
    use super::{Bytes, Meter, Track, plays};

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
        let mut meter = Meter::new(&mut spent, paranoid_heif::Limits::default(), 1);
        for version in [0, 1] {
            let data = track(version, *b"av01", 3, &[0, 0, 0, 100]);
            let own = Track::read(&data, &mut meter).unwrap().unwrap();
            assert_eq!((own.id, own.clock, own.plays), (7, 25, 3), "version {version}");
            assert_eq!((own.size, own.count, own.each), (Some((90, 60)), 3, 5));
            assert_eq!(Bytes(own.parts).small(4), Some(100));
            // How long all of it is comes after the box's own 8 bytes, the version, two times and the number. (All ones: for ever.)
            let (at, len) = if version == 1 { (36, 8) } else { (28, 4) };
            let mut data = data.clone();
            data.get_mut(at..).unwrap().get_mut(..len).unwrap().fill(0xFF);
            assert_eq!(Track::read(&data, &mut meter).unwrap().unwrap().plays, 0);
        }
        for (kind, count, parts) in
            [(*b"hvc1", 3, &[0, 0, 0, 100][..]), (*b"av01", 0, &[0, 0, 0, 100]), (*b"av01", 3, &[])]
        {
            let data = track(0, kind, count, parts);
            assert!(Track::read(&data, &mut meter).unwrap().is_none(), "{kind:?} {count}");
        }
    }

    #[test]
    fn samples_may_all_be_as_long() {
        let mut spent = 0;
        let mut meter = Meter::new(&mut spent, paranoid_heif::Limits::default(), 1);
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

    #[cfg(feature = "threads")]
    #[test]
    fn threads_reach_what_reads_a_film() {
        // (Did they not, no picture would tell: only how long it takes.)
        let mut spent = 0;
        let limits = paranoid_heif::Limits::default();
        let reel = super::Reel::new(&Meter::new(&mut spent, limits, 2));
        for (reel, wanted) in [
            (format!("{reel:?}"), "threads: 2,"),
            (format!("{:?}", reel.on_threads(3)), "threads: 3,"),
        ] {
            assert_eq!(reel.matches(wanted).count(), 2, "{reel}");
        }
    }
}
