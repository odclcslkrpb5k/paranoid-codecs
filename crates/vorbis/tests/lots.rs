//! Streams by lot: heads that say whatever a head can, and packets of any bits, against what `libvorbis` hears in them. No program writes most of
//! this any more, or ever did.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made streams, where a failure is a test failure"
)]

mod made;

use made::{Lot, heard_by_libvorbis};
use paranoid_vorbis::Decoder;
use std::f64::consts::PI;

/// Bits, the last of each byte first.
#[derive(Default)]
struct Bits {
    all: Vec<u8>,
    count: usize,
}

impl Bits {
    fn put(&mut self, own: u32, bits: u32) {
        for at in 0..bits {
            if self.count.is_multiple_of(8) {
                self.all.push(0);
            }
            let bit = u8::try_from(own >> at & 1).unwrap();
            *self.all.last_mut().unwrap() |= bit << (self.count & 7);
            self.count += 1;
        }
    }

    /// A number as books have it: 21 bits, a sign, and by how much it is moved (9.2.2).
    fn number(&mut self, own: f64) {
        let mut by = 788;
        let mut most = own.abs();
        while most > 0.0 && most < 1_048_576.0 {
            most *= 2.0;
            by -= 1;
        }
        self.put(format!("{most:.0}").parse().unwrap(), 21);
        self.put(by, 10);
        self.put(u32::from(own < 0.0), 1);
    }
}

fn below(lot: &mut Lot, most: u32) -> u32 {
    lot.next() % most.max(1)
}

fn ilog(own: u32) -> u32 {
    32 - own.leading_zeros()
}

/// What the values of a book are.
#[derive(Clone, Copy)]
enum Values {
    None,
    /// This many levels, from the least on, so far apart; summed up or not; all of them told or only the levels.
    Some {
        least: f64,
        step: f64,
        levels: u32,
        is_sum: bool,
        is_told: bool,
    },
}

/// Lengths of codes, that are all that there can be.
fn lengths(lot: &mut Lot, count: u32) -> Vec<u32> {
    if count == 1 {
        return vec![1];
    }
    let mut own = vec![0u32];
    while own.len() < usize::try_from(count).unwrap() {
        let at = usize::try_from(lot.next()).unwrap() % own.len();
        // (Now and then one that is longer than what is looked up at once.)
        let at = if below(lot, 3) == 0 { own.len() - 1 } else { at };
        if own[at] < 30 {
            own[at] += 1;
            own.push(own[at]);
        }
    }
    for at in (1..own.len()).rev() {
        own.swap(at, usize::try_from(lot.next()).unwrap() % (at + 1));
    }
    own
}

/// A book of so many codes, that stand for so many values each. (Some more are there, and not used.)
fn book(lot: &mut Lot, bits: &mut Bits, count: u32, wide: u32, values: Values) {
    let mut long = lengths(lot, count);
    let is_ordered = below(lot, 3) == 0;
    let is_sparse = !is_ordered && below(lot, 3) == 0;
    if is_ordered {
        long.sort_unstable();
    }
    if is_sparse {
        long.resize(long.len() + usize::try_from(below(lot, 9)).unwrap(), 0);
    }
    let count = u32::try_from(long.len()).unwrap();
    bits.put(0x0056_4342, 24);
    bits.put(wide, 16);
    bits.put(count, 24);
    bits.put(u32::from(is_ordered), 1);
    if is_ordered {
        bits.put(long[0] - 1, 5);
        let mut left = count;
        for now in long[0].. {
            let own = u32::try_from(long.iter().filter(|own| **own == now).count()).unwrap();
            bits.put(own, ilog(left));
            left -= own;
            if left == 0 {
                break;
            }
        }
    } else {
        bits.put(u32::from(is_sparse), 1);
        for own in long {
            if is_sparse {
                bits.put(u32::from(own > 0), 1);
            }
            if own > 0 {
                bits.put(own - 1, 5);
            }
        }
    }
    let Values::Some { least, step, levels, is_sum, is_told } = values else {
        bits.put(0, 4);
        return;
    };
    bits.put(if is_told { 2 } else { 1 }, 4);
    bits.number(least);
    bits.number(step);
    let depth = ilog(levels - 1).max(1);
    bits.put(depth - 1, 4);
    bits.put(u32::from(is_sum), 1);
    let root = (1..=count).take_while(|own| own.checked_pow(wide).is_some_and(|own| own <= count));
    for _ in 0..if is_told { count * wide } else { root.last().unwrap() } {
        let own = below(lot, levels);
        bits.put(own, depth);
    }
}

/// Kinds of books there are, one after the other.
const CLASSES: u32 = 0;
const PLAIN: u32 = 1;
const FINE: u32 = 4;
const SMOOTH: u32 = 10;
const BOOKS: u32 = 12;

struct Stream {
    first: Vec<u8>,
    third: Vec<u8>,
}

fn curve(lot: &mut Lot, bits: &mut Bits, is_smooth: bool, long: u32) {
    if is_smooth {
        bits.put(0, 16);
        // (How many numbers there are is what the books are made for.)
        bits.put(ORDER, 8);
        bits.put(48_000, 16);
        bits.put(16 + below(lot, 200), 16);
        bits.put(6, 6);
        bits.put(30 + below(lot, 60), 8);
        bits.put(1, 4);
        bits.put(SMOOTH, 8);
        bits.put(SMOOTH + 1, 8);
        return;
    }
    bits.put(1, 16);
    let parts = below(lot, 7);
    let classes = 1 + below(lot, 3);
    bits.put(parts, 5);
    let own: Vec<u32> = (0..parts).map(|_| below(lot, classes)).collect();
    for own in &own {
        bits.put(*own, 4);
    }
    let count = own.iter().max().map_or(0, |own| own + 1);
    let mut wides = Vec::new();
    for _ in 0..count {
        let wide = 1 + below(lot, 8);
        wides.push(wide);
        bits.put(wide - 1, 3);
        let which = below(lot, 4);
        bits.put(which, 2);
        if which > 0 {
            bits.put(PLAIN + below(lot, 3), 8);
        }
        for _ in 0..1 << which {
            let own = if below(lot, 4) == 0 { 0 } else { PLAIN + below(lot, 3) + 1 };
            bits.put(own, 8);
        }
    }
    bits.put(below(lot, 4), 2);
    // (As far as the longer block goes, or not; for the shorter one it is often too far.)
    let points: u32 = own.iter().map(|own| wides[usize::try_from(*own).unwrap()]).sum();
    let far = (long - 1 - below(lot, 2)).max(ilog(points));
    bits.put(far, 4);
    let mut seen = vec![0];
    for own in own {
        for _ in 0..wides[usize::try_from(own).unwrap()] {
            let mut at = below(lot, 1 << far);
            while seen.contains(&at) {
                at = (at + 1) % (1 << far);
            }
            seen.push(at);
            bits.put(at, far);
        }
    }
}

/// Numbers of a curve of the older kind.
const ORDER: u32 = 9;

/// Ways to store what is under the curves: one of each kind there is.
const FINES: u32 = 3;

fn fines(lot: &mut Lot, bits: &mut Bits, channels: u32, long: u32) {
    bits.put(FINES - 1, 6);
    for kind in 0..FINES {
        bits.put(kind, 16);
        let all = (1 << (long - 1)) * if kind == 2 { channels } else { 1 };
        // (Parts of 24, as every book fits into; from anywhere to anywhere, or beyond.)
        // Where channels come by turns it begins with a whole turn, of however many: from amid one, `libvorbis` would go on with the first
        // channel, and not with the one whose turn it is, as the specification has it. No program writes that.
        let begin = below(lot, 3) * if kind == 2 { 12 * below(lot, 4) } else { below(lot, 40) };
        bits.put(begin, 24);
        bits.put(begin + below(lot, all + 90), 24);
        bits.put(24 - 1, 24);
        bits.put(4 - 1, 6);
        bits.put(CLASSES, 8);
        let which: Vec<u32> = (0..4).map(|_| lot.next() & lot.next() & 255).collect();
        for which in &which {
            bits.put(which & 7, 3);
            bits.put(u32::from(*which > 7), 1);
            if *which > 7 {
                bits.put(which >> 3, 5);
            }
        }
        for _ in 0..which.iter().map(|own| own.count_ones()).sum() {
            bits.put(FINE + below(lot, SMOOTH - FINE), 8);
        }
    }
}

/// How the channels are read, by so many curves and in so many ways.
fn ways_of(lot: &mut Lot, bits: &mut Bits, channels: u32, (curves, ways): (u32, u32)) {
    bits.put(ways - 1, 6);
    for _ in 0..ways {
        bits.put(0, 16);
        let parts = 1 + below(lot, 3);
        bits.put(u32::from(parts > 1), 1);
        if parts > 1 {
            bits.put(parts - 1, 4);
        }
        let pairs = if channels > 1 { below(lot, 4) } else { 0 };
        bits.put(u32::from(pairs > 0), 1);
        if pairs > 0 {
            bits.put(pairs - 1, 8);
        }
        for _ in 0..pairs {
            let one = below(lot, channels);
            let other = (one + 1 + below(lot, channels - 1)) % channels;
            bits.put(one, ilog(channels - 1));
            bits.put(other, ilog(channels - 1));
        }
        bits.put(0, 2);
        if parts > 1 {
            for _ in 0..channels {
                bits.put(below(lot, parts), 4);
            }
        }
        for _ in 0..parts {
            bits.put(0, 8);
            bits.put(below(lot, curves), 8);
            bits.put(below(lot, FINES), 8);
        }
    }
}

fn stream(number: u32) -> Stream {
    let lot = &mut Lot(number.wrapping_mul(0x9E37_79B9) | 1);
    let is_smooth = number.is_multiple_of(3);
    let channels = 1 + below(lot, 4);
    let short = 6 + below(lot, 4);
    let long = short + below(lot, 4);
    let mut first = Bits::default();
    for (own, bits) in [(0, 32), (channels, 8), (48_000, 32), (0, 32), (0, 32), (0, 32)] {
        first.put(own, bits);
    }
    first.put(short, 4);
    first.put(long, 4);
    first.put(1, 1);
    let mut bits = Bits::default();
    bits.put(BOOKS - 1, 8);
    // The classes of two parts at once, of four that there are.
    book(lot, &mut bits, 16, 2, Values::None);
    for _ in PLAIN..FINE {
        let count = 1 + below(lot, 90);
        book(lot, &mut bits, count, 1, Values::None);
    }
    for at in FINE..SMOOTH {
        let wide = [1, 2, 4, 8, 3, 2][usize::try_from(at - FINE).unwrap()];
        let levels = 2 + below(lot, 5);
        let is_told = below(lot, 2) == 0;
        let count =
            if is_told { 2 + below(lot, 60) } else { levels.pow(wide).min(200) + below(lot, 3) };
        let step = f64::from(1 + below(lot, 9)) / 8.0;
        let least = -step * f64::from(levels - 1) / 2.0;
        let is_sum = below(lot, 4) == 0;
        book(lot, &mut bits, count, wide, Values::Some { least, step, levels, is_sum, is_told });
    }
    for wide in [2, 4] {
        // Each number is somewhat more than the one before, up to half a turn.
        let even = PI / f64::from(ORDER + 1);
        let values = Values::Some {
            least: even * 0.6,
            step: even / 10.0,
            levels: 8,
            is_sum: true,
            is_told: true,
        };
        let count = 2 + below(lot, 60);
        book(lot, &mut bits, count, wide, values);
    }
    bits.put(0, 6);
    bits.put(0, 16);
    let curves = 1 + below(lot, 3);
    bits.put(curves - 1, 6);
    for _ in 0..curves {
        curve(lot, &mut bits, is_smooth, long);
    }
    fines(lot, &mut bits, channels, long);
    let ways = 1 + below(lot, 3);
    ways_of(lot, &mut bits, channels, (curves, ways));
    // (As many as the bits can say, so that no packet asks for another.)
    let modes = 1 << below(lot, 3);
    bits.put(modes - 1, 6);
    for _ in 0..modes {
        bits.put(below(lot, 2), 1);
        bits.put(0, 32);
        bits.put(below(lot, ways), 8);
    }
    bits.put(1, 1);
    let named = |number: u8, own: Vec<u8>| [&[number], &b"vorbis"[..], &own].concat();
    Stream { first: named(1, first.all), third: named(5, bits.all) }
}

/// Packets of any bits, some of them short.
fn packets(number: u32) -> Vec<Vec<u8>> {
    let mut lot = Lot(number.wrapping_mul(0x5851_F42D) | 1);
    let mut all = Vec::new();
    for _ in 0..40 {
        let long = 2 + below(&mut lot, 20) * below(&mut lot, 40);
        let mut own: Vec<u8> = (0..long).map(|_| lot.next().to_le_bytes()[1]).collect();
        // (What begins with a 1 is none of sound.)
        own[0] &= 0xFE;
        all.push(own);
    }
    all
}

/// One page of an Ogg (RFC 3533, 6).
fn page(to: &mut Vec<u8>, packet: &[u8], (kind, samples, number): (u8, u64, u32)) {
    let from = to.len();
    to.extend_from_slice(b"OggS\0");
    to.push(kind);
    to.extend_from_slice(&samples.to_le_bytes());
    to.extend_from_slice(&7u32.to_le_bytes());
    to.extend_from_slice(&number.to_le_bytes());
    to.extend_from_slice(&[0; 4]);
    let whole = packet.len() / 255;
    to.push(u8::try_from(whole + 1).unwrap());
    to.extend(std::iter::repeat_n(255, whole));
    to.push(u8::try_from(packet.len() % 255).unwrap());
    to.extend_from_slice(packet);
    let mut sum = 0u32;
    for own in &to[from..] {
        sum ^= u32::from(*own) << 24;
        for _ in 0..8 {
            sum = sum << 1 ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
        }
    }
    to[from + 22..from + 26].copy_from_slice(&sum.to_le_bytes());
}

/// How much a sample may be off, of the loudest nearby.
const OFF: f32 = 2e-6;
/// How much it may be off where the loudest is 1000 times too loud and more.
const BEYOND: f32 = 60.0;

fn same(number: u32) -> usize {
    let own = stream(number);
    let packets = packets(number);
    let mut decoder = Decoder::of(&own.first, &own.third).unwrap();
    let channels = decoder.places().len();
    let mut file = Vec::new();
    page(&mut file, &own.first, (2, 0, 0));
    page(&mut file, b"\x03vorbis\0\0\0\0\0\0\0\0\x01", (0, 0, 1));
    page(&mut file, &own.third, (0, 0, 2));
    let mut all = Vec::new();
    let mut offs = Vec::new();
    let mut before = 0.0f32;
    for (packet, at) in packets.iter().zip(3..) {
        let own = decoder.frame(packet);
        assert!(!own.is_damaged);
        all.extend_from_slice(own.samples);
        // What 32 bits leave, of the loudest nearby, and what is cut off.
        let loud = own.samples.iter().fold(0.0f32, |all, own| all.max(own.abs()));
        offs.extend(own.samples.iter().map(|_| 1.01 + loud.max(before) * 32_767.0 * OFF));
        before = loud;
        let kind = if at == packets.len() + 2 { 4 } else { 0 };
        let samples = u64::try_from(all.len() / channels).unwrap();
        page(&mut file, packet, (kind, samples, u32::try_from(at).unwrap()));
    }
    let mut wanted = heard_by_libvorbis(&file);
    if channels == 3 {
        // (`FFmpeg` hands on the last two of these the wrong way round, if `libvorbis` decodes them. Its own decoder does not.)
        wanted.as_chunks_mut::<3>().0.iter_mut().for_each(|own| own.swap(1, 2));
    }
    assert_eq!(wanted.len(), all.len(), "{number}");
    for (((own, wanted), off), at) in all.iter().zip(&wanted).zip(offs).zip(0..) {
        let own = (own * 32_767.0).clamp(-32_768.0, 32_767.0);
        // (Where theirs is no number at all, or more than 32 bits can hold, this is what comes of it. Ours is silent, or as loud as can be.)
        if *wanted <= -32_768.0 && (own.abs() < f32::EPSILON || off > BEYOND) {
            continue;
        }
        assert!((own - wanted).abs() <= off, "{number}, {at}: {own} {wanted} {off}");
    }
    wanted.iter().filter(|own| **own != 0.0 && own.abs() < 32_767.0).count()
}

/// Every third has curves of the older kind.
#[test]
fn streams_by_lot() {
    let heard: Vec<usize> = (0..36).map(same).collect();
    // (Many of them have to be heard, or this would show nothing.)
    let (smooth, lines): (Vec<_>, Vec<_>) =
        heard.iter().enumerate().partition(|own| own.0 % 3 == 0);
    for own in [smooth, lines] {
        assert!(own.iter().filter(|own| *own.1 > 1000).count() * 2 > own.len(), "{heard:?}");
    }
}
