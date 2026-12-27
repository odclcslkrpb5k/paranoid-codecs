//! What a file says of a stream before its packets: how many channels there are, and which of its parts they are (RFC 7845, 5.1).

/// Where a channel's speaker is. They are in the order in which players and files have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Left,
    Right,
    Center,
    /// Low sounds only: the ".1" of 5.1.
    Low,
    BackLeft,
    BackRight,
    BackCenter,
    SideLeft,
    SideRight,
    /// It is not known where they are: the channels are counted from 0, in the order in which the stream has them.
    Further(u8),
}

/// Channels at the most.
const CHANNELS: usize = 255;
/// A channel with this number is silent.
const SILENT: u8 = 255;

/// Where the speakers of so many channels are, in the order of the stream (RFC 7845, 5.1.1.2).
fn places(count: usize) -> &'static [Place] {
    use Place::{BackCenter, BackLeft, BackRight, Center, Left, Low, Right, SideLeft, SideRight};
    match count {
        1 => &[Center],
        2 => &[Left, Right],
        3 => &[Left, Center, Right],
        4 => &[Left, Right, BackLeft, BackRight],
        5 => &[Left, Center, Right, BackLeft, BackRight],
        6 => &[Left, Center, Right, BackLeft, BackRight, Low],
        7 => &[Left, Center, Right, SideLeft, SideRight, BackCenter, Low],
        8 => &[Left, Center, Right, SideLeft, SideRight, BackLeft, BackRight, Low],
        _ => &[],
    }
}

/// Which channel of which stream is heard at a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Channel {
    pub(crate) place: Place,
    /// None is silent.
    pub(crate) from: Option<(usize, usize)>,
}

/// What a file says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Head {
    /// Samples at the start that are not to be heard.
    pub(crate) skipped: u16,
    /// By how much all is louder.
    pub(crate) loud: f32,
    /// How many streams there are, and how many of these, the first ones, have two channels.
    pub(crate) streams: usize,
    pub(crate) pairs: usize,
    channels: [Channel; CHANNELS],
    count: usize,
}

impl Head {
    /// Of one or two channels, and nothing else is known.
    pub(crate) fn plain(is_pair: bool) -> Self {
        let mut own = Self {
            skipped: 0,
            loud: 1.0,
            streams: 1,
            pairs: usize::from(is_pair),
            channels: [Channel { place: Place::Center, from: None }; CHANNELS],
            count: if is_pair { 2 } else { 1 },
        };
        own.set(&[0, 1], true);
        own
    }

    /// As in Ogg and Matroska, with its name; or as in MP4 (`dOps`), without.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let is_named = bytes.starts_with(b"OpusHead");
        let own = if is_named { bytes.get(8..)? } else { bytes };
        let ([version, count, s0, s1, _, _, _, _, l0, l1, family], rest) =
            own.split_first_chunk()?;
        // (Of a version only the upper half matters; MP4 has 0.)
        if version & 0xf0 != 0 {
            return None;
        }
        let two =
            |own: [u8; 2]| if is_named { u16::from_le_bytes(own) } else { u16::from_be_bytes(own) };
        let loud = f32::from(two([*l0, *l1]).cast_signed()) / 256.0;
        let mut own = Self::plain(*count == 2);
        own.skipped = two([*s0, *s1]);
        own.loud = 10f32.powf(loud / 20.0);
        own.count = usize::from(*count);
        match (family, count) {
            (0, 1 | 2) => return Some(own),
            (1, 1..=8) | (2 | 255, 1..) => {}
            _ => return None,
        }
        let ([streams, pairs], rest) = rest.split_first_chunk()?;
        (own.streams, own.pairs) = (usize::from(*streams), usize::from(*pairs));
        let parts = own.streams.saturating_add(own.pairs);
        let numbers = rest.get(..own.count)?;
        let is_known = |own: &u8| *own == SILENT || usize::from(*own) < parts;
        if own.pairs > own.streams
            || parts == 0
            || parts > CHANNELS
            || !numbers.iter().all(is_known)
        {
            return None;
        }
        own.set(numbers, *family == 1);
        Some(own)
    }

    /// Sets which channel is which part, and puts them into the order of players.
    fn set(&mut self, numbers: &[u8], has_places: bool) {
        let places = if has_places { places(self.count) } else { &[] };
        let own = self.channels.iter_mut().take(self.count).zip(numbers).zip(0..u8::MAX);
        for ((to, number), at) in own {
            let place = places.get(usize::from(at)).copied().unwrap_or(Place::Further(at));
            let number = usize::from(*number);
            let from = if number == usize::from(SILENT) {
                None
            } else if let Some(alone) = number.checked_sub(self.pairs.saturating_mul(2)) {
                Some((self.pairs.saturating_add(alone), 0))
            } else {
                Some((number >> 1, number & 1))
            };
            *to = Channel { place, from };
        }
        let own = self.channels.get_mut(..self.count).unwrap_or_default();
        own.sort_unstable_by_key(|own| own.place);
    }

    pub(crate) fn channels(&self) -> &[Channel] {
        self.channels.get(..self.count).unwrap_or_default()
    }
}
