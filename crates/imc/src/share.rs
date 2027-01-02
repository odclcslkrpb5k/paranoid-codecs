//! How the bits of a block are given out to its lines: nothing in the block says it, it follows from how loud the bands are.

use crate::{BANDS, EDGES, Kind, LINES};

/// Bands that can have bits: the last one never has any.
pub(crate) const USED: usize = BANDS - 1;
/// Most bits of a line.
const MOST: i32 = 6;
/// In the second set of tables the first bands have bits whatever they are: so many bands,
const LOW: usize = 4;
/// and so many bits for each line.
const LOW_BITS: i32 = 5;
/// A louder band hides what is above it by so much less for each Bark that it is farther off: 10 dB,
const UP: f64 = 1.0;
/// and what is below it by 27 dB.
const DOWN: f64 = 2.7;
/// Bands nearer than this, in Bark, hide each other as if they were one.
const NEAR: f64 = 0.5;
/// Bands within 12 dB of the loudest, in steps of 5 dB, need more bits than what hides them says, or a bit less:
const LOUD: f64 = 2.4;
/// so many, if the block's flag is off,
const MORE: f64 = 1.6;
/// and if it is on.
const LESS: f64 = -0.05;
/// How often a level is tried at which the bits would be used up.
const TRIES: u32 = 15;
/// It is good when no more than so many bits are left or missing.
const GOOD: u32 = 8;

/// How much each band hides of each other one.
pub(crate) type Masks = [[f64; BANDS]; BANDS];

/// Where a frequency lies, in Bark, as Zwicker has it.
fn bark(own: f64) -> f64 {
    13.0 * (0.00076 * own).atan() + 3.5 * (own / 7500.0).powi(2).atan()
}

pub(crate) fn masks(kind: Kind, rate: u32) -> Masks {
    // (The older format counts as if all sound had 16,000 samples a second; and its bands lie half a line higher.)
    let (rate, down) = match kind {
        Kind::Music => (16_000, 0.0),
        Kind::Indeo => (rate, 1.0),
    };
    let mut places = [0f64; BANDS];
    for (to, edges) in places.iter_mut().zip(EDGES.windows(2)) {
        let middle = edges.iter().fold(-down, |sum, own| sum + f64::from(*own)) / 2.0;
        *to = bark(middle * f64::from(rate) / 512.0);
    }
    let mut all = [[0.0; BANDS]; BANDS];
    for (own, from) in all.iter_mut().zip(places) {
        // The farthest that are still near.
        let near = || places.iter().copied().filter(|to| (to - from).abs() < NEAR);
        let (low, high) = (near().fold(from, f64::min), near().fold(from, f64::max));
        for (to, place) in own.iter_mut().zip(places) {
            let less = UP * (place - high).max(0.0) + DOWN * (low - place).max(0.0);
            *to = 10f64.powf(-less);
        }
    }
    all
}

/// What the bits were given out by, as more are given out later.
#[derive(Clone, Debug)]
pub(crate) struct Shared {
    /// Bits of each line.
    pub bits: [u8; LINES],
    /// How much each band still wants: `None` for what has nothing in it.
    pub wants: [Option<f64>; USED],
}

/// What is known of a block when its bits are given out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Heard<'a> {
    /// In steps of 5 dB.
    pub levels: &'a [f64; BANDS],
    pub empty: &'a [bool; BANDS],
    pub is_second: bool,
    pub is_whole: bool,
    pub flag: bool,
}

/// Lines of a band.
pub(crate) fn width(band: usize) -> i32 {
    let at = |own: usize| EDGES.get(own).copied().unwrap_or(0);
    i32::from(at(band.saturating_add(1))).wrapping_sub(at(band).into())
}

/// A small number that is not below 0, without what is behind its point.
fn whole(own: f64) -> i32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "it is between 0 and 6"
    )]
    let own = own.clamp(0.0, f64::from(MOST)) as i32;
    own
}

fn needs(heard: &Heard<'_>, masks: &Masks) -> [Option<f64>; USED] {
    let mut loud = [0f64; BANDS];
    let mut top = f64::MIN;
    for (((to, level), is_empty), band) in
        loud.iter_mut().zip(heard.levels).zip(heard.empty).zip(0usize..BANDS)
    {
        if !is_empty {
            *to = 10f64.powf(level / 2.0) * f64::from(width(band));
        }
        // (One with nothing in it counts as what it leaves for the next block.)
        top = top.max(if *is_empty && heard.is_whole { 0.0 } else { *level });
    }
    let mut needs = [None; USED];
    for (((to, level), is_empty), band) in
        needs.iter_mut().zip(heard.levels).zip(heard.empty).zip(0usize..BANDS)
    {
        if *is_empty {
            continue;
        }
        let hidden = loud
            .iter()
            .zip(masks)
            .fold(0.0, |sum, (own, to)| sum + own * to.get(band).copied().unwrap_or(0.0));
        let more = match heard.flag {
            _ if *level <= top - LOUD => 0.0,
            false => MORE,
            true => LESS,
        };
        *to = Some(0.5 * (10f64.powf(level / 2.0) / hidden).log2() + more);
    }
    needs
}

/// Gives out `left` bits.
pub(crate) fn share(heard: &Heard<'_>, masks: &Masks, left: i32) -> Shared {
    let needs = needs(heard, masks);
    let low = if heard.is_second { LOW } else { 0 };
    // Each band: what it needs, its lines, and its bits for each of them.
    let mut all = [(None, 0i32, 0i32); USED];
    let (mut left, mut sum, mut lines) = (left, 0.0, 0i32);
    for ((to, need), band) in all.iter_mut().zip(needs).zip(0usize..USED) {
        let Some(need) = need else { continue };
        let width = width(band);
        if band < low {
            *to = (None, width, LOW_BITS);
            left = left.wrapping_sub(width.wrapping_mul(LOW_BITS));
        } else {
            *to = (Some(need), width, 0);
            sum += need * f64::from(width);
            lines = lines.wrapping_add(width);
        }
    }
    // Needs are counted from a level that is sought until the bits are used up, or nearly.
    let mut level = (sum - f64::from(left)) / f64::from(lines.max(1));
    let (mut last, mut damp, mut over) = (0i32, 1.0, 0i32);
    for turn in 0..=TRIES {
        over = left.wrapping_neg();
        let mut some = 0i32;
        for (need, width, bits) in &mut all {
            let Some(need) = need else { continue };
            *bits = whole((*need - level + 0.5).floor());
            over = over.wrapping_add(bits.wrapping_mul(*width));
            some = some.wrapping_add(if *bits > 0 { *width } else { 0 });
        }
        if over.unsigned_abs() <= GOOD || turn == TRIES {
            break;
        }
        if last.signum().wrapping_mul(over.signum()) < 0 {
            damp += 1.0;
        }
        last = over;
        level += f64::from(over) / f64::from(some.max(1)) / damp;
    }
    let mut shared = Shared { bits: [0; LINES], wants: [None; USED] };
    let mut can_change = [false; USED];
    for (((to, can), (own, _, bits)), band) in
        shared.wants.iter_mut().zip(&mut can_change).zip(&all).zip(0usize..USED)
    {
        // (The first bands of the second set never get more.)
        *to = own.map(|need| need - level + 0.5 - f64::from(*bits));
        *can = own.is_some() && if over > 0 { *bits > 0 } else { *bits < MOST };
        for to in lines_of(&mut shared.bits, band) {
            *to = u8::try_from(*bits).unwrap_or(0);
        }
    }
    even_out(&mut shared, can_change, over);
    shared
}

/// The lines of a band.
pub(crate) fn lines_of<T>(all: &mut [T; LINES], band: usize) -> &mut [T] {
    let at = |own: usize| EDGES.get(own).copied().map_or(0, usize::from);
    all.get_mut(at(band)..at(band.saturating_add(1))).unwrap_or_default()
}

/// Takes the bits that are too many from the bands that want them least, or gives those that are left to the ones that want them most: one for each
/// line of a band, and then the next band.
fn even_out(shared: &mut Shared, mut can_change: [bool; USED], over: i32) {
    let mut left = over.unsigned_abs();
    while left > 0 {
        let sign = if over > 0 { -1.0 } else { 1.0 };
        let Some(band) = most(&shared.wants, |band, want| {
            can_change.get(band).copied().unwrap_or(false).then_some(want * sign)
        }) else {
            return;
        };
        if let Some(own) = can_change.get_mut(band) {
            *own = false;
        }
        for to in lines_of(&mut shared.bits, band) {
            if left > 0 {
                *to = if over > 0 { to.saturating_sub(1) } else { to.saturating_add(1) };
                left = left.wrapping_sub(1);
            }
        }
        if let Some(Some(want)) = shared.wants.get_mut(band) {
            *want -= sign;
        }
    }
}

/// The band of which something is the most, the lowest of several.
fn most(wants: &[Option<f64>; USED], of: impl Fn(usize, f64) -> Option<f64>) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for (want, band) in wants.iter().zip(0usize..USED) {
        let own = want.and_then(|want| of(band, want));
        if let Some(own) = own.filter(|own| best.is_none_or(|(best, _)| *own > best)) {
            best = Some((own, band));
        }
    }
    best.map(|(_, band)| band)
}

/// Gives out the bits of lines that are left out to the others: one for each line of the band that wants them most, until none are left.
pub(crate) fn give(shared: &mut Shared, is_out: &[bool; LINES], mut left: i32) {
    while left > 0 {
        let Some(band) = most(&shared.wants, |_, want| Some(want)) else { return };
        let mut is_full = true;
        let first = EDGES.get(band).copied().map_or(0, usize::from);
        for (to, is_out) in
            lines_of(&mut shared.bits, band).iter_mut().zip(is_out.iter().skip(first))
        {
            if left > 0 && !is_out && i32::from(*to) < MOST {
                *to = to.saturating_add(1);
                left = left.wrapping_sub(1);
                is_full = false;
            }
        }
        if let Some(own) = shared.wants.get_mut(band) {
            *own = own.filter(|_| !is_full).map(|want| want - 1.0);
        }
    }
}
