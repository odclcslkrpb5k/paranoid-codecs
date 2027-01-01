//! What is in a file: items, what is said of them, and which belong together (ISO/IEC 14496-12 and 23008-12).
//!
//! Nothing is kept of the boxes: each question goes through the box that has the answer, and is paid for by how long
//! that is.

use crate::boxes::{Boxes, Bytes, first};
use crate::derived::{self, is_derived};
use crate::{Codec, Error, Meter};
use std::borrow::Cow;

/// The kind of item that is a grid of frames.
pub(crate) const GRID: [u8; 4] = *b"grid";
/// The kinds of items that are another picture as it is, and some laid over each other.
pub(crate) const IDEN: [u8; 4] = *b"iden";
pub(crate) const IOVL: [u8; 4] = *b"iovl";
/// What a picture is called that says how much of another is to be seen.
pub const ALPHA: [&[u8]; 2] =
    [b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha", b"urn:mpeg:hevc:2015:auxid:1"];

/// A file whose picture is an item, or many.
#[derive(Debug)]
pub struct File<'a> {
    whole: &'a [u8],
    places: &'a [u8],
    items: &'a [u8],
    links: &'a [u8],
    properties: &'a [u8],
    /// Boxes, some of which say what items have which of these.
    owners: &'a [u8],
    /// Data that is with what is said of it.
    near: &'a [u8],
    /// The picture to show.
    pub main: u32,
    /// Whether the file means another, of a kind that is not known here.
    pub(crate) other: bool,
}

/// What is said of an item that is a picture.
#[derive(Default, Clone, Copy, Debug)]
pub struct Said<'a> {
    /// Colours by number: primaries, how light is stored, how colours are, and whether samples are of all levels.
    pub colours: Option<(u8, u8, u8, bool)>,
    pub profile: Option<&'a [u8]>,
    pub crop: Option<[u32; 8]>,
    /// Quarters of a turn against the clock.
    pub turns: u8,
    /// Whether left and right change places, or else top and bottom.
    pub mirror: Option<bool>,
    /// What another picture is to this.
    pub role: Option<&'a [u8]>,
    /// Whether something is said that has to be known to show it, and is not.
    pub unknown: bool,
    /// Which of the choices its layers offer, and which of these is meant (`a1op`, `lsel`).
    pub point: u8,
    pub layer: Option<u8>,
    /// What HEVC frames need that is not with each of them (`hvcC`).
    pub config: Option<&'a [u8]>,
}

/// Whether a file begins as one of this family does.
///
/// # Errors
/// Where it does not, or ends before that is known.
pub fn check_begin(whole: &[u8]) -> Result<(), Error> {
    if !matches!(whole.get(4..8), Some(b"ftyp" | b"meta" | b"free" | b"skip")) {
        let short =
            whole.len() < 8 && b"\0\0\0\0ftyp".iter().zip(whole).skip(4).all(|(a, b)| a == b);
        return Err(if short {
            Error::Truncated
        } else {
            Error::Corrupt("no box a file begins with")
        });
    }
    Ok(())
}

impl<'a> File<'a> {
    /// `None`: it has no pictures by themselves, but may have a film.
    ///
    /// # Errors
    /// Where it is no file of this family, or has no picture that `C` reads.
    pub fn read<C: Codec>(whole: &'a [u8], meter: &mut Meter<'_>) -> Result<Option<Self>, Error> {
        check_begin(whole)?;
        // (Each box is at least 8 bytes.)
        meter.spend(length(whole))?;
        let Some(meta) = first(whole, *b"meta") else { return Ok(None) };
        meter.spend(length(meta))?;
        let mut own = Self {
            whole,
            places: &[],
            items: &[],
            links: &[],
            properties: &[],
            owners: &[],
            near: &[],
            main: 0,
            other: false,
        };
        let mut main = None;
        for (kind, data) in Boxes(meta.get(4..).unwrap_or_default()) {
            match &kind {
                b"iloc" => own.places = data,
                b"iinf" => own.items = data,
                b"iref" => own.links = data,
                b"idat" => own.near = data,
                b"pitm" => {
                    let mut from = Bytes(data);
                    main = from
                        .version()
                        .and_then(|(version, _)| from.small(if version == 0 { 2 } else { 4 }));
                }
                b"iprp" => {
                    own.properties = first(data, *b"ipco").unwrap_or_default();
                    own.owners = data;
                }
                _ => {}
            }
        }
        // The one that is said to be the picture; or, if there is none, the first that is a picture at all.
        let kind = main.map_or(Ok(None), |id| own.kind(id, meter))?;
        own.main = match main {
            Some(id) if kind.is_some_and(|own| is_picture::<C>(own) || is_derived(own)) => id,
            _ => {
                own.other = kind.is_some();
                let found = own.all_items().find(|own| is_picture::<C>(own.1));
                found.ok_or(Error::Unsupported(C::NONE))?.0
            }
        };
        Ok(Some(own))
    }

    /// Each item and what kind it is.
    fn all_items(&self) -> impl Iterator<Item = (u32, [u8; 4])> + 'a {
        self.all_told().map(|own| (own.0, own.1))
    }

    /// The same, and what else is said there.
    fn all_told(&self) -> impl Iterator<Item = (u32, [u8; 4], &'a [u8])> + 'a {
        let mut from = Bytes(self.items);
        let version = from.version().unwrap_or_default().0;
        let _count = from.take(if version == 0 { 2 } else { 4 });
        Boxes(from.0).filter(|(kind, _)| kind == b"infe").filter_map(|(_, data)| {
            let mut from = Bytes(data);
            let id = match from.version()?.0 {
                2 => from.small(2)?,
                3 => from.small(4)?,
                _ => return None,
            };
            let _locked = from.take(2)?;
            Some((id, *from.take(4)?.first_chunk()?, from.0))
        })
    }

    /// Each item, what kind it is, and, if it is one that names what it holds (`mime`), that name.
    pub(crate) fn all_named(
        &self,
        meter: &mut Meter<'_>,
    ) -> Result<impl Iterator<Item = (u32, [u8; 4], &'a [u8])> + 'a, Error> {
        meter.spend(length(self.items))?;
        // (The name of the item comes before that.)
        Ok(self.all_told().map(|(id, kind, rest)| {
            (id, kind, rest.split(|byte| *byte == 0).nth(1).unwrap_or_default())
        }))
    }

    pub(crate) fn kind(&self, id: u32, meter: &mut Meter<'_>) -> Result<Option<[u8; 4]>, Error> {
        meter.spend(length(self.items))?;
        Ok(self.all_items().find(|own| own.0 == id).map(|own| own.1))
    }

    /// An item's data, as much of it as there is; and whether it is all.
    pub(crate) fn data(
        &self,
        id: u32,
        meter: &mut Meter<'_>,
    ) -> Result<(Cow<'a, [u8]>, bool), Error> {
        meter.spend(length(self.places))?;
        let Some((mut parts, from, near)) = self.place(id) else {
            return Ok((Cow::Borrowed(&[]), false));
        };
        let whole = if near { self.near } else { self.whole };
        let (count, sizes) = from;
        let mut all = Cow::Borrowed(&[][..]);
        let mut complete = true;
        for which in 0..count {
            let Some((at, len)) = sizes.part(&mut parts) else { return Ok((all, false)) };
            let rest = usize::try_from(at).ok().and_then(|at| whole.get(at..)).unwrap_or_default();
            // (Of no length is as much as there is.)
            let len =
                if len == 0 { rest.len() } else { usize::try_from(len).unwrap_or(usize::MAX) };
            complete &= len <= rest.len();
            let own = rest.get(..len).unwrap_or(rest);
            if which == 0 {
                all = Cow::Borrowed(own);
                continue;
            }
            // (Parts may be the same bytes again and again.)
            meter.spend(length(own))?;
            let mut more = match all {
                Cow::Owned(all) => all,
                Cow::Borrowed(first) => {
                    let mut more = Vec::new();
                    more.try_reserve(first.len()).map_err(|_e| Error::OutOfMemory)?;
                    more.extend_from_slice(first);
                    more
                }
            };
            more.try_reserve(own.len()).map_err(|_e| Error::OutOfMemory)?;
            more.extend_from_slice(own);
            all = Cow::Owned(more);
        }
        Ok((all, complete))
    }

    /// Where the parts of an item are said to be, how many there are, and whether they are in the near data.
    fn place(&self, id: u32) -> Option<(Bytes<'a>, (u32, Sizes), bool)> {
        let mut from = Bytes(self.places);
        let version = from.version()?.0;
        let sizes = from.small(2)?;
        let bytes =
            |shift: u32| usize::try_from(sizes.wrapping_shr(shift) & 15).unwrap_or(0).min(8);
        let long = if version == 2 { 4 } else { 2 };
        let numbers = if version == 0 { 0 } else { bytes(0) };
        let base_len = bytes(4);
        let count = from.small(long)?;
        for _ in 0..count {
            let own = from.small(long)?;
            let way = if version == 0 { 0 } else { from.small(2)? & 15 };
            let file = from.small(2)?;
            let base = from.number(base_len)?;
            let parts = from.small(2)?;
            let sizes = Sizes { base, number: numbers, at: bytes(12), len: bytes(8) };
            if own == id {
                // (Neither in another file nor in another item.)
                return (way < 2 && file == 0).then_some((from, (parts, sizes), way == 1));
            }
            let each = sizes.number.saturating_add(sizes.at).saturating_add(sizes.len);
            from.take(each.saturating_mul(usize::try_from(parts).ok()?))?;
        }
        None
    }

    /// The items an item is linked to in a way, in order.
    pub(crate) fn linked(
        &self,
        id: u32,
        way: [u8; 4],
        meter: &mut Meter<'_>,
    ) -> Result<impl Iterator<Item = u32> + 'a, Error> {
        meter.spend(length(self.links))?;
        let (long, rest) = self.long_links();
        let found = Boxes(rest).filter(|(kind, _)| *kind == way).find_map(|(_, data)| {
            let mut from = Bytes(data);
            (from.small(long)? == id).then_some(from)
        });
        let mut from = found.unwrap_or(Bytes(&[]));
        let _count = from.take(2);
        Ok(std::iter::from_fn(move || from.small(long)))
    }

    /// How many bytes the numbers of items have in links, and these.
    fn long_links(&self) -> (usize, &'a [u8]) {
        let mut from = Bytes(self.links);
        let version = from.version().unwrap_or_default().0;
        (if version == 0 { 2 } else { 4 }, from.0)
    }

    /// The picture of how much of another is to be seen.
    pub(crate) fn alpha_of(&self, id: u32, meter: &mut Meter<'_>) -> Result<Option<u32>, Error> {
        meter.spend(length(self.links))?;
        let (long, rest) = self.long_links();
        for (_, data) in Boxes(rest).filter(|(kind, _)| kind == b"auxl") {
            let mut from = Bytes(data);
            let Some(own) = from.small(long) else { continue };
            let _count = from.take(2);
            if std::iter::from_fn(|| from.small(long)).all(|to| to != id) {
                continue;
            }
            let role = self.said(own, meter)?.role.unwrap_or_default();
            if ALPHA.contains(&role) {
                return Ok(Some(own));
            }
        }
        Ok(None)
    }

    /// All that is said of an item.
    ///
    /// # Errors
    /// Where to look for it is more work than is left.
    pub fn said(&self, id: u32, meter: &mut Meter<'_>) -> Result<Said<'a>, Error> {
        meter.spend(length(self.owners))?;
        let mut said = Said::default();
        let Some((mut from, count, long)) = self.owned(id) else { return Ok(said) };
        for _ in 0..count {
            let Some(which) = from.small(if long { 2 } else { 1 }) else { break };
            let top = if long { 0x8000 } else { 0x80 };
            let Some(number) =
                usize::try_from(which & !top).ok().and_then(|own| own.checked_sub(1))
            else {
                continue;
            };
            meter.spend(length(self.properties))?;
            let Some((kind, data)) = Boxes(self.properties).nth(number) else { continue };
            if said.take(kind, data).is_none() {
                said.unknown |= which & top > 0;
            }
        }
        Ok(said)
    }

    /// The ICC profile of the picture's colours, if there is one: its own, or that of the first it is made of.
    ///
    /// # Errors
    /// Where to look for it is more work than is left.
    pub fn profile(&self, meter: &mut Meter<'_>) -> Result<Option<&'a [u8]>, Error> {
        derived::profile(self, self.main, meter)
    }

    /// Which properties an item has: a list, how many are in it, and whether each has two bytes.
    fn owned(&self, id: u32) -> Option<(Bytes<'a>, u32, bool)> {
        // (Some files have a box for each item.)
        let all = Boxes(self.owners).filter(|(kind, _)| kind == b"ipma");
        all.into_iter().find_map(|(_, data)| {
            let mut from = Bytes(data);
            let (version, flags) = from.version()?;
            let long = flags & 1 == 1;
            for _ in 0..from.small(4)? {
                let own = from.small(if version == 0 { 2 } else { 4 })?;
                let count = from.small(1)?;
                if own == id {
                    return Some((from, count, long));
                }
                from.take(usize::try_from(count).ok()?.saturating_mul(if long { 2 } else { 1 }))?;
            }
            None
        })
    }
}

impl<'a> Said<'a> {
    /// Takes one thing that is said; `None` if it is not known.
    pub fn take(&mut self, kind: [u8; 4], data: &'a [u8]) -> Option<()> {
        let mut from = Bytes(data);
        match &kind {
            b"colr" => match from.take(4)? {
                b"nclx" => {
                    // (There are none after 255.)
                    let mut number = || Some(u8::try_from(from.small(2)?).unwrap_or(2));
                    let (primaries, light, colours) = (number()?, number()?, number()?);
                    self.colours = Some((primaries, light, colours, from.small(1)? & 0x80 > 0));
                }
                b"prof" | b"rICC" => self.profile = Some(from.0),
                _ => return None,
            },
            b"clap" => {
                let mut all = [0u32; 8];
                for slot in &mut all {
                    *slot = from.small(4)?;
                }
                self.crop = Some(all);
            }
            b"irot" => self.turns = u8::try_from(from.small(1)? & 3).ok()?,
            b"imir" => self.mirror = Some(from.small(1)? & 1 == 1),
            b"auxC" | b"auxi" => {
                let _version = from.version()?;
                self.role = from.0.split(|&v| v == 0).next();
            }
            // How large it is and what it is made of: a frame says so too.
            b"av1C" | b"ispe" | b"pixi" | b"pasp" | b"a1lx" | b"clli" | b"mdcv" => {}
            b"hvcC" => self.config = Some(data),
            b"a1op" => self.point = u8::try_from(from.small(1)?).ok()?,
            b"lsel" => match from.small(2)? {
                0xFFFF => {}
                own => self.layer = Some(u8::try_from(own).ok().filter(|own| *own < 4)?),
            },
            _ => return None,
        }
        Some(())
    }
}

/// How many bytes the numbers have that say where an item's part is.
#[derive(Clone, Copy)]
struct Sizes {
    /// What is added to all of an item.
    base: u64,
    number: usize,
    at: usize,
    len: usize,
}

impl Sizes {
    /// Where the next part is, and how long.
    fn part(self, from: &mut Bytes<'_>) -> Option<(u64, u64)> {
        let _number = from.take(self.number)?;
        let at = self.base.saturating_add(from.number(self.at)?);
        Some((at, from.number(self.len)?))
    }
}

fn is_picture<C: Codec>(kind: [u8; 4]) -> bool {
    kind == GRID || C::FRAMES.contains(&kind)
}

/// How long some data is, for its work.
#[must_use]
pub fn length(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{File, check_begin};
    use crate::{Error, Limits, Meter};

    const EMPTY: File<'_> = File {
        whole: b"0123456789",
        places: &[],
        items: &[],
        links: &[],
        properties: &[],
        owners: &[],
        near: b"abcdef",
        main: 0,
        other: false,
    };

    fn with<T>(ask: impl FnOnce(&mut Meter<'_>) -> T) -> T {
        ask(&mut Meter::new(&mut 0, Limits::default(), 1))
    }

    #[test]
    fn a_file_begins_with_one_of_four_boxes() {
        for whole in [&b"\0\0\0\x18ftypavif"[..], b"\0\0\0\x08meta", b"\0\0\0\x08free", b"1234skip"]
        {
            assert_eq!(check_begin(whole), Ok(()));
        }
        // (Of less than 8 bytes it is not known, unless they are wrong already.)
        for whole in [&b""[..], b"\0\0\0", b"\0\0\0\x18f", b"\0\0\0\x18fty"] {
            assert_eq!(check_begin(whole), Err(Error::Truncated), "{whole:?}");
        }
        for whole in
            [&b"\0\0\0\x18fta"[..], b"\0\0\0\x18x", b"\0\0\0\x18mdat", b"\0\0\0\x18ftyq1234"]
        {
            let wanted = Err(Error::Corrupt("no box a file begins with"));
            assert_eq!(check_begin(whole), wanted, "{whole:?}");
        }
    }

    #[test]
    fn items_may_have_long_numbers() {
        // Of a list of the second kind, whose count has 4 bytes: an item with a number of 2, one of 4, and one of no kind.
        let items = b"\x01\0\0\0\0\0\0\x03\
            \0\0\0\x14infe\x02\0\0\0\0\x07\0\0one \
            \0\0\0\x16infe\x03\0\0\0\0\x01\0\x07\0\0two \
            \0\0\0\x14infe\x01\0\0\0\0\x09\0\0four";
        let file = File { items, ..EMPTY };
        for (id, wanted) in [(7, Some(*b"one ")), (0x1_0007, Some(*b"two ")), (9, None)] {
            assert_eq!(with(|meter| file.kind(id, meter)), Ok(wanted), "{id}");
        }
    }

    #[test]
    fn data_is_where_it_is_said_to_be() {
        // Places of one byte, lengths of one, and so is what is added. The kinds: 0 has numbers of 2 bytes for items; 1 says
        // too where to look; 2 has numbers of 4 bytes.
        let first = &b"\0\0\0\0\x11\x10\0\x03\
            \0\x01\0\0\x02\0\x02\x01\x02\x04\x03\
            \0\x02\0\x01\0\0\x01\x01\x02\
            \0\x03\0\0\0\0\x02\x08\x05\x01\x01"[..];
        let second = b"\x01\0\0\0\x11\x10\0\x03\
            \0\x01\0\x01\0\0\x01\0\x01\x01\x02\
            \0\x02\0\x02\0\0\0\0\x01\x01\x02\
            \0\x03\0\0\0\0\0\0\x01\x01\0";
        let third = b"\x02\0\0\0\x11\0\0\0\0\x01\0\x01\0\x07\0\x01\0\0\0\x01\x01\x02";
        for (places, id, wanted) in [
            (first, 1, (&b"34678"[..], true)),
            // (In another file.)
            (first, 2, (b"", false)),
            // (The first of its parts is cut short, the second is all there.)
            (first, 3, (b"891", false)),
            (first, 4, (b"", false)),
            (second, 1, (b"cd", true)),
            // (In another item.)
            (second, 2, (b"", false)),
            // (Of no length is all there is.)
            (second, 3, (b"123456789", true)),
            (third, 0x1_0007, (b"bc", true)),
        ] {
            let file = File { places, ..EMPTY };
            let (data, whole) = with(|meter| file.data(id, meter)).unwrap();
            assert_eq!((&data[..], whole), wanted, "item {id} of kind {}", places[0]);
        }
    }

    #[test]
    fn only_what_has_to_be_known_is_missed() {
        // One that is known, and one that is not.
        let properties = b"\0\0\0\x09irot\x01\0\0\0\x08what";
        let short =
            |own: [u8; 2]| [&b"\0\0\0\x12ipma\0\0\0\0\0\0\0\x01\0\x05\x02"[..], &own].concat();
        let long =
            [&b"\0\0\0\x14ipma\0\0\0\x01\0\0\0\x01\0\x05\x02"[..], &[0, 1, 0x80, 2]].concat();
        for (mut owners, unknown) in [
            (short([1, 2]), false),
            (short([0x81, 2]), false),
            (short([1, 0x82]), true),
            (long, true),
        ] {
            let len = u8::try_from(owners.len()).unwrap();
            owners[3] = len;
            let file = File { properties, owners: &owners, ..EMPTY };
            let said = with(|meter| file.said(5, meter)).unwrap();
            assert_eq!((said.turns, said.unknown), (1, unknown), "{owners:?}");
        }
    }

    #[test]
    fn a_layer_is_one_of_four() {
        for (own, wanted) in [([0, 0], Some(0)), ([0, 3], Some(3)), ([255, 255], None)] {
            let mut said = super::Said::default();
            assert!(said.take(*b"lsel", &own).is_some() && said.layer == wanted, "{own:?}");
        }
        for own in [[0, 4], [1, 0]] {
            assert!(super::Said::default().take(*b"lsel", &own).is_none(), "{own:?}");
        }
    }
}
