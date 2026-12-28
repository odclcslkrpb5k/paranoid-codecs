//! Streams of WMA Voice by lot.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use crate::made::{Lot, Stream};
use crate::packed::Bits;
use paranoid_wma::VOICE;

/// What a stream is to be.
#[derive(Clone, Debug)]
pub(crate) struct Speech {
    pub(crate) rate: u32,
    pub(crate) flags: u32,
    pub(crate) align: usize,
    /// The filters of three frames are told together.
    pub(crate) is_joint: bool,
    /// Kinds of frames that are in it.
    pub(crate) kinds: Vec<usize>,
    /// How often there are three frames.
    pub(crate) count: usize,
    /// Some say that they have fewer samples, or have more bits after them.
    pub(crate) has_more: bool,
    /// Each so manyth is music, which is stored in some other way.
    pub(crate) music: Option<usize>,
}

/// Bits that tell one of so many.
fn width(count: usize) -> usize {
    (0..32).find(|own| 1 << own >= count).unwrap()
}

fn any(bits: &mut Bits, lot: &mut Lot, count: usize) {
    for _ in 0..count {
        bits.put(usize::from(lot.next().is_multiple_of(2)), 1);
    }
}

fn below(lot: &mut Lot, count: usize) -> usize {
    usize::try_from(lot.next()).unwrap() % count
}

/// How long turns can be, and with how many bits that is told: for a frame, for its first block and for the next.
fn turns(rate: u32) -> (usize, usize, [usize; 3]) {
    let rate = usize::try_from(rate).unwrap();
    let round = |own: usize| (own + 50) >> 8;
    let (least, most) = (round(rate * 256 / 400), round(rate * 256 * 37 / 2000));
    let wide = most - least;
    let (one, two) = (wide * 25 / 64, wide * 44 / 64);
    let range = two + most + 2 * one - 4 * least;
    (least, most, [width(wide), width(range), 1 + width((wide / 8) & !15)])
}

/// How loud a block is: mostly not louder than the last.
fn loud(bits: &mut Bits, lot: &mut Lot) {
    let most = if lot.next().is_multiple_of(8) { 128 } else { 48 };
    bits.put(below(lot, most), 7);
}

/// How long the last turn of a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Last {
    /// It has none.
    None,
    /// It has one, but that is not reckoned here.
    Unknown,
    Of(usize),
}

/// A frame of this kind.
fn frame(bits: &mut Bits, lot: &mut Lot, kind: usize, rate: u32, before: Last) -> Last {
    let (least, most, [once, first, next]) = turns(rate);
    if kind < 2 {
        any(bits, lot, if kind == 0 { 8 } else { 28 });
        return Last::None;
    }
    let own = below(lot, most - least);
    let turn = least + own;
    if kind == 2 {
        let before = match before {
            Last::Of(own) if own.abs_diff(turn) * 20 <= own + turn => Some(own),
            Last::Of(_) | Last::None | Last::Unknown => None,
        };
        // How long a turn is in the middle of the first block.
        let middle = (turn + 3 * before.unwrap_or(turn) + 2) / 4;
        bits.put(own, once);
        let begin = below(lot, 94);
        let is_far = begin >= 54;
        if is_far {
            bits.put(54 + (begin - 54) / 4, 6);
            bits.put((begin - 54) % 4, 2);
        } else {
            bits.put(begin, 6);
        }
        // (The first five are before the frame, by an odd number to 11.)
        let at = if begin < 6 {
            middle + begin * 2 - 11
        } else if begin < 31 {
            0
        } else {
            begin * 2 - 27
        };
        let has_first = at < 80;
        any(bits, lot, if is_far { 10 } else { 12 });
        any(bits, lot, if has_first { 5 } else { 4 } + 1);
        loud(bits, lot);
        any(bits, lot, 12 + if has_first { 3 } else { 4 } + 1);
        loud(bits, lot);
        return Last::Of(turn);
    }
    let is_once = kind < 8;
    let own_kind = if is_once { kind - 2 } else { kind - 8 };
    let blocks = 2u32 << (own_kind / 3);
    let pulses = 5 + [0, 2, 5][own_kind % 3];
    if is_once {
        bits.put(own, once);
    }
    for block in 0..blocks {
        if !is_once {
            any(bits, lot, if block == 0 { first } else { next });
        }
        any(bits, lot, 5 + pulses * (5 - usize::try_from(blocks.ilog2()).unwrap()));
        loud(bits, lot);
    }
    if is_once { Last::Of(turn) } else { Last::Unknown }
}

/// A stream by lot.
pub(crate) fn drawn(lot: &mut Lot, plan: &Speech) -> Stream {
    let is_long = plan.flags & 0x1000 != 0;
    // Which code each kind has: at most three in a group, and four in the last.
    let mut groups: Vec<usize> = (0..22).map(|own: usize| (own / 3).min(6)).collect();
    while groups.len() > 17 {
        groups.remove(below(lot, groups.len()));
    }
    for at in (1..17).rev() {
        groups.swap(at, below(lot, at + 1));
    }
    let mut before = Last::None;
    let mut all = Vec::new();
    for number in 1..=plan.count {
        let mut bits = Bits::default();
        if plan.music.is_some_and(|own| number % own == 0) {
            bits.put(0, 1);
            any(&mut bits, lot, 300);
            before = Last::None;
            all.push(bits);
            continue;
        }
        bits.put(1, 1);
        let is_short = plan.has_more && lot.next().is_multiple_of(4);
        bits.put(usize::from(is_short), 1);
        if is_short {
            bits.put(below(lot, 481), 12);
        }
        let alone = if is_long { 34 } else { 24 };
        if plan.is_joint {
            any(&mut bits, lot, alone + if is_long { 26 } else { 24 });
        }
        for _ in 0..3 {
            if !plan.is_joint {
                any(&mut bits, lot, alone);
            }
            let mut kind = plan.kinds[below(lot, plan.kinds.len())];
            if kind == 2 && before == Last::Unknown {
                kind = 1;
            }
            let group = groups[kind];
            for _ in 0..group {
                bits.put(3, 2);
            }
            bits.put(groups[..kind].iter().filter(|own| **own == group).count(), 2);
            before = frame(&mut bits, lot, kind, plan.rate, before);
        }
        let has_more = plan.has_more && lot.next().is_multiple_of(4);
        bits.put(usize::from(has_more), 1);
        if has_more {
            let count = below(lot, 16);
            bits.put(count, 4);
            any(&mut bits, lot, 10 * (count + 1));
        }
        all.push(bits);
    }
    let mut extra = vec![0; 18];
    extra.extend(plan.flags.to_le_bytes());
    let mut bits = Bits::default();
    for own in groups {
        bits.put(own, 3);
    }
    bits.0.resize(24 * 8, false);
    extra.extend(bytes(&bits));
    let data = packed(plan, &all);
    Stream { tag: VOICE, channels: 1, rate: plan.rate, bytes: 1000, align: plan.align, extra, data }
}

fn bytes(bits: &Bits) -> Vec<u8> {
    let own = bits.0.as_chunks::<8>().0;
    own.iter().map(|own| own.iter().fold(0, |all, own| all << 1 | u8::from(*own))).collect()
}

/// Packets: the last three frames that begin in one can go on in the next.
fn packed(plan: &Speech, all: &[Bits]) -> Vec<u8> {
    let width = 3 + width(plan.align);
    let mut packets = vec![(0, 0, Vec::new())];
    for own in all {
        let last = packets.last_mut().unwrap();
        last.0 += 1;
        // How much of a packet its sound can have: for how many begin in it there are six bits, and as many again after each 63.
        let room = plan.align * 8 - 5 - 6 * (last.0 / 63 + 1) - width;
        assert!(own.0.len() < room, "{} bits in {room}", own.0.len());
        let (now, later) = own.0.split_at(own.0.len().min(room - last.2.len()));
        last.2.extend(now);
        if last.2.len() == room {
            packets.push((0, later.len(), later.to_vec()));
        }
    }
    let mut data = Vec::new();
    for (number, (count, before, own)) in packets.into_iter().enumerate() {
        let mut bits = Bits::default();
        bits.put(number % 16, 4);
        bits.put(usize::from(plan.is_joint), 1);
        // (All bits say that more follow.)
        for _ in 0..count / 63 {
            bits.put(63, 6);
        }
        bits.put(count % 63, 6);
        bits.put(before, width);
        // (What is left is not used: the last in it can say that it has less.)
        bits.0.extend(own);
        bits.0.resize(plan.align * 8, false);
        data.extend(bytes(&bits));
    }
    data
}
