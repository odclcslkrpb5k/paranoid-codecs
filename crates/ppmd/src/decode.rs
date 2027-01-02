//! Bytes out of the packed data, with what the model says.

use crate::Error;
use crate::model::{CERTAIN, Model, PERIOD};

/// Below this the range takes in another byte.
const TOP: u32 = 1 << 24;

/// What is packed, as parts of a range: 7z and RAR have them in two ways.
pub(crate) trait Coder {
    /// Which part of `total` parts comes.
    fn part(&mut self, total: u32) -> u32;
    /// Takes `size` parts from `start` on.
    fn take(&mut self, start: u32, size: u32);
    /// Whether the first `size` parts of [`CERTAIN`] come, and takes these or the others.
    fn is_first(&mut self, size: u32) -> bool;
}

/// The range coder as 7z has it.
pub(crate) struct Range<'a> {
    width: u32,
    code: u32,
    rest: &'a [u8],
    is_short: bool,
}

impl<'a> Range<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Result<Self, Error> {
        let (&[first, a, b, c, d], rest) = data.split_first_chunk().ok_or(Error::CutShort)?;
        let code = u32::from_be_bytes([a, b, c, d]);
        if first != 0 || code == u32::MAX {
            return Err(Error::Damaged("the packed data"));
        }
        Ok(Self { width: u32::MAX, code, rest, is_short: false })
    }

    /// Whether more was read than is there.
    pub(crate) const fn is_short(&self) -> bool {
        self.is_short
    }

    /// Whether this is an end.
    pub(crate) const fn is_done(&self) -> bool {
        self.code == 0
    }

    fn fill(&mut self) {
        if self.width < TOP {
            let (byte, rest) = self.rest.split_first().unwrap_or((&0, &[]));
            self.is_short |= self.rest.is_empty();
            self.rest = rest;
            self.code = self.code << 8 | u32::from(*byte);
            self.width <<= 8;
        }
    }
}

impl Coder for Range<'_> {
    #[inline]
    fn part(&mut self, total: u32) -> u32 {
        self.width = self.width.checked_div(total).unwrap_or(0);
        self.code.checked_div(self.width).unwrap_or(u32::MAX)
    }

    #[inline]
    fn take(&mut self, start: u32, size: u32) {
        self.code = self.code.wrapping_sub(start.wrapping_mul(self.width));
        self.width = self.width.wrapping_mul(size);
        self.fill();
        self.fill();
    }

    #[inline]
    fn is_first(&mut self, size: u32) -> bool {
        // (A chance is less than 2^14, and the range is divided by that.)
        let size = (self.width / CERTAIN).wrapping_mul(size);
        let is_first = self.code < size;
        if is_first {
            self.width = size;
        } else {
            self.code = self.code.wrapping_sub(size);
            self.width = self.width.wrapping_sub(size);
            self.fill();
        }
        self.fill();
        is_first
    }
}

/// A range that is narrower is made wider, even if that cuts some of it off.
const BOTTOM: u32 = 1 << 15;

/// The range coder as RAR 3 has it: the older one, which knows where the range begins.
#[derive(Debug)]
pub struct RarRange<'a> {
    low: u32,
    width: u32,
    code: u32,
    data: &'a [u8],
    at: usize,
}

impl<'a> RarRange<'a> {
    /// Begins with the first four bytes.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        let code = data.first_chunk().map_or(0, |own| u32::from_be_bytes(*own));
        Self { low: 0, width: u32::MAX, code, data, at: 4 }
    }

    /// How many bytes were read; more than there are if something was made of bytes that are not there.
    #[must_use]
    pub fn read(&self) -> usize {
        self.at
    }

    fn fill(&mut self) {
        // (Four bytes fill it. A range of no width stays one, and says nonsense.)
        for _ in 0..4 {
            if self.low ^ self.low.wrapping_add(self.width) >= TOP {
                if self.width >= BOTTOM {
                    break;
                }
                self.width = self.low.wrapping_neg() & (BOTTOM - 1);
            }
            let byte = self.data.get(self.at).copied().unwrap_or(0);
            self.at = self.at.saturating_add(1);
            self.code = self.code << 8 | u32::from(byte);
            self.width <<= 8;
            self.low <<= 8;
        }
    }
}

impl Coder for RarRange<'_> {
    #[inline]
    fn part(&mut self, total: u32) -> u32 {
        self.width = self.width.checked_div(total).unwrap_or(0);
        self.code.wrapping_sub(self.low).checked_div(self.width).unwrap_or(u32::MAX)
    }

    #[inline]
    fn take(&mut self, start: u32, size: u32) {
        self.low = self.low.wrapping_add(start.wrapping_mul(self.width));
        self.width = self.width.wrapping_mul(size);
        self.fill();
    }

    #[inline]
    fn is_first(&mut self, size: u32) -> bool {
        let is_first = self.part(CERTAIN) < size;
        if is_first {
            self.take(0, size);
        } else {
            self.take(size, CERTAIN.wrapping_sub(size));
        }
        is_first
    }
}

/// What is said of all nonsense.
const BAD: Error = Error::Damaged("the packed data");

/// The next byte.
pub(crate) fn byte(model: &mut Model, range: &mut impl Coder) -> Result<u8, Error> {
    // 0xFF for bytes that longer contexts have not ruled out.
    let mut open = [u8::MAX; 256];
    let context = model.context;
    let list = model.list(context);
    if model.count(context) == 1 {
        let only = model.state(list);
        let chance = model.chance().ok_or(BAD)?;
        let old = u32::from(*chance);
        let less = old.wrapping_sub(old.wrapping_add(1 << (PERIOD - 2)) >> PERIOD);
        let is_found = range.is_first(old);
        let new = if is_found { less.wrapping_add(1 << PERIOD) } else { less };
        *chance = u16::try_from(new).unwrap_or(0);
        if is_found {
            model.found = list;
            model.was_likely = true;
            model.run = model.run.wrapping_add(1);
            model.set_freq(list, only.freq.wrapping_add(u8::from(only.freq < 128)));
            model.go_on();
            return Ok(only.symbol);
        }
        model.remember_escape(less);
        rule_out(&mut open, model, context);
        model.was_likely = false;
    } else {
        let sum = model.sum(context);
        let part = range.part(sum);
        let (mut start, mut at, mut hit) = (0u32, list, None);
        for &[symbol, freq, ..] in model.states(context) {
            let end = start.wrapping_add(freq.into());
            if part < end {
                hit = Some((symbol, freq));
                break;
            }
            start = end;
            at = at.wrapping_add(6);
        }
        let looked = u64::try_from(at.wrapping_sub(list) / 6).unwrap_or(0);
        model.work = model.work.saturating_add(looked);
        if let Some((symbol, freq)) = hit {
            range.take(start, freq.into());
            let is_first = at == list;
            model.was_likely = is_first && u32::from(freq).wrapping_mul(2) > sum;
            model.run = model.run.wrapping_add(i32::from(model.was_likely));
            let is_much = model.count_up(at, freq);
            if is_first {
                if is_much {
                    model.halve();
                }
            } else if freq.wrapping_add(4) > model.state(at.wrapping_sub(6)).freq {
                model.found = model.swap(at);
                if is_much {
                    model.halve();
                }
            }
            model.go_on();
            return Ok(symbol);
        }
        if part >= sum {
            return Err(BAD);
        }
        range.take(start, sum.wrapping_sub(start));
        model.high_before = if model.state(model.found).symbol >= 0x40 { 8 } else { 0 };
        rule_out(&mut open, model, context);
        model.was_likely = false;
    }
    shorter(model, range, open)
}

/// Rules out the bytes that follow a context.
fn rule_out(open: &mut [u8; 256], model: &Model, context: usize) {
    for &[symbol, ..] in model.states(context) {
        if let Some(own) = open.get_mut(usize::from(symbol)) {
            *own = 0;
        }
    }
}

/// The next byte, when it is none of those that the context has: in the shorter ones.
fn shorter(model: &mut Model, range: &mut impl Coder, mut open: [u8; 256]) -> Result<u8, Error> {
    loop {
        let mut context = model.context;
        let masked = model.count(context);
        loop {
            model.fall = model.fall.wrapping_add(1);
            context = model.shorter(context);
            if context == 0 {
                // This is how an end can be marked. 7z says the size, so there is none.
                return Err(BAD);
            }
            model.work = model.work.saturating_add(4);
            if model.count(context) != masked {
                break;
            }
        }
        model.context = context;
        let is_open = |symbol: u8| open.get(usize::from(symbol)).copied().unwrap_or(0);
        let mut all = 0u32;
        for &[symbol, freq, ..] in model.states(context) {
            all = all.wrapping_add((freq & is_open(symbol)).into());
        }
        let looked = u64::try_from(model.count(context)).unwrap_or(0);
        model.work = model.work.saturating_add(looked.saturating_mul(2));
        let (escape, count) = model.escape(masked);
        let sum = all.wrapping_add(count);
        let part = range.part(sum);
        if part < all {
            let (mut start, mut at) = (0u32, model.list(context));
            let mut hit = (0, 1);
            for &[symbol, freq, ..] in model.states(context) {
                hit = (symbol, freq);
                let end = start.wrapping_add((freq & is_open(symbol)).into());
                if part < end {
                    break;
                }
                start = end;
                at = at.wrapping_add(6);
            }
            let (symbol, freq) = hit;
            range.take(start, freq.into());
            if let Some(escape) = model.learned(escape) {
                escape.update();
            }
            model.run = model.first_run;
            if model.count_up(at, freq) {
                model.halve();
            }
            model.update();
            return Ok(symbol);
        }
        if part >= sum {
            return Err(BAD);
        }
        range.take(all, sum.wrapping_sub(all));
        if let Some(escape) = model.learned(escape) {
            let [a, b, ..] = sum.to_le_bytes();
            escape.sum = escape.sum.wrapping_add(u16::from_le_bytes([a, b]));
        }
        rule_out(&mut open, model, context);
    }
}
