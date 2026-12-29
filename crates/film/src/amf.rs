//! What a Flash film says of itself: values with names, one within another, as Flash's scripts have them (Action Message Format, AMF 0).

use crate::Error;
use crate::note::{About, Head, Letters, Notes, Value};

/// Values that lie deeper in others than this are not gone into, nor is what comes after them. The places to begin at lie three deep.
const DEEPEST: u32 = 8;

/// The kinds of values, by the byte before each (AMF 0, 2.1).
mod kind {
    /// A number with a point, of 64 bits.
    pub(super) const NUMBER: u8 = 0;
    /// Yes or no, in a byte.
    pub(super) const TRUTH: u8 = 1;
    /// Text, after its length in two bytes.
    pub(super) const TEXT: u8 = 2;
    /// Values with names, up to one without a name that is [`END`].
    pub(super) const OBJECT: u8 = 3;
    /// Nothing, and nothing follows.
    pub(super) const NULL: u8 = 5;
    /// The same, of what was never set.
    pub(super) const UNDEFINED: u8 = 6;
    /// The number of an earlier object, in two bytes.
    pub(super) const REFERENCE: u8 = 7;
    /// Like an object, with how many there are first, which nobody relies on.
    pub(super) const NAMED: u8 = 8;
    /// What an object ends with.
    pub(super) const END: u8 = 9;
    /// Values without names, after how many there are.
    pub(super) const LIST: u8 = 10;
    /// Milliseconds since 1970, and a zone.
    pub(super) const DATE: u8 = 11;
    /// Text, after its length in four bytes.
    pub(super) const LONG_TEXT: u8 = 12;
}

/// What is known of a film by it.
#[derive(Debug, Default)]
pub(crate) struct Said {
    pub(crate) is_known: bool,
    pub(crate) size: (u32, u32),
    /// In milliseconds.
    pub(crate) long: Option<i64>,
    /// Pictures to begin at: when, in milliseconds, and where in the file. Sorted.
    pub(crate) keys: Vec<(i64, u64)>,
}

/// Where a value lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place<'a> {
    /// It has this name, and is of the film.
    Film(&'a [u8]),
    /// Within `keyframes`.
    Keys,
    Times,
    Places,
    Other,
}

struct Reading<'a, 'b> {
    rest: &'a [u8],
    said: &'b mut Said,
    notes: &'b mut Notes,
    /// Bytes of memory that are left for the index.
    room: &'b mut usize,
    /// How many of the keys have a time, and how many a place.
    times: usize,
    places: usize,
}

/// Reads what a tag has: the name `onMetaData`, and a value. What makes no sense ends it, and what was read before is kept.
pub(crate) fn read(
    own: &[u8],
    said: &mut Said,
    notes: &mut Notes,
    room: &mut usize,
) -> Result<(), Error> {
    let mut all = Reading { rest: own, said, notes, room, times: 0, places: 0 };
    if all.byte() != Some(kind::TEXT) || all.text() != Some(b"onMetaData") {
        return Ok(());
    }
    all.said.is_known = true;
    let _is_whole = all.value(Place::Film(b""), 0)?;
    let count = all.times.min(all.places);
    said.keys.truncate(count);
    // (They are in order, or of no use.)
    let next = said.keys.iter().skip(1);
    if !said.keys.iter().zip(next).all(|(own, next)| own <= next) {
        said.keys.clear();
    }
    Ok(())
}

/// A number without what comes after its point, if it is from 0 to 2^52.
fn whole(own: f64) -> Option<u64> {
    (own >= 0.0).then(|| crate::ebml::floor(own)).flatten()
}

impl<'a> Reading<'a, '_> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.rest.split_at_checked(count)?;
        self.rest = rest;
        Some(own)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn four(&mut self) -> Option<u32> {
        self.take(4)?.first_chunk().map(|own| u32::from_be_bytes(*own))
    }

    fn number(&mut self) -> Option<f64> {
        self.take(8)?.first_chunk().map(|own| f64::from_be_bytes(*own))
    }

    /// Its length in two bytes, and a text.
    fn text(&mut self) -> Option<&'a [u8]> {
        let long = self.take(2)?.first_chunk().map(|own| u16::from_be_bytes(*own))?;
        self.take(long.into())
    }

    /// Reads a value: whether it was whole, and what comes after it can be read.
    fn value(&mut self, place: Place<'a>, depth: u32) -> Result<bool, Error> {
        let Some(kind) = self.byte().filter(|_| depth < DEEPEST) else { return Ok(false) };
        match kind {
            kind::OBJECT => return self.object(place, depth),
            kind::NAMED => {
                return if self.four().is_some() { self.object(place, depth) } else { Ok(false) };
            }
            kind::LIST => {
                let count = self.four().unwrap_or(0);
                // (Each has a byte at least: it ends with the bytes, whatever is said.)
                for _ in 0..count {
                    if !self.value(place, depth.saturating_add(1))? {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            kind::NULL | kind::UNDEFINED => return Ok(true),
            kind::REFERENCE => return Ok(self.take(2).is_some()),
            _ => {}
        }
        let name = match place {
            Place::Film(name) if depth == 1 => name,
            Place::Film(_) | Place::Keys | Place::Times | Place::Places | Place::Other => &[],
        };
        let (name, _) = crate::note::text(name, Letters::Utf8)?;
        let head = Head::new(About::Film, &name);
        let is_told = !name.is_empty();
        match kind {
            kind::NUMBER => {
                let Some(own) = self.number() else { return Ok(false) };
                self.key(place, own)?;
                if is_told {
                    self.fact(&name, own);
                    let value = whole(own).and_then(|all| i64::try_from(all).ok());
                    // (Those without a part after the point are whole ones.)
                    let value = value.filter(|_| own.fract().to_bits() == 0);
                    self.notes.add(&head, value.map_or(Value::Real(own), Value::Whole))?;
                }
            }
            kind::TRUTH => {
                let Some(own) = self.byte() else { return Ok(false) };
                if is_told {
                    self.notes.add(&head, Value::Whole(i64::from(own != 0)))?;
                }
            }
            kind::TEXT | kind::LONG_TEXT => {
                let own = if kind == kind::TEXT {
                    self.text()
                } else {
                    self.four().and_then(|own| self.take(usize::try_from(own).ok()?))
                };
                let Some(own) = own else { return Ok(false) };
                if is_told {
                    self.notes.text(&head, own, Letters::Utf8)?;
                }
            }
            kind::DATE => {
                // Milliseconds since the beginning of 1970, and a zone that is always 0.
                let (Some(own), Some(_)) = (self.number(), self.take(2)) else {
                    return Ok(false);
                };
                if let Some(own) = whole(own).filter(|_| is_told) {
                    let seconds = i64::try_from(own.wrapping_div(1000)).unwrap_or(i64::MAX);
                    let rest = u32::try_from(own.wrapping_rem(1000)).unwrap_or(0);
                    let nanoseconds = rest.saturating_mul(1_000_000);
                    self.notes.add(&head, Value::Time { seconds, nanoseconds })?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Values with names, up to one without that is the end.
    fn object(&mut self, place: Place<'a>, depth: u32) -> Result<bool, Error> {
        loop {
            let Some(name) = self.text() else { return Ok(false) };
            if name.is_empty() && self.rest.first() == Some(&kind::END) {
                return Ok(self.byte().is_some());
            }
            let place = match (place, name) {
                (Place::Film(_), b"keyframes") if depth == 0 => Place::Keys,
                (Place::Film(_), name) if depth == 0 => Place::Film(name),
                (Place::Keys, b"times") => Place::Times,
                (Place::Keys, b"filepositions") => Place::Places,
                _ => Place::Other,
            };
            if !self.value(place, depth.saturating_add(1))? {
                return Ok(false);
            }
        }
    }

    /// What it says of the film that others want to know.
    fn fact(&mut self, name: &str, own: f64) {
        let small = || whole(own).and_then(|own| u32::try_from(own).ok()).unwrap_or(0);
        match name {
            "width" => self.said.size.0 = small(),
            "height" => self.said.size.1 = small(),
            "duration" => {
                let long = whole(own * 1000.0).and_then(|own| i64::try_from(own).ok());
                self.said.long = long.filter(|own| *own > 0);
            }
            _ => {}
        }
    }

    /// A time to begin at, or where that is: they come in two lists.
    fn key(&mut self, place: Place<'_>, own: f64) -> Result<(), Error> {
        let number = match place {
            Place::Times => &mut self.times,
            Place::Places => &mut self.places,
            Place::Film(_) | Place::Keys | Place::Other => return Ok(()),
        };
        let at = *number;
        *number = number.saturating_add(1);
        let keys = &mut self.said.keys;
        if at == keys.len() {
            if at == keys.capacity() {
                let more = at.max(64);
                let bytes = more.saturating_mul(size_of::<(i64, u64)>());
                *self.room = self.room.checked_sub(bytes).ok_or(Error::TooLarge)?;
                keys.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)?;
            }
            keys.push((0, 0));
        }
        let Some(key) = keys.get_mut(at) else { return Ok(()) };
        if place == Place::Times {
            key.0 = whole(own * 1000.0).and_then(|own| i64::try_from(own).ok()).unwrap_or(0);
        } else {
            key.1 = whole(own).unwrap_or(0);
        }
        Ok(())
    }
}
