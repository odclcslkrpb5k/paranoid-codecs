//! Filters for the code of processors: where a jump says how far it goes, they write where it goes to, which packs better.
//! Here that is undone.
//!
//! Adapted from `C/Bra.c`, `C/Bra86.c` and `C/Bcj2.c` of the LZMA SDK 26.00 by Igor Pavlov, which is in the public domain
//! (<https://7-zip.org/sdk.html>).

use crate::range::{Chance, EVEN, Range};
use crate::{Error, Limits, Meter, Unpacked, run};

/// The processor whose code it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Processor {
    /// Intel's, of 32 and 64 bits.
    X86,
    /// `PowerPC`, the highest byte first.
    PowerPc,
    /// Itanium.
    Ia64,
    /// ARM of 32 bits.
    Arm,
    /// ARM of 32 bits, with instructions of 16.
    ArmThumb,
    /// SPARC.
    Sparc,
    /// ARM of 64 bits.
    Arm64,
    /// RISC-V.
    RiscV,
}

impl Processor {
    /// The one with this number, as XZ and 7z have them.
    #[must_use]
    pub fn of(number: u64) -> Option<Self> {
        match number {
            4 => Some(Self::X86),
            5 => Some(Self::PowerPc),
            6 => Some(Self::Ia64),
            7 => Some(Self::Arm),
            8 => Some(Self::ArmThumb),
            9 => Some(Self::Sparc),
            10 => Some(Self::Arm64),
            11 => Some(Self::RiscV),
            _ => None,
        }
    }

    /// What the place where the code begins must be a multiple of.
    #[must_use]
    pub fn alignment(self) -> u32 {
        match self {
            Self::X86 => 1,
            Self::ArmThumb | Self::RiscV => 2,
            Self::PowerPc | Self::Arm | Self::Sparc | Self::Arm64 => 4,
            Self::Ia64 => 16,
        }
    }

    /// Undoes the filter, in place, for code that begins at `start`. It takes up to about 4 nanoseconds a byte.
    pub fn undo(self, start: u32, data: &mut [u8]) {
        match self {
            Self::X86 => x86(start, data),
            Self::PowerPc => words(start, data, |word, at| {
                let own = u32::from_be_bytes(word);
                (own & 0xFC00_0003 == 0x4800_0001)
                    .then(|| (own.wrapping_sub(at) & 0x03FF_FFFF | 0x4800_0000).to_be_bytes())
            }),
            Self::Ia64 => ia64(start, data),
            Self::Arm => words(start, data, |word, at| {
                let own = u32::from_le_bytes(word);
                // (From two instructions on.)
                let target = own.wrapping_sub(at.wrapping_add(8) / 4);
                (own / 0x0100_0000 == 0xEB)
                    .then(|| (target & 0x00FF_FFFF | 0xEB00_0000).to_le_bytes())
            }),
            Self::ArmThumb => arm_thumb(start, data),
            Self::Sparc => words(start, data, |word, at| {
                let own = u32::from_be_bytes(word);
                // A call whose first bits are all as the sign.
                if !matches!(own.wrapping_shr(22), 0b01_0000_0000 | 0b01_1111_1111) {
                    return None;
                }
                let target =
                    own.wrapping_mul(4).wrapping_add(0x0100_0000).wrapping_sub(at) & 0x01FF_FFFF;
                Some((target.wrapping_sub(0x0100_0000).wrapping_shr(2) | 0x4000_0000).to_be_bytes())
            }),
            Self::Arm64 => words(start, data, |word, at| {
                arm64(u32::from_le_bytes(word), at).map(u32::to_le_bytes)
            }),
            Self::RiscV => risc_v(start, data),
        }
    }
}

/// Undoes what is done to whole words, by the word and its place.
#[inline]
fn words(start: u32, data: &mut [u8], undo: impl Fn([u8; 4], u32) -> Option<[u8; 4]>) {
    let mut at = start;
    for word in data.as_chunks_mut::<4>().0 {
        if let Some(own) = undo(*word, at) {
            *word = own;
        }
        at = at.wrapping_add(4);
    }
}

fn arm64(own: u32, at: u32) -> Option<u32> {
    /// The highest of 21 bits.
    const SIGN: u32 = 1 << 20;

    // A call, in words.
    if own & 0xFC00_0000 == 0x9400_0000 {
        return Some(own.wrapping_sub(at / 4) & 0x03FF_FFFF | 0x9400_0000);
    }
    // The address of a page of 4 KB, in 21 bits of which the lowest two are at the top, and only within 512 MB.
    let less = own.wrapping_sub(0x9000_0000);
    if less & 0x9F00_0000 != 0 {
        return None;
    }
    let less = less.wrapping_add(SIGN);
    if less & 0x00E0_0000 != 0 {
        return None;
    }
    let page =
        (less & 0xFFFF_FFE0 | less.wrapping_shr(26)).wrapping_sub(at.wrapping_shr(9) & 0xFFFF_FFF8);
    let high = (page & 0x001F_FFFF).wrapping_sub(SIGN) & 0x00FF_FFE0;
    Some(less & 0x1F | 0x9000_0000 | page.wrapping_shl(26) | high)
}

fn get<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..)?.first_chunk().copied()
}

fn set<const N: usize>(data: &mut [u8], at: usize, own: [u8; N]) {
    if let Some(to) = data.get_mut(at..).and_then(<[u8]>::first_chunk_mut) {
        *to = own;
    }
}

/// The low 32 bits of a place.
fn place(start: u32, at: usize) -> u32 {
    let [a, b, c, d, ..] = at.to_le_bytes();
    start.wrapping_add(u32::from_le_bytes([a, b, c, d]))
}

fn arm_thumb(start: u32, data: &mut [u8]) {
    let mut at = 0usize;
    while let (Some(first), Some(second)) = (get::<2>(data, at), get::<2>(data, at.wrapping_add(2)))
    {
        let (first, second) = (u16::from_le_bytes(first), u16::from_le_bytes(second));
        if first & 0xF800 != 0xF000 || second & 0xF800 != 0xF800 {
            at = at.wrapping_add(2);
            continue;
        }
        let target = u32::from(first & 0x7FF).wrapping_shl(11) | u32::from(second & 0x7FF);
        let target = target.wrapping_sub(place(start, at).wrapping_add(4) / 2);
        // (22 bits, moved up by 5: then the upper 11 are in the two high bytes, and the lower 11 in the two low ones.)
        let [a, b, c, d] = target.wrapping_mul(32).to_le_bytes();
        let high = u16::from_le_bytes([c, d]) & 0x7FF | 0xF000;
        let low = u16::from_le_bytes([a, b]).wrapping_shr(5) | 0xF800;
        set(data, at, high.to_le_bytes());
        set(data, at.wrapping_add(2), low.to_le_bytes());
        at = at.wrapping_add(4);
    }
}

fn ia64(start: u32, data: &mut [u8]) {
    /// For each kind of a bundle, in two bits: the first of its three instructions that may be a jump, or 0.
    const KINDS: u32 = 0x334B_0000;
    /// The bits of a target, one higher than in the instruction: 20, and the sign above three others.
    const TARGET: u32 = 0x011F_FFFF;
    let mut at = start / 8;
    for bundle in data.as_chunks_mut::<16>().0 {
        let [kind, ..] = *bundle;
        let first = KINDS.wrapping_shr(u32::from(kind & 0x1E)) % 4;
        for (slot, from) in [(1u32, 1usize), (2, 6), (3, 11)] {
            if first == 0 || slot < first {
                continue;
            }
            let (Some(head), Some(own)) =
                (get::<2>(bundle, from), get::<4>(bundle, from.wrapping_add(1)))
            else {
                continue;
            };
            let own = u32::from_le_bytes(own).wrapping_shr(slot);
            let is_call = u32::from(u16::from_le_bytes(head)).wrapping_shr(slot) & 0xE0 == 0
                && own & 0x1E00_0000 == 0x0A00_0000;
            if !is_call {
                continue;
            }
            let target = (own & TARGET).wrapping_sub(at | 0xFFC0_0000) & !0x00C0_0000;
            let target = target.wrapping_add(0x00E0_0000) & TARGET;
            set(
                bundle,
                from.wrapping_add(1),
                (own & !TARGET | target).wrapping_shl(slot).to_le_bytes(),
            );
        }
        at = at.wrapping_add(2);
    }
}

fn risc_v(start: u32, data: &mut [u8]) {
    let end = (data.len() & !1).saturating_sub(6);
    let mut at = 0usize;
    while at < end {
        let Some(first) = get::<4>(data, at) else { return };
        let [a, b, c, d] = first;
        let own = u32::from_le_bytes(first);
        // (One more than the low half, in which 0x6F and 0xEF, 0x17 and 0x97 have become zeros but for one bit.)
        let kind = u32::from(u16::from_le_bytes([a, b]) ^ 0x10).wrapping_add(1);
        if kind & 0x77 != 0 {
            at = at.wrapping_add(2);
            continue;
        }
        if kind & 8 == 0 {
            // JAL, to register 1 or 5.
            if kind.wrapping_sub(0x100) & 0xD80 != 0 {
                at = at.wrapping_add(2);
                continue;
            }
            let target = u32::from(d).wrapping_mul(2)
                | u32::from(c).wrapping_shl(9)
                | u32::from(b & 0xF0).wrapping_shl(13);
            let target = target.wrapping_sub(place(start, at));
            let out = own & 0xFFF
                | target.wrapping_shl(11) & 0x8000_0000
                | target.wrapping_shl(20) & 0x7FE0_0000
                | target.wrapping_shl(9) & 0x0010_0000
                | target & 0x000F_F000;
            set(data, at, out.to_le_bytes());
            at = at.wrapping_add(4);
            continue;
        }
        // AUIPC, and the instruction behind it.
        let Some(next) = get::<4>(data, at.wrapping_add(4)) else { return };
        let (first, second) = if kind & 0xE80 == 0 {
            // For register 0 or 2, which no program has: one that was changed, whose register is at the top.
            let register = own.wrapping_shr(27);
            if kind.wrapping_sub(0x3108).wrapping_shl(18) >= register & 0x1D {
                at = at.wrapping_add(4);
                continue;
            }
            let target = u32::from_be_bytes(next).wrapping_sub(place(start, at));
            let first = register
                .wrapping_shl(7)
                .wrapping_add(0x17)
                .wrapping_add(target.wrapping_add(0x800) & 0xFFFF_F000);
            (first, own.wrapping_shr(12) | target.wrapping_shl(20))
        } else {
            let next = u32::from_le_bytes(next);
            if (next.wrapping_sub(3) ^ kind.wrapping_shl(8)) & 0x000F_8003 != 0 {
                at = at.wrapping_add(6);
                continue;
            }
            (next.wrapping_shl(12) | 0x117, own & 0xFFFF_F000 | next.wrapping_shr(20))
        };
        set(data, at, first.to_le_bytes());
        set(data, at.wrapping_add(4), second.to_le_bytes());
        at = at.wrapping_add(8);
    }
}

/// Whether the highest byte of a distance is as those of near ones are.
fn is_near(byte: u8) -> bool {
    byte == 0 || byte == 0xFF
}

/// (The order of steps is that of the older `Bra86.c`, which says the same as the one of today with fewer jumps.)
fn x86(start: u32, data: &mut [u8]) {
    let end = data.len().saturating_sub(4);
    // For each of the last three bytes, the nearest lowest, whether it was a 0xE8 or 0xE9 that was not changed.
    let (mut before, mut at) = (0u8, 0usize);
    while at < end {
        let Some([code, own @ ..]) = get::<5>(data, at) else { return };
        if code & 0xFE != 0xE8 {
            before = before.wrapping_mul(2) & 7;
            at = at.wrapping_add(1);
            continue;
        }
        // How many bytes of the distance the one before would reach into, if it were a jump.
        let reach = match before {
            0 => 0u32,
            1 => 1,
            2 => 2,
            4 => 3,
            _ => 4,
        };
        let [a, b, c, top] = own;
        let doubt = match reach {
            0 => false,
            1 => is_near(c),
            2 => is_near(b),
            3 => is_near(a),
            _ => true,
        };
        before = before.wrapping_mul(2) & 7;
        if doubt || !is_near(top) {
            before |= 1;
            at = at.wrapping_add(1);
            continue;
        }
        let from = place(start, at).wrapping_add(5);
        let mut target = u32::from_le_bytes(own).wrapping_sub(from);
        if reach > 0 {
            let bits = 32u32.wrapping_sub(reach.wrapping_mul(8));
            let [byte, ..] = target.wrapping_shr(bits.wrapping_sub(8)).to_le_bytes();
            if is_near(byte) {
                target = (target ^ 1u32.wrapping_shl(bits).wrapping_sub(1)).wrapping_sub(from);
            }
        }
        let [a, b, c, top] = target.to_le_bytes();
        set(data, at.wrapping_add(1), [a, b, c, if top % 2 == 1 { 0xFF } else { 0 }]);
        before = 0;
        at = at.wrapping_add(5);
    }
}

/// Units for a byte of BCJ2, and for a jump.
const BYTE_WORK: u64 = 4;
const JUMP_WORK: u64 = 20;
/// How many bytes are counted at once.
const PIECE: usize = 4096;

/// The four parts that BCJ2 makes of the code of Intel's processors.
#[derive(Debug, Clone, Copy)]
pub struct Bcj2<'a> {
    /// All but the targets.
    pub main: &'a [u8],
    /// The targets of calls, the highest byte first.
    pub calls: &'a [u8],
    /// Those of jumps.
    pub jumps: &'a [u8],
    /// Which of them were taken out, packed.
    pub which: &'a [u8],
}

/// Puts the four parts together again, `size` bytes of them.
#[must_use]
pub fn unpack_bcj2(parts: Bcj2<'_>, size: u64, limits: Limits) -> Unpacked {
    run(limits, |out, meter| bcj2(parts, size, out, meter))
}

fn bcj2(
    parts: Bcj2<'_>,
    size: u64,
    out: &mut paranoid_window::Out,
    meter: &mut Meter,
) -> Result<(), Error> {
    let Bcj2 { main, calls, jumps, which } = parts;
    let (mut calls, mut jumps) = (calls.as_chunks::<4>().0.iter(), jumps.as_chunks::<4>().0.iter());
    let bad = Error::Damaged("the parts of BCJ2");
    let mut range = Range::new(which).ok_or(bad)?;
    // One for what follows 0x0F, one for 0xE9, and one for 0xE8 with each byte before it.
    let (mut of_far, mut of_jump, mut of_call): (Chance, Chance, [Chance; 256]) =
        (EVEN, EVEN, [EVEN; 256]);
    let (mut before, mut at) = (0u8, 0u32);
    let mut left = usize::try_from(size).map_err(|_e| Error::Limit)?;
    for piece in main.chunks(PIECE) {
        meter.spend(piece.len(), BYTE_WORK)?;
        out.begin_block(piece.len().saturating_mul(5).min(left))?;
        let begin = out.len();
        for &byte in piece {
            out.push_byte(byte)?;
            at = at.wrapping_add(1);
            let last = std::mem::replace(&mut before, byte);
            let chance = match byte {
                0xE8 => of_call.get_mut(usize::from(last)),
                0xE9 => Some(&mut of_jump),
                0x80..=0x8F if last == 0x0F => Some(&mut of_far),
                _ => None,
            };
            let Some(chance) = chance else { continue };
            if !range.bit(chance) {
                continue;
            }
            meter.spend(1, JUMP_WORK)?;
            let target = if byte == 0xE8 { calls.next() } else { jumps.next() };
            at = at.wrapping_add(4);
            let own = u32::from_be_bytes(*target.ok_or(bad)?).wrapping_sub(at).to_le_bytes();
            out.push(&own)?;
            [_, _, _, before] = own;
        }
        left = left.saturating_sub(out.len().saturating_sub(begin));
    }
    // (All must have been used: the four parts are as long together as what they are made of, but for the last.)
    if left == 0 && range.is_done() { Ok(()) } else { Err(bad) }
}
