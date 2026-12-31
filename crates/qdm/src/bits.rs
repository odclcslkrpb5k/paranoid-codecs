//! Bits of a part of a packet, the first of a byte being its lowest.

use crate::tables::{Code, ESCAPE};

/// Reads numbers one after the other. A part has an end, but a number that begins before it can lie across it, in what follows. Behind the packet all bits
/// are 0. Who reads on nevertheless stays where he is, a byte behind the end.
#[derive(Clone, Debug)]
pub(crate) struct Bits<'a> {
    packet: &'a [u8],
    at: usize,
    end: usize,
}

impl<'a> Bits<'a> {
    /// A part of a packet, from a byte to another.
    pub(crate) fn new(packet: &'a [u8], from: usize, to: usize) -> Self {
        Self { packet, at: from.saturating_mul(8), end: to.saturating_mul(8) }
    }

    /// The next 16 bits, which stay to be read.
    fn next(&self) -> u16 {
        let mut three = [0u8; 4];
        for (to, own) in
            three.iter_mut().zip(self.packet.iter().skip(self.at.wrapping_shr(3))).take(3)
        {
            *to = *own;
        }
        let past = u32::try_from(self.at & 7).unwrap_or(0);
        let [low, high, ..] = u32::from_le_bytes(three).wrapping_shr(past).to_le_bytes();
        u16::from_le_bytes([low, high])
    }

    /// Goes on by some bits.
    fn skip(&mut self, bits: u8) {
        self.at = self.at.saturating_add(bits.into()).min(self.end.saturating_add(8));
    }

    /// A number of 0 to 15 bits.
    pub(crate) fn read(&mut self, bits: u8) -> u16 {
        let own = self.next() & 1u16.wrapping_shl(bits.into()).wrapping_sub(1);
        self.skip(bits);
        own
    }

    /// Whether something was read that lies behind the end.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.end
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) != 0
    }

    /// How many bits there are before the end.
    pub(crate) fn left(&self) -> usize {
        self.end.saturating_sub(self.at)
    }

    /// What a code says. (All codes are whole: some code always fits.)
    pub(crate) fn code(&mut self, codes: &[Code]) -> u8 {
        match self.plain(codes) {
            ESCAPE => self.escaped(),
            own => own,
        }
    }

    /// A number that has no code of its own: three bits say how many more bits it has than one.
    pub(crate) fn escaped(&mut self) -> u8 {
        let [bits, _] = self.read(3).to_le_bytes();
        let [own, _] = self.read(bits.wrapping_add(1)).to_le_bytes();
        own
    }

    /// The same, where [`ESCAPE`] is told as it is.
    pub(crate) fn plain(&mut self, codes: &[Code]) -> u8 {
        let next = self.next();
        let mut own = 0;
        for (bits, code, value) in codes {
            // (Codes have 1 to 16 bits.)
            let own_bits = u16::MAX.wrapping_shr(16u32.wrapping_sub((*bits).into()));
            if next & own_bits == *code {
                self.skip(*bits);
                own = *value;
                break;
            }
        }
        own
    }
}
