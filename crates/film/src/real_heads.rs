//! What lies in `RealMedia`: the heads of its packets and of the pieces of pictures in them, what sets up its codecs, and how sound is put in order that
//! was spread over many packets, so that one that is lost is heard less. (Nobody published it all; this is what `FFmpeg` 8 reads.)

use crate::boxes::{eight, four, two};
use crate::{Error, Sound};

/// What a packet of the file begins with: its version, its length, its track, its time; and in the later version two bytes for the rules
/// of a server, where the first has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Packet {
    /// The track's number; above that, which of several forms of the track that a server could choose from.
    pub(crate) id: u32,
    /// Milliseconds.
    pub(crate) time: u32,
    /// So long is it, and its head.
    pub(crate) size: usize,
    pub(crate) head: usize,
    pub(crate) begins: bool,
}

/// The longest head of a packet.
pub(crate) const PACKET: usize = 13;

impl Packet {
    pub(crate) fn new(own: &[u8]) -> Option<Self> {
        let version = two(own, 0)?;
        let size = usize::from(two(own, 2)?);
        let head = match version {
            0 => 12,
            1 => PACKET,
            _ => return None,
        };
        let last = *own.get(head.checked_sub(1)?)?;
        // (The number of a group, times two: the first is what there is without others.)
        let group = if version == 0 { u32::from(*own.get(10)?).wrapping_shr(1) } else { 0 };
        (size >= head).then_some(Self {
            id: u32::from(two(own, 4)?) | group.saturating_sub(1).wrapping_shl(16),
            time: four(own, 6)?,
            size,
            head,
            begins: last & 2 != 0,
        })
    }
}

/// What a packet has of pictures: a whole one or a part of one, and then maybe more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) form: Form,
    /// How long its head is, and how many bytes of the picture follow.
    pub(crate) skip: usize,
    pub(crate) size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// A whole picture; with a time, if it is one of several in a packet.
    Whole(Option<u32>),
    /// One of the pieces of a picture that has so many bytes, and a number; whether it is the first, and the last.
    Part { all: u32, number: u8, is_first: bool, is_last: bool },
}

/// A number of 14 bits, or of 30: and where the next thing begins.
fn number(own: &[u8], at: usize) -> Option<(u32, usize)> {
    let short = u32::from(two(own, at)? & 0x7FFF);
    if short >= 0x4000 {
        return Some((short.wrapping_sub(0x4000), at.checked_add(2)?));
    }
    Some((four(own, at)? & 0x3FFF_FFFF, at.checked_add(4)?))
}

impl Piece {
    /// From the first bytes of what is left in a packet, which is so many. `None` if that makes no sense.
    pub(crate) fn new(own: &[u8], left: usize) -> Option<Self> {
        let form = own.first()?.wrapping_shr(6);
        if form == 1 {
            // (After a number of its own, all that is left.)
            let size = left.checked_sub(2).filter(|own| *own > 0)?;
            return Some(Self { form: Form::Whole(None), skip: 2, size });
        }
        let is_whole = form == 3;
        let turn = own.get(1)? & 0x7F;
        let (all, at) = number(own, if is_whole { 1 } else { 2 })?;
        let (other, at) = number(own, at)?;
        let number = *own.get(at)?;
        let skip = at.checked_add(1)?;
        let left = left.checked_sub(skip)?;
        let long = |own: u32| usize::try_from(own).unwrap_or(usize::MAX);
        let form = if is_whole {
            (long(all) <= left).then_some(())?;
            Form::Whole(Some(other))
        } else {
            Form::Part { all, number, is_first: turn == 1, is_last: form == 2 }
        };
        let size = match form {
            Form::Whole(_) => long(all),
            // (The last one says how long it is, as more may follow; others say where in the picture they are.)
            Form::Part { is_last: true, .. } => left.min(long(other)),
            Form::Part { .. } => left,
        };
        (size > 0).then_some(Self { form, skip, size })
    }
}

/// What a stream of pictures says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pictures {
    pub(crate) codec: [u8; 4],
    pub(crate) size: (u32, u32),
}

impl Pictures {
    pub(crate) fn new(own: &[u8]) -> Option<Self> {
        (own.get(4..8)? == b"VIDO").then_some(())?;
        let codec = *own.get(8..)?.first_chunk()?;
        // (The second is another name of the first.)
        let codec = if codec == *b"RVTR" { *b"RV20" } else { codec };
        Some(Self { codec, size: (two(own, 12)?.into(), two(own, 14)?.into()) })
    }

    /// What a picture says of its kind, by its first bytes: up to 1 it is made of itself alone, and 3 is one that later ones are stored before. (What
    /// packets say of that is not true of all.) And when it is shown, of the codecs that say so, in a few bits that begin again every eight seconds. (`FFmpeg`
    /// takes those of `RealVideo` 2 for fours of a thousandth of a second, but then pictures are shown before others that were shown before them. Its first version tells it
    /// otherwise, but has no pictures that are shown before others.)
    pub(crate) fn turn(codec: [u8; 4], own: &[u8]) -> Option<(u32, Option<u32>)> {
        let bits = four(own, 0)?;
        let (kind, time) = match &codec {
            b"RV10" => (bits.wrapping_shr(29) & 2, None),
            b"RV20" => (bits.wrapping_shr(30), Some(bits.wrapping_shr(10) & TURN)),
            b"RV30" => (bits.wrapping_shr(27), Some(bits.wrapping_shr(7) & TURN)),
            b"RV40" => (bits.wrapping_shr(29), Some(bits.wrapping_shr(6) & TURN)),
            _ => return None,
        };
        Some((kind & 3, time))
    }
}

/// The bits that a picture has of its time.
pub(crate) const TURN: u32 = 0x1FFF;

/// How sound was put into packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// Each packet is a sample.
    Plain,
    /// Each has some, whose lengths it says first.
    Several,
    /// So many packets of so many bytes belong together.
    Woven { by: Weave, rows: u16, row: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Weave {
    /// `Int4`: a packet has every n-th of the pieces of this length.
    Fourth(u16),
    /// `genr`: the same, with those of the even packets before those of the odd ones.
    Halves(u16),
    /// `sipr`: they are in order, but 38 pairs of their 96 parts have changed places.
    Swapped,
}

/// The parts of Sipro's sound that have each other's place. Measured: a file whose parts are all different, and what `FFmpeg` 8.0.1 makes of it.
const SWAPS: [(u8, u8); 38] = [
    (0, 63),
    (1, 22),
    (2, 44),
    (3, 90),
    (5, 81),
    (7, 31),
    (8, 86),
    (9, 58),
    (10, 36),
    (12, 68),
    (13, 39),
    (14, 73),
    (15, 53),
    (16, 69),
    (17, 57),
    (19, 88),
    (20, 34),
    (21, 71),
    (24, 46),
    (25, 94),
    (26, 54),
    (28, 75),
    (29, 50),
    (32, 70),
    (33, 92),
    (35, 74),
    (38, 85),
    (40, 56),
    (42, 87),
    (43, 65),
    (45, 59),
    (48, 79),
    (49, 93),
    (51, 89),
    (55, 95),
    (61, 76),
    (67, 83),
    (77, 80),
];

/// So many parts Sipro's sound has that is put together.
const PARTS: usize = 96;

impl Order {
    /// How many packets belong together, and how many bytes are used of each. (All of them, where that is not said.)
    pub(crate) fn rows(self) -> (usize, usize) {
        match self {
            Self::Plain | Self::Several => (1, usize::MAX),
            Self::Woven { rows, row, .. } => (rows.into(), row.into()),
        }
    }

    /// The bytes that belong together, if they do.
    pub(crate) fn all(self) -> usize {
        let (rows, row) = self.rows();
        rows.saturating_mul(row)
    }

    /// Puts one packet, by its number, into its places of all that belong together.
    pub(crate) fn put(self, number: usize, own: &[u8], to: &mut [u8]) {
        let Self::Woven { by, rows, .. } = self else { return };
        let (rows, row) = (usize::from(rows), self.rows().1);
        let (step, first, size) = match by {
            Weave::Fourth(size) => {
                let size = usize::from(size);
                (row.saturating_mul(2), number.saturating_mul(size), size)
            }
            Weave::Halves(size) => {
                let size = usize::from(size);
                let after = if number % 2 == 1 { rows.div_ceil(2) } else { 0 };
                let place = number.wrapping_div(2).saturating_add(after);
                (rows.saturating_mul(size), place.saturating_mul(size), size)
            }
            Weave::Swapped => (usize::MAX, number.saturating_mul(row), row),
        };
        let mut at = first;
        for own in own.chunks(size.max(1)) {
            let Some(to) = to.get_mut(at..) else { return };
            for (to, own) in to.iter_mut().zip(own) {
                *to = *own;
            }
            at = at.saturating_add(step);
        }
    }

    /// What is to be done once all of them are there.
    pub(crate) fn finish(self, to: &mut [u8]) {
        if !matches!(self, Self::Woven { by: Weave::Swapped, .. }) {
            return;
        }
        // (Parts are counted in halves of a byte.)
        let part = to.len().saturating_mul(2).wrapping_div(PARTS);
        let half = |to: &[u8], at: usize| {
            let own = to.get(at.wrapping_div(2)).copied().unwrap_or(0);
            if at.is_multiple_of(2) { own & 15 } else { own.wrapping_shr(4) }
        };
        let set = |to: &mut [u8], at: usize, own: u8| {
            if let Some(to) = to.get_mut(at.wrapping_div(2)) {
                *to = if at.is_multiple_of(2) {
                    *to & 0xF0 | own
                } else {
                    *to & 15 | own.wrapping_shl(4)
                };
            }
        };
        for (one, other) in SWAPS {
            for at in 0..part {
                let place = |own: u8| usize::from(own).saturating_mul(part).saturating_add(at);
                let (one, other) = (place(one), place(other));
                let (first, second) = (half(to, one), half(to, other));
                set(to, one, second);
                set(to, other, first);
            }
        }
    }
}

/// What a stream of sound says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Voice {
    pub(crate) codec: [u8; 4],
    pub(crate) sound: Sound,
    pub(crate) order: Order,
    /// So many bytes are decoded at once, to so many samples of each channel: 0 where that is not known.
    pub(crate) frame: (u32, u32),
    /// Where what sets up the codec begins, and how long it is.
    pub(crate) setup: (usize, usize),
    /// Where the four texts begin that a file of sound alone has after that.
    pub(crate) texts: usize,
}

/// Of Sipro's four kinds: bytes of a frame, and samples.
const SIPRO: [(u32, u32); 4] = [(29, 288), (19, 144), (37, 480), (20, 160)];

/// More bytes than this do not belong together in any file: a megabyte is a minute of the best sound that there is.
const MOST: usize = 1 << 20;

/// Where the next text ends that has its length before it, in one byte; and where it begins.
pub(crate) fn text(own: &[u8], at: usize) -> Option<(usize, usize)> {
    let from = at.checked_add(1)?;
    Some((from, from.checked_add(usize::from(*own.get(at)?))?))
}

impl Voice {
    /// From what begins with `.ra` and a byte that is none. `None` if it makes no sense, or nothing here knows the order of its packets.
    pub(crate) fn new(own: &[u8]) -> Option<Self> {
        if own.starts_with(b"LSD:") {
            let sound = Sound { channels: two(own, 8)?.into(), rate: four(own, 12)?, bits: 0 };
            return Some(Self {
                codec: *b"ralf",
                sound,
                order: Order::Plain,
                frame: (0, 0),
                setup: (0, own.len()),
                texts: own.len(),
            });
        }
        own.starts_with(b".ra\xFD").then_some(())?;
        let version = two(own, 4)?;
        if version == 3 {
            return Some(Self {
                codec: *b"14_4",
                sound: Sound { channels: 1, rate: 8000, bits: 0 },
                order: Order::Plain,
                frame: (20, 160),
                setup: (0, 0),
                texts: 22,
            });
        }
        matches!(version, 4 | 5).then_some(())?;
        let is_fifth = version == 5;
        let kind = two(own, 22)?;
        let (part, rows, row) = (four(own, 24)?, two(own, 40)?, two(own, 42)?);
        let piece = two(own, 44)?;
        let at = if is_fifth { 54usize } else { 48 };
        let sound = Sound {
            rate: two(own, at)?.into(),
            channels: two(own, at.checked_add(6)?)?.into(),
            bits: 0,
        };
        let at = at.checked_add(8)?;
        let four_at = |at: usize| own.get(at..)?.first_chunk::<4>().copied();
        let (order, name, at) = if is_fifth {
            (four_at(at)?, four_at(at.checked_add(4)?)?, at.checked_add(8)?)
        } else {
            let (from, to) = text(own, at)?;
            let (then, end) = text(own, to)?;
            (four_at(from)?, four_at(then)?, end)
        };
        let part = u16::try_from(part).ok();
        let order = match &order {
            b"Int0" => Order::Plain,
            b"vbrs" | b"vbrf" => Order::Several,
            b"Int4" => {
                // (Together they fill it just so.)
                let part = part.filter(|own| *own > 0)?;
                let all = u32::from(part).checked_mul(rows.into())?;
                (rows > 1 && all == u32::from(row).checked_mul(2)?).then_some(())?;
                Order::Woven { by: Weave::Fourth(part), rows, row }
            }
            b"genr" => {
                (row.checked_rem(piece)? == 0).then_some(())?;
                Order::Woven { by: Weave::Halves(piece), rows, row }
            }
            b"sipr" => Order::Woven { by: Weave::Swapped, rows, row },
            _ => return None,
        };
        if matches!(order, Order::Woven { .. }) {
            (1..=MOST).contains(&order.all()).then_some(())?;
        }
        // (Three bytes that nobody knows, and one more in the later version.)
        let length = at.checked_add(if is_fifth { 4 } else { 3 })?;
        let from = length.checked_add(4)?;
        let size = four(own, length).and_then(|own| usize::try_from(own).ok()).unwrap_or(0);
        let mut setup = (from, size);
        let codec = match &name {
            b"dnet" => *b"ac-3",
            b"lpcJ" => *b"14_4",
            b"raac" | b"racp" => {
                // (With a byte before it.)
                setup = (from.checked_add(1)?, size.saturating_sub(1));
                *b"mp4a"
            }
            _ => name,
        };
        let frame = match &codec {
            b"14_4" => (20, 160),
            b"28_8" => (part?.into(), 160),
            b"sipr" => *SIPRO.get(usize::from(kind))?,
            b"cook" => {
                // (So many samples it says, of all channels.)
                let all = two(own, from.checked_add(4)?).unwrap_or(0);
                (piece.into(), u32::from(all).checked_div(sound.channels).unwrap_or(0))
            }
            b"atrc" => (piece.into(), 1024),
            _ => (0, 0),
        };
        Some(Self { codec, sound, order, frame, setup, texts: at.checked_add(3)? })
    }
}

/// Where decoding can begin: in the list that each stream may have at the end of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct List {
    pub(crate) id: u32,
    pub(crate) count: u32,
    /// How long an entry is, and the head.
    pub(crate) entry: usize,
    pub(crate) head: usize,
    /// Where the next one begins.
    pub(crate) next: u64,
}

impl List {
    /// The longest head.
    pub(crate) const HEAD: usize = 24;

    pub(crate) fn new(own: &[u8]) -> Option<Self> {
        own.starts_with(b"INDX").then_some(())?;
        let (is_wide, entry, head) = match two(own, 8)? {
            0 => (false, 14, 20),
            2 => (true, 18, 24),
            _ => return None,
        };
        let next = if is_wide { eight(own, 16)? } else { four(own, 16)?.into() };
        Some(Self { id: two(own, 14)?.into(), count: four(own, 10)?, entry, head, next })
    }

    /// When, and where.
    pub(crate) fn entry(&self, own: &[u8]) -> Option<(i64, u64)> {
        let at = if self.entry == 18 { eight(own, 6)? } else { four(own, 6)?.into() };
        Some((four(own, 2)?.into(), at))
    }
}

/// Goes through the packets of a track that belong to one sample: `within` is how many bytes are left in the first, if it is not whole.
pub(crate) fn packets(
    own: &[u8],
    id: u32,
    within: Option<usize>,
    each: &mut dyn FnMut(&[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut rest = own;
    if let Some(first) = within {
        each(rest.get(..first).unwrap_or(rest))?;
        rest = rest.get(first..).unwrap_or_default();
    }
    while let Some(head) = Packet::new(rest) {
        if head.id == id {
            let end = head.size.min(rest.len());
            each(rest.get(head.head..end).unwrap_or_default())?;
        }
        rest = rest.get(head.size..).unwrap_or_default();
    }
    Ok(())
}
