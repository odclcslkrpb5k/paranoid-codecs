//! Huffman codes of literals (RFC 8878, 4.2).

use crate::Error;
use crate::bits::Back;
use crate::fse::Often;

/// The most bits of a code.
const MAX_BITS: u32 = 11;
/// The places of a table that is looked up with that many.
const PLACES: usize = 1 << MAX_BITS;
/// The most weights that are told: that of the last symbol is not.
const MAX_WEIGHTS: usize = 255;
/// The most bits of a state for weights, and how many weights there can be: 0 to 11.
const WEIGHTS: (u32, usize) = (6, 12);
/// How many symbols are read before more bits are made ready: as many as surely fit in 56.
const AT_ONCE: usize = 5;

/// A table of codes: for each run of bits, the symbol (low 8 bits) and how long its code is.
#[derive(Debug, Clone)]
pub(crate) struct Codes {
    places: [u16; PLACES],
    /// How many bits the table is looked up with.
    bits: u32,
}

/// What is wrong with a table of codes.
const BAD: Error = Error::Damaged("the codes of literals");
/// What is wrong with what is written in codes.
const BAD_STREAM: Error = Error::Damaged("a stream of literals");

/// The weights of a description, and how many bytes it has.
fn weights(data: &[u8]) -> Option<([u8; MAX_WEIGHTS], usize, usize)> {
    let mut out = [0u8; MAX_WEIGHTS];
    let (&first, rest) = data.split_first()?;
    if let Some(more) = first.checked_sub(128) {
        // As they are, two to a byte.
        let count = usize::from(more).wrapping_add(1);
        let own = rest.get(..count.div_ceil(2))?;
        let halves = own.iter().flat_map(|byte| [byte / 16, byte % 16]);
        for (to, from) in out.iter_mut().zip(halves).take(count) {
            *to = from;
        }
        return Some((out, count, own.len().wrapping_add(1)));
    }
    let own = rest.get(..usize::from(first))?;
    let (often, used) = Often::read(own, WEIGHTS.0, WEIGHTS.1)?;
    let table = often.table();
    let mut stream = Back::new(own.get(used..)?)?;
    let log = often.log();
    // Two states take turns, until one has too few bits to go on; then the other's symbol is the last.
    let mut states = [stream.take(log), stream.take(log)];
    if stream.left() < 0 {
        return None;
    }
    let mut count = 0usize;
    let symbol = |state: u64| {
        usize::try_from(state).ok().and_then(|at| table.get(at)).copied().unwrap_or_default()
    };
    for to in &mut out {
        let [now, other] = states;
        let state = symbol(now);
        *to = state.symbol;
        count = count.wrapping_add(1);
        stream.fill();
        let next = stream.take(state.bits.into()).wrapping_add(state.base.into());
        if stream.left() < 0 {
            *out.get_mut(count)? = symbol(other).symbol;
            return Some((out, count.wrapping_add(1), usize::from(first).wrapping_add(1)));
        }
        states = [other, next];
    }
    None
}

impl Codes {
    /// Reads a description (4.2.1) at the beginning of `data`; and how many bytes it has.
    pub(crate) fn read(data: &[u8]) -> Result<(Self, usize), Error> {
        let (mut all, count, used) = weights(data).ok_or(BAD)?;
        // Each weight above 0 is a share of the whole, that the last symbol makes a power of 2.
        let mut sum = 0u32;
        for &weight in all.iter().take(count) {
            if u32::from(weight) > MAX_BITS {
                return Err(BAD);
            }
            sum = sum.wrapping_add(1u32.wrapping_shl(weight.into()) / 2);
        }
        let bits = u32::BITS.wrapping_sub(sum.leading_zeros());
        if sum == 0 || bits > MAX_BITS {
            return Err(BAD);
        }
        let rest = 1u32.wrapping_shl(bits).wrapping_sub(sum);
        if !rest.is_power_of_two() {
            return Err(BAD);
        }
        let last = u8::try_from(rest.trailing_zeros().wrapping_add(1)).unwrap_or(0);
        let mut out = Self { places: [0; PLACES], bits };
        // By weight and then by symbol, each has as many places as its share.
        let mut places = out.places.iter_mut();
        for weight in 1..=MAX_BITS.min(bits) {
            let length = bits.wrapping_add(1).wrapping_sub(weight);
            let share = 1usize.wrapping_shl(weight) / 2;
            let own = all.iter_mut().take(count).map(|weight| *weight).chain([last]);
            for (_, symbol) in own.zip(0u16..=255).filter(|(own, _)| u32::from(*own) == weight) {
                let place = symbol | u16::try_from(length).unwrap_or(0).wrapping_shl(8);
                for to in places.by_ref().take(share) {
                    *to = place;
                }
            }
        }
        Ok((out, used))
    }

    /// Fills `out` with the symbols of one stream, which must have just those.
    fn stream(&self, data: &[u8], out: &mut [u8]) -> Result<(), Error> {
        let mut stream = Back::new(data).ok_or(BAD_STREAM)?;
        for five in out.chunks_mut(AT_ONCE) {
            stream.fill();
            for to in five {
                *to = self.next(&mut stream);
            }
        }
        if stream.left() == 0 { Ok(()) } else { Err(BAD_STREAM) }
    }

    #[inline]
    fn next(&self, stream: &mut Back<'_>) -> u8 {
        let at = usize::try_from(stream.peek(self.bits)).unwrap_or(0) % PLACES;
        let [symbol, length] = self.places.get(at).copied().unwrap_or(0).to_le_bytes();
        stream.skip(length.into());
        symbol
    }

    /// Fills `out` from one stream, or from four that are read side by side.
    pub(crate) fn literals(&self, data: &[u8], is_four: bool, out: &mut [u8]) -> Result<(), Error> {
        if !is_four {
            return self.stream(data, out);
        }
        // How long the first three are; and each but the last gives a quarter, rounded up.
        let (sizes, mut rest) = data.split_first_chunk::<6>().ok_or(BAD_STREAM)?;
        let quarter = out.len().div_ceil(4);
        let mut streams = [[].as_slice(); 4];
        let [first @ .., last] = &mut streams;
        for (to, size) in first.iter_mut().zip(sizes.as_chunks::<2>().0) {
            let size = usize::from(u16::from_le_bytes(*size));
            (*to, rest) = rest.split_at_checked(size).ok_or(BAD_STREAM)?;
        }
        *last = rest;
        let (a, out) = out.split_at_mut_checked(quarter).ok_or(BAD_STREAM)?;
        let (b, out) = out.split_at_mut_checked(quarter).ok_or(BAD_STREAM)?;
        let (c, d) = out.split_at_mut_checked(quarter).ok_or(BAD_STREAM)?;
        let back = |data: &'_ [u8]| Back::new(data).map(|stream| stream.left());
        if streams.iter().any(|data| back(data).is_none()) {
            return Err(BAD_STREAM);
        }
        self.four(streams, [a, b, c, d])
    }

    /// Four streams side by side: a processor does four lookups at once that do not wait for each other.
    fn four(&self, streams: [&[u8]; 4], outs: [&mut [u8]; 4]) -> Result<(), Error> {
        let new = |data| Back::new(data).ok_or(BAD_STREAM);
        let [a, b, c, d] = streams;
        let (mut a, mut b, mut c, mut d) = (new(a)?, new(b)?, new(c)?, new(d)?);
        let [out_a, out_b, out_c, out_d] = outs;
        // Whole runs of all four; what is left of each comes after.
        let runs = out_d.len() / AT_ONCE;
        let whole = runs.wrapping_mul(AT_ONCE);
        let split = |out| <[u8]>::split_at_mut_checked(out, whole).ok_or(BAD_STREAM);
        let (fast_a, rest_a) = split(out_a)?;
        let (fast_b, rest_b) = split(out_b)?;
        let (fast_c, rest_c) = split(out_c)?;
        let (fast_d, rest_d) = split(out_d)?;
        let runs_a = fast_a.as_chunks_mut::<AT_ONCE>().0.iter_mut();
        let runs_b = fast_b.as_chunks_mut::<AT_ONCE>().0.iter_mut();
        let runs_c = fast_c.as_chunks_mut::<AT_ONCE>().0.iter_mut();
        let runs_d = fast_d.as_chunks_mut::<AT_ONCE>().0.iter_mut();
        for (((to_a, to_b), to_c), to_d) in runs_a.zip(runs_b).zip(runs_c).zip(runs_d) {
            a.fill();
            b.fill();
            c.fill();
            d.fill();
            for (((to_a, to_b), to_c), to_d) in to_a.iter_mut().zip(to_b).zip(to_c).zip(to_d) {
                *to_a = self.next(&mut a);
                *to_b = self.next(&mut b);
                *to_c = self.next(&mut c);
                *to_d = self.next(&mut d);
            }
        }
        for (mut stream, rest) in [(a, rest_a), (b, rest_b), (c, rest_c), (d, rest_d)] {
            for five in rest.chunks_mut(AT_ONCE) {
                stream.fill();
                for to in five {
                    *to = self.next(&mut stream);
                }
            }
            if stream.left() != 0 {
                return Err(BAD_STREAM);
            }
        }
        Ok(())
    }
}
