//! How the bytes of a stream are stored: as films have them, turned round in pairs, or with room for only 14 bits in 16, as discs and WAV
//! files have them (5.3).

use crate::OutOfMemory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Plain,
    Turned,
    Short,
    ShortTurned,
}

/// What a core begins with in each form, and what a part without one does as films have it.
const STARTS: [([u8; 4], Form); 5] = [
    ([0x7F, 0xFE, 0x80, 0x01], Form::Plain),
    ([0x64, 0x58, 0x20, 0x25], Form::Plain),
    ([0xFE, 0x7F, 0x01, 0x80], Form::Turned),
    ([0x1F, 0xFF, 0xE8, 0x00], Form::Short),
    ([0xFF, 0x1F, 0x00, 0xE8], Form::ShortTurned),
];

impl Form {
    /// The form of what begins here, if something does.
    pub(crate) fn of(data: &[u8]) -> Option<Self> {
        let first = data.first_chunk::<4>()?;
        STARTS.iter().find(|own| own.0 == *first).map(|own| own.1)
    }

    /// Whether something can begin with a byte.
    pub(crate) fn can_begin(own: u8) -> bool {
        STARTS.iter().any(|(start, _)| start[0] == own)
    }

    fn is_turned(self) -> bool {
        matches!(self, Self::Turned | Self::ShortTurned)
    }

    /// Bits of 16 that count.
    fn bits(self) -> u32 {
        if matches!(self, Self::Short | Self::ShortTurned) { 14 } else { 16 }
    }

    /// How many bytes so many of the stream take.
    pub(crate) fn given(self, size: usize) -> usize {
        match self {
            Self::Plain => size,
            Self::Turned => size.saturating_add(1) & !1,
            Self::Short | Self::ShortTurned => {
                size.saturating_mul(8).div_ceil(14).saturating_mul(2)
            }
        }
    }

    /// The bytes as films have them, as far as there is room.
    pub(crate) fn write(self, data: &[u8], to: &mut [u8]) {
        let mut to = to.iter_mut();
        let (mut all, mut count) = (0u32, 0u32);
        let bits = self.bits();
        for own in data.as_chunks::<2>().0 {
            let own =
                if self.is_turned() { u16::from_le_bytes(*own) } else { u16::from_be_bytes(*own) };
            let own = u32::from(own) & 1u32.wrapping_shl(bits).wrapping_sub(1);
            all = all.wrapping_shl(bits) | own;
            count = count.wrapping_add(bits);
            while count >= 8 {
                count = count.wrapping_sub(8);
                let [.., own] = all.wrapping_shr(count).to_be_bytes();
                let Some(to) = to.next() else { return };
                *to = own;
            }
        }
    }

    /// Makes a frame as films have it, if it is not.
    pub(crate) fn plain(self, data: &[u8], to: &mut Vec<u8>) -> Result<bool, OutOfMemory> {
        if self == Self::Plain {
            return Ok(false);
        }
        to.clear();
        crate::grow(to, data.len(), 0)?;
        self.write(data, to);
        Ok(true)
    }
}
