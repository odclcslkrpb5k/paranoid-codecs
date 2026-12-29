//! Packed frames are made here by lot, with all that they can have, and have to come out as what went in. `DSD_FILES` names a folder for them, for
//! MPEG's own program.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unreachable,
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: small made streams, where a failure is a test failure"
)]

use paranoid_dsd::{Decoder, Error, Form, Past};
use std::process::Command;

/// Numbers by lot, the same ones for the same seed (Knuth's MMIX).
struct Lot(u64);

impl Lot {
    fn below(&mut self, most: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % most
    }

    fn from(&mut self, least: i32, most: i32) -> i32 {
        least + i32::try_from(self.below(usize::try_from(most - least + 1).unwrap())).unwrap()
    }

    fn one_in(&mut self, most: usize) -> bool {
        self.below(most) == 0
    }
}

/// How many bits a number has that is no higher than this.
fn width(most: usize) -> u32 {
    most.bit_width()
}

#[derive(Default)]
struct Pen(Vec<bool>);

impl Pen {
    fn put(&mut self, own: usize, count: u32) {
        self.0.extend((0..count).rev().map(|at| own >> at & 1 == 1));
    }

    fn signed(&mut self, own: i32, count: u32) {
        self.put(usize::try_from(own & ((1 << count) - 1)).unwrap(), count);
    }

    fn number(&mut self, own: i32, low: u32) {
        let size = usize::try_from(own.abs()).unwrap();
        self.0.extend((0..size >> low).map(|_| false));
        self.0.push(true);
        self.put(size & ((1 << low) - 1), low);
        if own != 0 {
            self.0.push(own < 0);
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let one = |own: &[bool]| {
            own.iter().zip(0..8).fold(0, |sum, (own, at)| sum | u8::from(*own) << (7 - at))
        };
        self.0.chunks(8).map(one).collect()
    }
}

/// For each channel, up to which byte a part goes, and which filter or table it has.
type Rows = Vec<Vec<(usize, usize)>>;

/// Parts of a frame, which are written.
fn parts(
    lot: &mut Lot,
    pen: &mut Pen,
    channels: usize,
    long: usize,
    (most, least): (usize, usize),
) -> Rows {
    let all = long - least;
    let is_same = lot.one_in(2);
    pen.put(is_same.into(), 1);
    let unit = [1, 3, least, all / 5, all][lot.below(5)];
    let mut is_told = false;
    let mut rows: Rows = Vec::new();
    for channel in 0..channels {
        if channel > 0 && is_same {
            rows.push(rows[0].clone());
            continue;
        }
        let (mut at, mut left, mut own) = (0, all, Vec::new());
        for _ in 1..=lot.below(most) {
            let few = least.div_ceil(unit);
            if few * unit > left {
                break;
            }
            pen.put(0, 1);
            if !is_told {
                pen.put(unit, width(all));
                is_told = true;
            }
            let units = few + lot.below(left / unit - few + 1);
            pen.put(units, width(left / unit));
            at += units * unit;
            left -= units * unit;
            own.push((at, 0));
        }
        pen.put(1, 1);
        own.push((long, 0));
        rows.push(own);
    }
    rows
}

/// Which filter or table each part has, which is written. Returns how many there are.
fn map(lot: &mut Lot, pen: &mut Pen, rows: &mut Rows) -> usize {
    let is_same = lot.one_in(2) && rows.iter().all(|own| own.len() == rows[0].len());
    pen.put(is_same.into(), 1);
    let most = 2 * rows.len();
    let mut count = 0;
    for channel in 0..rows.len() {
        for part in 0..rows[channel].len() {
            if channel > 0 && is_same {
                rows[channel][part].1 = rows[0][part].1;
                continue;
            }
            let own = lot.below((count + 1).min(most));
            pen.put(own, width(count));
            rows[channel][part].1 = own;
            count = count.max(own + 1);
        }
    }
    count
}

/// Numbers of a filter or a table, written in any of four ways.
fn numbers(
    lot: &mut Lot,
    pen: &mut Pen,
    own: &[i32],
    by: [&[i32]; 3],
    whole: impl Fn(&mut Pen, i32),
) {
    let which = lot.below(4);
    if which == 3 || by[which].len() >= own.len() {
        pen.put(0, 1);
        for own in own {
            whole(pen, *own);
        }
        return;
    }
    let by = by[which];
    pen.put(1, 1);
    pen.put(which, 2);
    let low = lot.below(8);
    for at in 0..own.len() {
        if at < by.len() {
            whole(pen, own[at]);
            continue;
        }
        if at == by.len() {
            pen.put(low, 3);
        }
        let guess: i32 = by.iter().zip(1..).map(|(by, back)| by * own[at - back]).sum();
        // (As the format's own program has it, whose division goes toward 0.)
        let guess = if guess >= 0 { -((guess + 4) / 8) } else { (3 - guess) / 8 };
        pen.number(own[at] - guess, u32::try_from(low).unwrap());
    }
}

/// Bits that take less room the likelier they are.
struct Coder {
    pen: Pen,
    low: u32,
    range: u32,
}

impl Coder {
    fn put(&mut self, own: bool, zeros: i32) {
        let part = self.range >> 8 | self.range >> 7 & 1;
        let zeros = part * u32::try_from(zeros).unwrap();
        let ones = self.range - zeros;
        if own {
            self.range = ones;
        } else {
            self.low += ones;
            self.range = zeros;
        }
        self.carry();
        while self.range < 2048 {
            self.range <<= 1;
            self.pen.0.push(self.low & 2048 != 0);
            self.low = (self.low & 2047) << 1;
        }
    }

    /// What is more than 12 bits goes to those that were written.
    fn carry(&mut self) {
        if self.low < 4096 {
            return;
        }
        self.low -= 4096;
        for own in self.pen.0.iter_mut().rev() {
            *own = !*own;
            if *own {
                return;
            }
        }
        unreachable!("nowhere to carry to");
    }
}

/// Packs a frame: bytes of each channel, one after the other. If it is to be simple, no channel has parts: `FFmpeg` reads no others, and expects one bit
/// too many of a table that has one number alone.
fn pack(lot: &mut Lot, own: &[u8], channels: usize, is_simple: bool) -> Vec<u8> {
    let long = own.len() / channels;
    let mut pen = Pen::default();
    pen.put(1, 1);
    let is_same = is_simple || lot.one_in(3);
    pen.put(is_same.into(), 1);
    let mut filters = if is_simple {
        pen.put(0b11, 2);
        vec![vec![(long, 0)]; channels]
    } else {
        parts(lot, &mut pen, channels, long, (4, 128))
    };
    let mut tables =
        if is_same { filters.clone() } else { parts(lot, &mut pen, channels, long, (8, 4)) };
    let as_filters = (is_simple || lot.one_in(2))
        && filters.iter().zip(&tables).all(|own| own.0.len() == own.1.len());
    pen.put(as_filters.into(), 1);
    let count = map(lot, &mut pen, &mut filters);
    let of_tables = if as_filters {
        for (to, own) in tables.iter_mut().zip(&filters) {
            to.iter_mut().zip(own).for_each(|(to, own)| to.1 = own.1);
        }
        count
    } else {
        map(lot, &mut pen, &mut tables)
    };
    let half: Vec<bool> = (0..channels).map(|_| lot.one_in(2)).collect();
    pen.0.extend(&half);
    let mut taps = Vec::new();
    for _ in 0..count {
        let most = [255, 20, 3][lot.below(3)];
        let size = [1, 2, 4, 8, 77, 128][lot.below(6)];
        let mut own: Vec<i32> =
            (0..size).map(|_| lot.from(-most - i32::from(most == 255), most)).collect();
        // (The next bit is mostly another one: that is guessed rightly.)
        own[0] = own[0].min(-1);
        pen.put(size - 1, 7);
        numbers(lot, &mut pen, &own, [&[-8], &[-16, 8], &[-9, -5, 6]], |pen, own| {
            pen.signed(own, 9);
        });
        taps.push(own);
    }
    let mut likely = Vec::new();
    for _ in 0..of_tables {
        let size = [2, 3, 4, 40, 64, 1][lot.below(if is_simple { 5 } else { 6 })];
        let own: Vec<i32> =
            (0..size).map(|at| if size == 1 { 128 } else { lot.from(1, 128 - at) }).collect();
        pen.put(usize::try_from(size).unwrap() - 1, 6);
        if size > 1 {
            numbers(lot, &mut pen, &own, [&[-8], &[-16, 8], &[-24, 24, -8]], |pen, own| {
                pen.put(usize::try_from(own - 1).unwrap(), 7);
            });
        }
        likely.push(own);
    }
    pen.put(0, 1);
    let mut coder = Coder { pen, low: 0, range: 4095 };
    let first = (0..7).fold(0, |sum, at| sum | (taps[0][0] >> at & 1) << (6 - at)) + 1;
    coder.put(lot.one_in(2), first);
    let mut past = vec![[0i32; 128]; channels];
    for past in &mut past {
        // (Ones and zeros have taken turns before; the latest was a zero.)
        past.iter_mut().zip(0..).for_each(|(to, at)| *to = if at % 2 == 1 { 1 } else { -1 });
    }
    let halves: Vec<usize> = (0..channels)
        .map(|own| if half[own] { taps[filters[own][0].1].len() } else { 0 })
        .collect();
    let of = |rows: &Rows, channel: usize, at: usize| {
        rows[channel].iter().find(|own| at < own.0).unwrap().1
    };
    for at in 0..long * 8 {
        for channel in 0..channels {
            let bit = own[at / 8 * channels + channel] >> (7 - at % 8) & 1 == 1;
            let taps = &taps[of(&filters, channel, at / 8)];
            let past = &mut past[channel];
            let guess: i32 = taps.iter().zip(&*past).map(|(by, own)| by * own).sum();
            let zeros = if at < halves[channel] {
                128
            } else {
                let table = &likely[of(&tables, channel, at / 8)];
                table[usize::try_from(guess.abs() >> 3).unwrap().min(table.len() - 1)]
            };
            coder.put(bit != (guess < 0), zeros);
            past.copy_within(..127, 1);
            past[0] = if bit { 1 } else { -1 };
        }
    }
    coder.pen.put(usize::try_from(coder.low).unwrap(), 12);
    coder.pen.bytes()
}

/// Sound of so many bytes for each channel: waves as few bits as can be tell them, and what is left goes on to the next.
fn waves(lot: &mut Lot, channels: usize, long: usize) -> Vec<u8> {
    let mut all = vec![0; channels * long];
    for channel in 0..channels {
        let turn = f64::from(lot.from(1, 40)) / 10_000.0;
        let (mut one, mut two) = (0.0, 0.0);
        for at in 0..long * 8 {
            let own = 0.5 * (f64::from(u32::try_from(at).unwrap()) * turn).sin();
            let is_one = two >= 0.0;
            let out = if is_one { 1.0 } else { -1.0 };
            one += own - out;
            two += one - out;
            all[at / 8 * channels + channel] |= u8::from(is_one) << (7 - at % 8);
        }
    }
    all
}

/// Bytes of a packed frame at the rate of the tests, for each channel. (Its rate is 75 times that.)
const LONG: usize = 600;

fn decoder(form: Form, channels: usize) -> Decoder {
    let rate = 75 * u32::try_from(LONG).unwrap();
    Decoder::new(form, u32::try_from(channels).unwrap(), rate).unwrap()
}

#[test]
fn what_is_packed_comes_out_as_it_went_in() {
    let mut lot = Lot(1);
    for number in 0..150 {
        let channels = 1 + number % 6;
        let own = waves(&mut lot, channels, LONG);
        let packet = pack(&mut lot, &own, channels, false);
        let (mut one, mut other) =
            (decoder(Form::Packed, channels), decoder(Form::Plain, channels));
        let is = one.frame(&packet).unwrap();
        assert!(!is.is_damaged && is.bits == own, "{number}");
        assert_eq!(is, other.frame(&own).unwrap());
    }
}

/// A frame that would be longer if it were packed is as it is, after a byte.
#[test]
fn what_is_not_packed() {
    let own = waves(&mut Lot(3), 2, LONG);
    let mut decoder = decoder(Form::Packed, 2);
    for (head, is_damaged) in [(0, false), (0x40, false), (1, true)] {
        let packet = [&[head][..], &own].concat();
        let is = decoder.frame(&packet).unwrap();
        assert_eq!((is.is_damaged, is.bits == own), (is_damaged, !is_damaged));
    }
}

#[test]
fn what_is_cut_off_or_goes_on_is_silent_and_as_long() {
    let mut lot = Lot(5);
    for channels in [1, 2, 6] {
        let own = waves(&mut lot, channels, LONG);
        let packet = pack(&mut lot, &own, channels, false);
        let mut decoder = decoder(Form::Packed, channels);
        let more = [&packet[..], &[0x55, 1]].concat();
        for packet in [&more[..], &packet[..packet.len() / 9], &packet[..1], &[]] {
            let is = decoder.frame(packet).unwrap();
            assert!(is.is_damaged && is.bits.iter().all(|own| *own == 0x55));
            assert_eq!(is.samples.len(), LONG * channels);
        }
        // Nothing is left of it in the next one.
        assert!(!decoder.frame(&packet).unwrap().is_damaged);
        // Silence is silent from the eighth sample on.
        let is = decoder.frame(&[]).unwrap();
        assert!(is.samples[7 * channels..].iter().all(|own| own.abs() <= 1));
    }
}

#[test]
fn bytes_in_any_pieces() {
    let own = waves(&mut Lot(7), 2, LONG);
    let mut decoder = decoder(Form::Plain, 2);
    let whole = decoder.frame(&own).unwrap().samples.to_vec();
    decoder.reset();
    let mut parts = Vec::new();
    for own in own.chunks(94) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert_eq!(whole, parts);
    // One of two channels is missing at the end: that byte is left away.
    let is = decoder.frame(&own[..5]).unwrap();
    assert!(is.is_damaged && is.samples.len() == 4);
    // Who lands a packet later hears the same after it.
    decoder.reset();
    decoder.frame(&own[..200]).unwrap();
    assert_eq!(decoder.frame(&own[200..]).unwrap().samples, &whole[200..]);
    // Each channel has a filter of its own.
    let mut past = Past::default();
    let other: Vec<i32> = own.iter().skip(1).step_by(2).map(|own| past.sample(*own)).collect();
    assert!(whole.iter().skip(1).step_by(2).eq(&other));
}

#[test]
fn sound_that_there_is_not() {
    let is_invalid =
        |form, channels, rate| matches!(Decoder::new(form, channels, rate), Err(Error::Invalid(_)));
    assert!(is_invalid(Form::Plain, 0, 352_800) && is_invalid(Form::Plain, 7, 352_800));
    assert!(is_invalid(Form::Plain, 2, 0) && is_invalid(Form::Plain, 2, 2_822_401));
    assert!(is_invalid(Form::Packed, 2, 352_801) && !is_invalid(Form::Plain, 2, 352_801));
    assert!(!is_invalid(Form::Packed, 6, 2_822_400));
}

/// A file (DSDIFF) of two channels as SACDs have them.
fn file(name: [u8; 4], sound: &[u8]) -> Vec<u8> {
    let chunk = |name: &[u8; 4], own: &[u8]| {
        let size = u64::try_from(own.len()).unwrap();
        [&name[..], &size.to_be_bytes(), own, &vec![0; own.len() % 2]].concat()
    };
    let about = [
        b"SND ".to_vec(),
        chunk(b"FS  ", &2_822_400u32.to_be_bytes()),
        chunk(b"CHNL", b"\0\x02SLFTSRGT"),
        chunk(b"CMPR", &[&name[..], b"\0"].concat()),
    ];
    let all = [
        b"DSD ".to_vec(),
        chunk(b"FVER", &[1, 5, 0, 0]),
        chunk(b"PROP", &about.concat()),
        chunk(&name, sound),
    ];
    chunk(b"FRM8", &all.concat())
}

fn heard(file: &[u8], name: &str) -> Vec<u8> {
    let path = std::env::temp_dir().join(format!("paranoid-dsd-{}-{name}.dff", std::process::id()));
    std::fs::write(&path, file).unwrap();
    let args = ["-v", "error", "-nostdin", "-i", path.to_str().unwrap(), "-f", "f32le", "-"];
    let made = Command::new("ffmpeg").args(args).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(made.status.success() && made.stderr.is_empty(), "{}", made.stderr.escape_ascii());
    made.stdout
}

/// `FFmpeg` hears in what is packed here what it hears in what went in.
#[test]
fn others_read_what_is_packed_here() {
    let mut lot = Lot(9);
    let (mut one, mut other) = (Vec::new(), Vec::new());
    for _ in 0..12 {
        let own = waves(&mut lot, 2, 4704);
        let packet = pack(&mut lot, &own, 2, true);
        one.extend(b"DSTF");
        one.extend(u64::try_from(packet.len()).unwrap().to_be_bytes());
        one.extend(&packet);
        one.resize(one.len().next_multiple_of(2), 0);
        other.extend(own);
    }
    let (one, other) =
        (heard(&file(*b"DST ", &one), "packed"), heard(&file(*b"DSD ", &other), "plain"));
    assert_eq!(one.len(), 12 * 4704 * 2 * 4);
    assert!(one.eq(&other));
}

/// Writes frames of all kinds for MPEG's own program, if a folder is named, and small ones for the fuzz target. Of the former how many channels, how long the packet is, that, and what went in.
#[test]
fn files_for_the_formats_own_program() {
    let Ok(folder) = std::env::var("DSD_FILES") else { return };
    let mut lot = Lot(11);
    for number in 0..12 {
        let (channels, long) = ([1, 2, 6][number % 3], [200, 256, 300, LONG][number % 4]);
        let own = waves(&mut lot, channels, long);
        let packet = pack(&mut lot, &own, channels, false);
        std::fs::write(format!("{folder}/small-{channels}-{long}"), packet).unwrap();
    }
    for number in 0..60 {
        let channels = 1 + number % 6;
        let own = waves(&mut lot, channels, 4704);
        let packet = pack(&mut lot, &own, channels, false);
        let head = [channels, packet.len()].map(|own| u32::try_from(own).unwrap().to_le_bytes());
        std::fs::write(format!("{folder}/{number}"), [&head.concat()[..], &packet, &own].concat())
            .unwrap();
    }
}
