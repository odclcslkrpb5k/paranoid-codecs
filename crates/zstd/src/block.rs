//! Packed blocks (RFC 8878, 3.1.1.3): literals, and sequences that say where they go and what is copied between them.

use crate::bits::Back;
use crate::fse::{MAX_STATES, Often};
use crate::huffman::Codes;
use crate::{Error, MAX_BLOCK, Meter};
use paranoid_window::Out;

/// How many bits follow each code for a number of literals (Table 16). Each code begins where the one before it ends.
const LITERAL_BITS: [u8; 36] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11,
    12, 13, 14, 15, 16,
];
/// How many bits follow each code for the length of a copy (Table 17).
const COPY_BITS: [u8; 53] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
];
/// The shortest copy.
const SHORTEST: u32 = 3;
/// The most bits that follow a code for how far back a copy is from: as many as there are in the program of the format's authors.
const MAX_FAR: u8 = 31;
/// How often each code comes if it is not said: for literals, copies, and how far back (3.1.1.3.2.2).
const GIVEN_LITERALS: [i8; 36] = [
    4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1,
    -1, -1, -1, -1,
];
const GIVEN_COPIES: [i8; 53] = [
    1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
];
const GIVEN_FAR: [i8; 29] =
    [1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1];

/// Units for a table of codes of literals.
const CODES_WORK: u64 = 6000;
/// Units for a table of states.
const STATES_WORK: u64 = 3000;
/// Units for a sequence.
const SEQUENCE_WORK: u64 = 12;
/// Units for a literal that is packed.
const LITERAL_WORK: u64 = 2;

/// What is wrong with a table of sequences.
const BAD_TABLE: Error = Error::Damaged("a table of states");
/// What is wrong with sequences.
const BAD_SEQUENCES: Error = Error::Damaged("the sequences of a block");
/// What is wrong with literals.
const BAD_LITERALS: Error = Error::Damaged("the literals of a block");

/// What one of the three kinds of numbers in a sequence is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Literals,
    Copies,
    Far,
}

/// A state of one of the three: the number that it stands for, and how the next state is found.
#[derive(Debug, Clone, Copy, Default)]
struct Step {
    /// The smallest number of the code.
    base: u32,
    /// How many bits are added to it.
    bits: u8,
    next_bits: u8,
    next_base: u16,
}

/// The states of one of the three.
#[derive(Debug)]
struct Steps {
    all: [Step; MAX_STATES],
    log: u32,
    /// Whether it was ever told.
    is_known: bool,
}

/// The smallest number of a code, and how many bits follow it; None if there is no such code.
fn code(what: What, symbol: u8) -> Option<(u32, u8)> {
    let (bits, first): (&[u8], _) = match what {
        What::Literals => (&LITERAL_BITS, 0),
        What::Copies => (&COPY_BITS, SHORTEST),
        What::Far if symbol > MAX_FAR => return None,
        What::Far => return Some((1u32.wrapping_shl(symbol.into()), symbol)),
    };
    let own = *bits.get(usize::from(symbol))?;
    let before = bits.iter().take(symbol.into());
    Some((before.fold(first, |sum, &bits| sum.wrapping_add(1u32.wrapping_shl(bits.into()))), own))
}

impl Steps {
    const NONE: Self = Self {
        all: [Step { base: 0, bits: 0, next_bits: 0, next_base: 0 }; MAX_STATES],
        log: 0,
        is_known: false,
    };

    fn set(&mut self, what: What, often: &Often) -> Result<(), Error> {
        let table = often.table();
        // (The codes of symbols are found once each, as they are added up.)
        let mut known = [None; 256];
        for (to, symbol) in known.iter_mut().zip(0..=u8::MAX) {
            *to = code(what, symbol);
        }
        for (to, state) in self.all.iter_mut().zip(table.iter().take(often.states())) {
            let (base, bits) =
                known.get(usize::from(state.symbol)).copied().flatten().ok_or(BAD_TABLE)?;
            *to = Step { base, bits, next_bits: state.bits, next_base: state.base };
        }
        (self.log, self.is_known) = (often.log(), true);
        Ok(())
    }

    /// Takes what a block says of it from the front of `data`, in the way `mode` says.
    fn read(
        &mut self,
        what: What,
        mode: u8,
        data: &mut &[u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let (given, given_log, max_log, symbols): (&[i8], _, _, _) = match what {
            What::Literals => (&GIVEN_LITERALS, 6, 9, 36),
            What::Copies => (&GIVEN_COPIES, 6, 9, 53),
            What::Far => (&GIVEN_FAR, 5, 8, 32),
        };
        match mode {
            0 => {
                meter.spend(1, STATES_WORK)?;
                self.set(what, &Often::given(given, given_log))
            }
            1 => {
                // One symbol, always.
                let (&symbol, rest) = data.split_first().ok_or(BAD_TABLE)?;
                *data = rest;
                let (base, bits) = code(what, symbol).ok_or(BAD_TABLE)?;
                if let Some(first) = self.all.first_mut() {
                    *first = Step { base, bits, next_bits: 0, next_base: 0 };
                }
                (self.log, self.is_known) = (0, true);
                Ok(())
            }
            2 => {
                meter.spend(1, STATES_WORK)?;
                let (often, used) = Often::read(data, max_log, symbols).ok_or(BAD_TABLE)?;
                *data = data.get(used..).unwrap_or_default();
                self.set(what, &often)
            }
            _ if self.is_known => Ok(()),
            _ => Err(Error::Damaged("a table that was never told")),
        }
    }

    #[inline]
    fn step(&self, state: usize) -> Step {
        self.all.get(state % MAX_STATES).copied().unwrap_or_default()
    }
}

/// What is kept from block to block of a frame.
#[derive(Debug)]
pub(crate) struct Tables {
    codes: Option<Codes>,
    /// Of literals, copies, and how far back.
    steps: [Steps; 3],
    /// How far back the last three copies were from.
    last: [u32; 3],
    /// Literals that were packed.
    literals: Vec<u8>,
}

/// What the head of the literals says.
struct LiteralsHead {
    kind: u8,
    is_four: bool,
    /// How many there are, and how many bytes they take.
    size: usize,
    packed: usize,
    /// The bytes of the head itself.
    len: usize,
}

impl LiteralsHead {
    fn read(data: &[u8]) -> Option<Self> {
        let byte = |i: usize| data.get(i).copied().unwrap_or(0);
        let word = u64::from_le_bytes([byte(0), byte(1), byte(2), byte(3), byte(4), 0, 0, 0]);
        let (kind, format) = (byte(0) % 4, byte(0) / 4 % 4);
        // Where the sizes begin, the bits of each, and the bytes of the head.
        let (from, bits, len) = match (kind, format) {
            (0 | 1, 0 | 2) => (3, 5, 1),
            (0 | 1, 1) => (4, 12, 2),
            (0 | 1, _) => (4, 20, 3),
            (_, 0 | 1) => (4, 10, 3),
            (_, 2) => (4, 14, 4),
            _ => (4, 18, 5),
        };
        let mask = 1u64.wrapping_shl(bits).wrapping_sub(1);
        let size = usize::try_from(word.wrapping_shr(from) & mask).ok()?;
        let packed = match kind {
            0 => size,
            1 => 1,
            _ => usize::try_from(word.wrapping_shr(bits.wrapping_add(from)) & mask).ok()?,
        };
        (len <= data.len() && size <= MAX_BLOCK).then_some(Self {
            kind,
            is_four: format != 0,
            size,
            packed,
            len,
        })
    }
}

/// How many sequences there are, in front of `data`.
fn count(data: &mut &[u8]) -> Result<usize, Error> {
    let (count, len) = match **data {
        [a @ ..128, ..] => (usize::from(a), 1),
        [255, a, b, ..] => (usize::from(u16::from_le_bytes([a, b])).wrapping_add(0x7F00), 3),
        [a, b, ..] => {
            (usize::from(a).wrapping_sub(128).wrapping_mul(256).wrapping_add(b.into()), 2)
        }
        _ => return Err(BAD_SEQUENCES),
    };
    *data = data.get(len..).unwrap_or_default();
    Ok(count)
}

impl Tables {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut literals = Vec::new();
        literals.try_reserve_exact(MAX_BLOCK).map_err(|_e| Error::OutOfMemory)?;
        Ok(Self { codes: None, steps: [Steps::NONE; 3], last: [1, 4, 8], literals })
    }

    /// Unpacks a block.
    pub(crate) fn block(
        &mut self,
        data: &[u8],
        out: &mut Out,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let head = LiteralsHead::read(data).ok_or(BAD_LITERALS)?;
        let rest = data.get(head.len..).unwrap_or_default();
        let (own, rest) = rest.split_at_checked(head.packed).ok_or(BAD_LITERALS)?;
        self.unpack_literals(&head, own, meter)?;
        let literals = if head.kind == 0 { own } else { &self.literals };
        let mut rest = rest;
        let count = count(&mut rest)?;
        if count == 0 {
            if !rest.is_empty() {
                return Err(BAD_SEQUENCES);
            }
            return Ok(out.push(literals)?);
        }
        let (&modes, mut rest) = rest.split_first().ok_or(BAD_SEQUENCES)?;
        if modes % 4 != 0 {
            return Err(BAD_SEQUENCES);
        }
        let [of_literals, of_copies, of_far] = &mut self.steps;
        of_literals.read(What::Literals, modes / 64, &mut rest, meter)?;
        of_far.read(What::Far, modes / 16 % 4, &mut rest, meter)?;
        of_copies.read(What::Copies, modes / 4 % 4, &mut rest, meter)?;
        meter.spend(count, SEQUENCE_WORK)?;
        sequences(&self.steps, &mut self.last, (rest, count), literals, out)
    }

    /// Makes [`Tables::literals`], if they are not there as they are.
    fn unpack_literals(
        &mut self,
        head: &LiteralsHead,
        mut own: &[u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        if head.kind == 0 {
            return Ok(());
        }
        // (As many as a block may have are there: no memory is taken.)
        self.literals.clear();
        self.literals.resize(head.size, own.first().copied().unwrap_or(0));
        if head.kind == 1 {
            return Ok(());
        }
        meter.spend(head.size, LITERAL_WORK)?;
        if head.kind == 2 {
            meter.spend(1, CODES_WORK)?;
            let (codes, used) = Codes::read(own)?;
            own = own.get(used..).unwrap_or_default();
            self.codes = Some(codes);
        }
        let codes =
            self.codes.as_ref().ok_or(Error::Damaged("codes of literals that were never told"))?;
        codes.literals(own, head.is_four, &mut self.literals)
    }
}

/// How far back a copy is from, which is one of the last three if `value` is 1 to 3; and puts it first among them.
#[inline]
fn far(last: &mut [u32; 3], value: u32, has_literals: bool) -> u32 {
    let [a, b, c] = *last;
    if value > 3 {
        let far = value.wrapping_sub(3);
        *last = [far, a, b];
        return far;
    }
    // Without literals, the last one would only make the copy before longer: they stand for the next ones.
    match value.wrapping_add(u32::from(!has_literals)) {
        1 => {}
        2 => *last = [b, a, c],
        3 => *last = [c, a, b],
        // (0 if the last one was 1: then it is refused as a copy from nowhere.)
        _ => *last = [a.wrapping_sub(1), a, b],
    }
    last[0]
}

/// Goes over all sequences, and writes the block.
fn sequences(
    steps: &[Steps; 3],
    last: &mut [u32; 3],
    (data, count): (&[u8], usize),
    literals: &[u8],
    out: &mut Out,
) -> Result<(), Error> {
    let [of_literals, of_copies, of_far] = steps;
    let mut bits = Back::new(data).ok_or(BAD_SEQUENCES)?;
    let to_usize = |value: u64| usize::try_from(value).unwrap_or(usize::MAX);
    let mut in_literals = to_usize(bits.take(of_literals.log));
    let mut in_far = to_usize(bits.take(of_far.log));
    let mut in_copies = to_usize(bits.take(of_copies.log));
    let mut rest = literals;
    for left in (0..count).rev() {
        let (literal, copy, back) =
            (of_literals.step(in_literals), of_copies.step(in_copies), of_far.step(in_far));
        // (31 and 16 bits; then 16, and 26 for the next states.)
        bits.fill();
        let value = u64::from(back.base).wrapping_add(bits.take(back.bits.into()));
        let len = u64::from(copy.base).wrapping_add(bits.take(copy.bits.into()));
        bits.fill();
        let before = to_usize(u64::from(literal.base).wrapping_add(bits.take(literal.bits.into())));
        if left > 0 {
            in_literals = to_usize(bits.take(literal.next_bits.into()))
                .wrapping_add(literal.next_base.into());
            in_copies =
                to_usize(bits.take(copy.next_bits.into())).wrapping_add(copy.next_base.into());
            in_far = to_usize(bits.take(back.next_bits.into())).wrapping_add(back.next_base.into());
        }
        out.push_first(rest, before)?;
        rest = rest.get(before..).unwrap_or_default();
        let far = far(last, u32::try_from(value).unwrap_or(u32::MAX), before > 0);
        out.copy(usize::try_from(far).unwrap_or(usize::MAX), to_usize(len))?;
    }
    if bits.left() != 0 {
        return Err(BAD_SEQUENCES);
    }
    Ok(out.push(rest)?)
}
