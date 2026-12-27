//! Sound that `FFmpeg` writes: what comes out is what went in, to the last bit. And frames made by lot, of all that can be stored, against what `FFmpeg`
//! makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;

use made::{Heard, Lot, Sound, sound, wanted, written};
use paranoid_alac::{Decoder, Error, Place};

fn read(sound: &Sound, channels: usize, depth: u32) -> Vec<i32> {
    let mut decoder = Decoder::new(&sound.head).unwrap();
    assert_eq!((decoder.info().channels, decoder.info().depth), (channels, depth));
    let mut all = Vec::new();
    for (at, own) in sound.frames.iter().enumerate() {
        let own = decoder.frame(own);
        assert!(!own.is_damaged, "frame {at} of {channels} {depth}");
        assert!(own.places.len() == channels && own.places.is_sorted());
        all.extend_from_slice(own.samples);
    }
    all
}

/// (Not all at once: that would be long to read.)
fn assert_same(own: &[i32], wanted: &[i32], what: &str) {
    let wrong = own.iter().zip(wanted).position(|(own, wanted)| own != wanted);
    assert_eq!((wrong, own.len()), (None, wanted.len()), "{what}");
}

fn same(heard: Heard, channels: usize, depth: u32, more: &str) {
    let own = sound(heard, channels, depth, 10_000);
    let what = format!("{heard:?} {channels} {depth} {more}");
    assert_same(&read(&written(&own, channels, depth, more), channels, depth), &own, &what);
}

#[test]
fn all_that_ffmpeg_writes() {
    for depth in [16, 24] {
        for channels in 1..=8 {
            for heard in [Heard::Notes, Heard::Rough, Heard::Noise, Heard::Nothing] {
                same(heard, channels, depth, "");
            }
        }
        for order in [1, 2, 3, 4, 5, 8, 9, 30] {
            let more = format!("-min_prediction_order {order} -max_prediction_order {order}");
            same(Heard::Notes, 2, depth, &more);
        }
        for level in 0..=2 {
            same(Heard::Notes, 2, depth, &format!("-compression_level {level}"));
        }
    }
}

/// Writes bits, the first of each byte first.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    count: u32,
}

impl Bits {
    fn put(&mut self, own: u32, bits: u32) {
        for bit in (0..bits).rev() {
            if self.count.is_multiple_of(8) {
                self.out.push(0);
            }
            *self.out.last_mut().unwrap() |= u8::try_from(own.checked_shr(bit).unwrap_or(0) & 1)
                .unwrap()
                << (7 - self.count % 8);
            self.count += 1;
        }
    }
}

/// One number, by how many low bits are due (`dyn_code` and `dyn_code_32bit` in Apple's program).
fn number(bits: &mut Bits, own: u32, low: u32, long: u32) {
    let each = (1 << low) - 1;
    let ones = own / each;
    if ones > 8 {
        bits.put(0x1FF, 9);
        bits.put(own, long);
        return;
    }
    bits.put((1 << ones) - 1, ones);
    bits.put(0, 1);
    let rest = own % each;
    if low > 1 {
        // (No rest is a bit shorter.)
        if rest == 0 {
            bits.put(0, low - 1);
        } else {
            bits.put(rest + 1, low);
        }
    }
}

/// How much each sample of a channel is off, by chance: small and large, and none for a while (`dyn_comp`).
fn numbers(lot: &mut Lot, bits: &mut Bits, follow: u32, depth: u32) {
    let mut all = Vec::new();
    while all.len() < usize::try_from(LONG).unwrap() {
        let large =
            [0, 1, 2, 6, 10.min(depth - 2), depth - 2][usize::try_from(lot.next() % 6).unwrap()];
        for _ in 0..lot.next() % 60 {
            all.push(lot.next() & ((1 << large) - 1));
        }
    }
    all.truncate(usize::try_from(LONG).unwrap());
    let (mut mean, mut after_run, mut at) = (10u32, false, 0);
    while at < all.len() {
        // (After a run of zeros comes no zero: one less is stored.)
        let stored = if after_run { all[at].max(1) - 1 } else { all[at] };
        let own = stored + u32::from(after_run);
        number(bits, stored, ((mean >> 9) + 3).ilog2().min(14), depth);
        mean = if stored > 0xFFFF { 0xFFFF } else { follow * own + mean - ((follow * mean) >> 9) };
        at += 1;
        after_run = mean < 128 && at < all.len();
        if after_run {
            let run = all[at..].iter().take_while(|own| **own == 0).count();
            // (FFmpeg takes a run that goes to the end to be an error, but not one that ends a sample before.)
            let run = run.min(all.len() - at - 1);
            number(
                bits,
                u32::try_from(run).unwrap(),
                mean.leading_zeros() - 24 + ((mean + 16) >> 6),
                16,
            );
            at += run;
            mean = 0;
        }
    }
}

/// How many samples of each channel these frames have.
const LONG: u32 = 300;

/// A frame of all that can be said, and numbers by chance.
fn frame(lot: &mut Lot, channels: usize, depth: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    let pairs: &[bool] = match channels {
        1 => &[false],
        2 => &[true],
        3 => &[false, true],
        4 => &[false, true, false],
        5 => &[false, true, true],
        6 => &[false, true, true, false],
        7 => &[false, true, true, false, false],
        _ => &[false, true, true, true, false],
    };
    for pair in pairs {
        bits.put(u32::from(*pair), 3);
        bits.put(0, 16);
        let is_told = lot.next() % 2;
        bits.put(is_told, 1);
        let count = if *pair { 2 } else { 1 };
        // (Of two channels, 32 bits and one more would be too many.)
        let low =
            if depth < 24 { 0 } else { (lot.next() % 3).max(u32::from(depth == 32 && *pair)) };
        // (FFmpeg refuses two channels of 32 bits that are stored as they are.)
        let is_plain = lot.next().is_multiple_of(6) && (depth < 32 || !*pair);
        bits.put(if is_plain { 0 } else { low }, 2);
        bits.put(u32::from(is_plain), 1);
        if is_told == 1 {
            bits.put(LONG, 32);
        }
        if is_plain {
            for _ in 0..LONG * count * depth {
                bits.put(lot.next() % 2, 1);
            }
            continue;
        }
        // How the two are mixed: only of two.
        let (shift, part) = if *pair { (lot.next() % 8, lot.next() % 9) } else { (0, 0) };
        bits.put(shift, 8);
        bits.put(part, 8);
        let mut follows = Vec::new();
        for _ in 0..count {
            // (FFmpeg knows no other way than 0 and 15.)
            bits.put(if lot.next().is_multiple_of(3) { 15 } else { 0 }, 4);
            bits.put(lot.next() % 9 + 4, 4);
            // (Not 0: then the mean can be 0, for which FFmpeg reads a bit less than Apple's program.)
            let follow = lot.next() % 7 + 1;
            bits.put(follow, 3);
            follows.push(40 * follow / 4);
            let order = [0, 1, 4, 5, 8, 12, 30, 31][usize::try_from(lot.next() % 8).unwrap()];
            bits.put(order, 5);
            for _ in 0..order {
                // (Small, as real ones are: else all is as loud as can be at once.)
                bits.put((lot.next() % 200).wrapping_sub(100) & 0xFFFF, 16);
            }
        }
        for _ in 0..LONG * count * low * 8 {
            bits.put(lot.next() % 2, 1);
        }
        for follow in follows {
            numbers(lot, &mut bits, follow, depth - low * 8 + count - 1);
        }
    }
    bits.put(7, 3);

    bits.out
}

#[test]
fn frames_by_lot_are_as_ffmpeg_has_them() {
    let mut lot = Lot(77);

    for depth in [16, 24, 32] {
        for channels in 1..=8 {
            let mut head = LONG.to_be_bytes().to_vec();
            head.extend([0, u8::try_from(depth).unwrap(), 40, 10, 14]);
            head.push(u8::try_from(channels).unwrap());
            head.extend([0, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
            head.extend(48_000u32.to_be_bytes());
            let frames = (0..60).map(|_| frame(&mut lot, channels, depth)).collect();
            let sound = Sound { head, frames };
            let own = read(&sound, channels, depth);
            assert_same(
                &own,
                &wanted(&sound, channels, depth, LONG),
                &format!("{channels} {depth}"),
            );
        }
    }
}

#[test]
fn what_is_damaged_is_silent() {
    let own = sound(Heard::Notes, 2, 16, 4096);
    let sound = written(&own, 2, 16, "");
    let mut decoder = Decoder::new(&sound.head).unwrap();
    assert_eq!(decoder.frame(&sound.frames[0]).places, [Place::Left, Place::Right]);
    let frame = &sound.frames[0];
    for end in (0..frame.len() - 1).step_by(11) {
        let own = decoder.frame(&frame[..end]);
        assert!(
            own.is_damaged && own.samples.len() == 8192 && own.samples.iter().all(|own| *own == 0),
            "end {end}"
        );
    }
    // (There is no sum: a changed bit is not always noticed. But there is always sound, no longer than it should be.)
    let mut changed = frame.clone();
    for bit in (0..frame.len() * 8).step_by(17) {
        changed[bit / 8] ^= 1 << (bit % 8);
        assert!(decoder.frame(&changed).samples.len() <= 8192);
        changed[bit / 8] ^= 1 << (bit % 8);
    }
    assert_eq!(decoder.frame(frame).samples, own);
}

#[test]
fn what_a_file_says_of_itself() {
    let sound = written(&[0; 64], 2, 16, "");
    let info = *Decoder::new(&sound.head).unwrap().info();
    assert_eq!((info.long, info.rate, info.channels, info.depth), (4096, 48_000, 2, 16));
    // The numbers alone, and with a version before them, as Matroska and MP4 have them.
    let alone = &sound.head[sound.head.len() - 24..];
    assert_eq!(*Decoder::new(alone).unwrap().info(), info);
    assert_eq!(*Decoder::new(&[&[0; 4], alone].concat()).unwrap().info(), info);
    for (at, own) in [(0, 1), (4, 1), (5, 17), (8, 40), (9, 0), (9, 9)] {
        let mut bad = alone.to_vec();
        bad[at] = own;
        assert_eq!(Decoder::new(&bad).err(), Some(Error::Unknown), "{at} {own}");
    }
    assert!(Decoder::new(&alone[..23]).is_err());
}
