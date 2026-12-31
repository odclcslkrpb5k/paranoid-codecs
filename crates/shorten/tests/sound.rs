//! Files that were put together by lot, against what `FFmpeg` hears in them.
#![expect(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test fails so")]

use paranoid_film::{Container, Limits, Reader, Shown};
use paranoid_shorten::{Decoder, Error, Info, Step};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Numbers by lot, the same each time.
struct Lot(u64);

impl Lot {
    fn below(&mut self, most: u32) -> u32 {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(most)).unwrap()
    }

    fn pick(&mut self, most: u32) -> usize {
        size(self.below(most))
    }

    /// From -most to most.
    fn around(&mut self, most: i32) -> i32 {
        self.below(most.unsigned_abs() * 2 + 1).cast_signed() - most
    }
}

fn size(own: u32) -> usize {
    usize::try_from(own).unwrap()
}

/// Writes bits, the first of each byte first.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn number(&mut self, low: u32, own: u32) {
        self.0.extend((0..own >> low).map(|_| false));
        self.0.push(true);
        self.0.extend((0..low).rev().map(|bit| own >> bit & 1 == 1));
    }

    fn signed(&mut self, low: u32, own: i32) {
        self.number(low + 1, (own << 1 ^ own >> 31).cast_unsigned());
    }

    /// With how many lowest bits it has before it.
    fn told(&mut self, version: u8, low: u32, own: u32) {
        if version > 0 {
            self.number(2, low);
        }
        self.number(low, own);
    }

    fn bytes(&self) -> Vec<u8> {
        self.0
            .chunks(8)
            .map(|own| (0..8).fold(0, |all, at| all << 1 | u8::from(own.get(at) == Some(&true))))
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct Kind {
    version: u8,
    /// 2: bytes; 3: pairs, the high one first; 5: the low one first.
    form: u32,
    channels: u32,
    block: u32,
    order: u32,
    means: u32,
}

/// The head of a WAV file.
fn wav(kind: Kind, samples: u32) -> Vec<u8> {
    let step = kind.channels * if kind.form < 3 { 1 } else { 2 };
    let long = samples * step;
    let mut own = b"RIFF".to_vec();
    own.extend((long + 36).to_le_bytes());
    own.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    own.extend(&kind.channels.to_le_bytes()[..2]);
    own.extend(44100u32.to_le_bytes());
    own.extend((44100 * step).to_le_bytes());
    own.extend(&step.to_le_bytes()[..2]);
    own.extend([if kind.form < 3 { 8 } else { 16 }, 0]);
    own.extend(b"data");
    own.extend(long.to_le_bytes());
    own
}

/// The head of an AIFF file, or of one that says how it is packed.
fn aiff(kind: Kind, samples: u32, packed: &[u8]) -> Vec<u8> {
    let mut own = b"FORM\0\0\xFF\xFFAIFF".to_vec();
    if !packed.is_empty() {
        own[11] = b'C';
    }
    // (Something before it that nobody wants, of an odd size.)
    own.extend(b"ANNO\0\0\0\x03hey\0COMM\0\0\0");
    own.push(18 + u8::try_from(packed.len()).unwrap());
    own.extend(&kind.channels.to_be_bytes()[2..]);
    own.extend(samples.to_be_bytes());
    own.extend(if kind.form < 3 { [0, 8] } else { [0, 16] });
    own.extend(b"\x40\x0E\xAC\x44\0\0\0\0\0\0");
    own.extend(packed);
    own.extend(b"SSND\0\0\xFF\0\0\0\0\0\0\0\0\0");
    own
}

fn begin(kind: Kind, head: &[u8]) -> Bits {
    let mut bits = Bits::default();
    for own in b"ajkg".iter().chain([&kind.version]) {
        bits.0.extend((0..8).rev().map(|bit| own >> bit & 1 == 1));
    }
    bits.told(kind.version, 4, kind.form);
    bits.told(kind.version, 0, kind.channels);
    if kind.version > 0 {
        bits.told(kind.version, 8, kind.block);
        bits.told(kind.version, 2, kind.order);
        bits.told(kind.version, 0, kind.means);
        bits.told(kind.version, 1, 0);
    }
    plain(&mut bits, head);
    bits
}

/// Bytes as they are.
fn plain(bits: &mut Bits, own: &[u8]) {
    bits.number(2, 9);
    bits.number(5, u32::try_from(own.len()).unwrap());
    for own in own {
        bits.number(8, (*own).into());
    }
}

/// So many blocks by lot, of all kinds; and how many samples they have.
fn blocks(bits: &mut Bits, kind: Kind, lot: &mut Lot, count: u32) -> u32 {
    let (mut block, mut all) = (kind.block, 0);
    for number in 0..count {
        if lot.below(6) == 0 {
            plain(bits, b"RIFF, and more");
        }
        if number + 1 == count && block > 1 {
            // (The last one is shorter.)
            bits.number(2, 5);
            block = 1 + lot.below(block - 1);
            // (The first version does not say with how many lowest bits it is.)
            bits.told(kind.version, if kind.version > 0 { 3 } else { 8 }, block);
        }
        for _ in 0..kind.channels {
            if lot.below(5) == 0 {
                bits.number(2, 6);
                bits.number(2, [0, 0, 1, 2, 3, 7, 1, 32][lot.pick(8)]);
            }
            // (Sums of sums of sums go past 32 bits in a long block, where what `FFmpeg` does is not defined.)
            let ways =
                if block > 300 { [0, 0, 1, 1, 2, 1, 7, 7, 8] } else { [0, 0, 1, 1, 2, 3, 7, 7, 8] };
            let way = ways[lot.pick(9)];
            bits.number(2, way);
            if way == 8 {
                continue;
            }
            // (The first version counts one more.)
            let low = lot.below(9);
            bits.number(3, low + u32::from(kind.version == 0));
            if way == 7 {
                let order = lot.below(kind.order + 1);
                bits.number(2, order);
                // (Of 32: together no more than that, or it grows without end.)
                for number in 0..order {
                    let most = if number < 24 { 24 / order.clamp(1, 24) } else { 0 };
                    bits.signed(5, lot.around(most.cast_signed()));
                }
            }
            for _ in 0..block {
                let most = if lot.below(300) == 0 { 9000 } else { 2 << low };
                bits.signed(low, lot.around(most));
            }
        }
        all += block;
    }
    all
}

/// What `FFmpeg` hears.
fn heard(file: &[u8], depth: u32) -> Vec<i32> {
    /// Tests run at the same time: each file has a number.
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let path =
        format!("{}/shorten-{}-{number}.shn", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, file).unwrap();
    let form = if depth == 8 { "u8" } else { "s16le" };
    let args = ["-loglevel", "error", "-nostdin", "-f", "shn", "-i", &path, "-f", form, "-"];
    let ended = Command::new("ffmpeg").args(args).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    let told = String::from_utf8_lossy(&ended.stderr);
    assert!(told.trim().is_empty(), "{told}");
    if depth == 8 {
        return ended.stdout.iter().map(|own| i32::from(*own) - 128).collect();
    }
    ended.stdout.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own).into()).collect()
}

/// All sound, given `more` bytes more each time that some are wanted; and whether it ended as it should.
fn sound(file: &[u8], more: usize) -> (Info, Vec<i32>, bool) {
    let mut long = 0;
    let mut decoder = loop {
        long += more;
        match Decoder::new(&file[..long.min(file.len())]) {
            Err(Error::Short) => assert!(long < file.len()),
            own => break own.unwrap(),
        }
    };
    let (mut all, mut to) = (Vec::new(), long);
    let info = *decoder.info();
    loop {
        let from = usize::try_from(decoder.at()).unwrap();
        let end = to.clamp(from, file.len());
        match decoder.step(&file[from..end], end == file.len()) {
            Step::Sound(own) => {
                assert_eq!(own.time, u64::try_from(all.len() / info.channels).unwrap());
                assert_eq!(own.places.len(), info.channels);
                all.extend_from_slice(own.samples);
            }
            Step::More => {
                assert!(end < file.len());
                to = end + more;
            }
            Step::End { is_whole } => return (info, all, is_whole),
        }
    }
}

fn all_kinds() -> impl Iterator<Item = Kind> {
    let sizes = [(256, 0, 4), (256, 16, 4), (100, 64, 0), (1000, 3, 1), (64, 32, 40), (2000, 8, 7)];
    (0..4u8).flat_map(move |version| {
        [2, 3, 5].into_iter().flat_map(move |form| {
            sizes.into_iter().zip([1, 2, 3, 8, 2, 1]).map(
                move |((block, order, means), channels)| {
                    // (The first version says none of these.)
                    let (block, order, means) =
                        if version == 0 { (256, 0, 0) } else { (block, order, means) };
                    Kind { version, form, channels, block, order, means }
                },
            )
        })
    })
}

#[test]
fn files_by_lot_are_as_ffmpeg_hears_them() {
    let mut lot = Lot(1);
    // (Bytes in the first version: what their mean is there nobody says, and none is read.)
    for kind in all_kinds().filter(|own| own.version > 0 || own.form > 2) {
        for _ in 0..3 {
            let mut blocks_ = Bits::default();
            let count = 2 + lot.below(12);
            let samples = blocks(&mut blocks_, kind, &mut lot, count);
            // (`FFmpeg` takes bytes in the order in which it is told that they were taken, whatever kind of file it was.)
            let head = if kind.form == 3 { aiff(kind, samples, b"") } else { wav(kind, samples) };
            let mut bits = begin(kind, &head);
            bits.0.extend(blocks_.0);
            plain(&mut bits, b"LIST");
            bits.number(2, 4);
            let file = bits.bytes();
            let (info, ours, is_whole) = sound(&file, 5000);
            let depth = if kind.form == 2 { 8 } else { 16 };
            let channels = size(kind.channels);
            assert_eq!(info, Info { channels, rate: 44100, depth, samples: Some(samples.into()) });
            assert_eq!(ours.len(), channels * size(samples));
            assert!(is_whole);
            let theirs = heard(&file, depth);
            let same = ours.iter().zip(&theirs).take_while(|(ours, theirs)| ours == theirs).count();
            assert!(
                ours == theirs,
                "{kind:?}: {same} of {} and {}: {:?} {:?}",
                ours.len(),
                theirs.len(),
                ours.get(same..same + 9),
                theirs.get(same..same + 9)
            );
            // However much is given at once.
            assert!(sound(&file, file.len()) == (info, ours.clone(), true), "{kind:?}");
            assert!(sound(&file, 1 + lot.pick(300)) == (info, ours, true), "{kind:?}");
        }
    }
}

/// A file with an order of bytes that its head does not have: what `FFmpeg` makes only for one kind is the same as with the right order.
#[test]
fn bytes_the_other_way_round_are_turned() {
    let mut lot = Lot(2);
    let kind = Kind { version: 2, form: 5, channels: 2, block: 256, order: 0, means: 4 };
    let mut own = Bits::default();
    let samples = blocks(&mut own, kind, &mut lot, 9);
    own.number(2, 4);
    let file = |form: u32, head: &[u8]| {
        let mut bits = begin(Kind { form, ..kind }, head);
        bits.0.extend(&own.0);
        sound(&bits.bytes(), 1000).1
    };
    let right = file(5, &wav(kind, samples));
    let turned: Vec<i32> =
        right.iter().map(|own| i16::try_from(*own).unwrap().swap_bytes().into()).collect();
    assert!(right != turned, "of another order");
    let big = aiff(kind, samples, b"");
    assert!(file(3, &big) == right, "of another order");
    assert!(file(3, &aiff(kind, samples, b"NONE")) == right, "of another order");
    assert!(file(3, &aiff(kind, samples, b"sowt")) == turned, "of another order");
    assert!(file(5, &aiff(kind, samples, b"sowt")) == right, "of another order");
    assert!(file(5, &big) == turned, "of another order");
    assert!(file(3, &wav(kind, samples)) == turned, "of another order");
}

/// Bytes with a sign, as AIFF has them: the same steps make the same samples, around 0.
#[test]
fn bytes_with_a_sign_are_read() {
    let kind = Kind { version: 2, form: 1, channels: 1, block: 4, order: 0, means: 4 };
    let mut bits = begin(kind, &aiff(kind, 4, b""));
    bits.number(2, 1);
    bits.number(3, 5);
    for own in [100, -200, 228, 5] {
        bits.signed(5, own);
    }
    bits.number(2, 4);
    let (info, own, is_whole) = sound(&bits.bytes(), 100);
    assert!(is_whole && info.depth == 8);
    // (The last is louder than a byte can be.)
    assert_eq!(own, [100, -100, 127, 127]);
}

#[test]
fn where_a_file_is_cut_off_or_wrong_its_sound_ends() {
    let mut lot = Lot(3);
    let kind = Kind { version: 2, form: 5, channels: 2, block: 256, order: 8, means: 4 };
    let mut bits = begin(kind, &wav(kind, 0));
    let _samples = blocks(&mut bits, kind, &mut lot, 6);
    let mut wrong = bits.bytes();
    bits.number(2, 4);
    let file = bits.bytes();
    let (info, all, is_whole) = sound(&file, 1000);
    assert!(is_whole && info.samples.is_none());
    for long in (100..file.len() - 3).step_by(7) {
        let (_, own, is_whole) = sound(&file[..long], 1000);
        assert!(!is_whole && own.len() < all.len() && all.starts_with(&own));
    }
    // (Zeros for ever: a number without an end.)
    wrong.extend(vec![0; 300_000]);
    let (_, own, is_whole) = sound(&wrong, 10_000);
    assert!(!is_whole && own == all);
    let mut decoder = Decoder::new(&wrong).unwrap();
    while matches!(
        decoder.step(&wrong[usize::try_from(decoder.at()).unwrap()..], false),
        Step::Sound(_)
    ) {}
    assert_eq!(decoder.step(&[], false), Step::End { is_whole: false });
    // What is no such file, and what is too short to tell.
    assert_eq!(Decoder::new(b"ajk").unwrap_err(), Error::Short);
    assert_eq!(Decoder::new(b"ajx").unwrap_err(), Error::Unknown);
    assert_eq!(Decoder::new(&file[..60]).unwrap_err(), Error::Short);
    for own in [
        Kind { channels: 9, ..kind },
        Kind { order: 65, ..kind },
        Kind { form: 4, ..kind },
        Kind { form: 2, ..kind },
        Kind { version: 4, ..kind },
    ] {
        let file = begin(own, &wav(kind, 1)).bytes();
        assert_eq!(Decoder::new(&file).unwrap_err(), Error::Unknown, "{own:?}");
    }
}

#[test]
fn a_copy_goes_on_from_where_it_was_made() {
    let mut lot = Lot(4);
    let kind = Kind { version: 2, form: 5, channels: 2, block: 256, order: 16, means: 4 };
    let mut bits = begin(kind, &wav(kind, 0));
    let _samples = blocks(&mut bits, kind, &mut lot, 20);
    bits.number(2, 4);
    let file = bits.bytes();
    let mut decoder = Decoder::new(&file).unwrap();
    let mut places = vec![];
    let mut all = vec![];
    let step = |decoder: &mut Decoder| {
        let from = usize::try_from(decoder.at()).unwrap();
        match decoder.step(&file[from..], true) {
            Step::Sound(own) => Some((own.time, own.samples.to_vec())),
            Step::More | Step::End { .. } => None,
        }
    };
    loop {
        places.push(decoder.clone());
        let Some(own) = step(&mut decoder) else { break };
        all.push(own);
    }
    assert_eq!(all.len(), 20);
    for (mut place, own) in places.into_iter().zip(all).rev() {
        assert!(step(&mut place).unwrap() == own, "another sound");
    }
}

#[test]
fn a_file_is_found_as_one_sample() {
    let mut lot = Lot(5);
    let kind = Kind { version: 2, form: 5, channels: 2, block: 256, order: 0, means: 4 };
    let mut own = Bits::default();
    let samples = blocks(&mut own, kind, &mut lot, 12);
    own.number(2, 4);
    // (The second one's length was not known when it was written.)
    for (head, told) in [
        (wav(kind, samples), Some(samples.into())),
        (wav(kind, 0), None),
        (aiff(kind, samples, b""), Some(samples.into())),
    ] {
        let mut bits = begin(kind, &head);
        bits.0.extend(&own.0);
        let file = bits.bytes();
        let long = u64::try_from(file.len()).unwrap();
        let mut reading = Reader::new(long, Limits { range: 0, index: 1 << 20 });
        while let Some(own) = reading.wants() {
            let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
            reading.give(&file[own]).unwrap();
        }
        let found = reading.film();
        assert_eq!(found.container(), Some(Container::Shorten));
        let track = &found.tracks()[0];
        let sound = track.sound.unwrap();
        assert_eq!((track.codec, track.ends), (*b"ajkg", told));
        assert_eq!((sound.channels, sound.rate, sound.bits), (2, 44100, 16));
        let one = found.sample(0, 0).unwrap();
        assert_eq!((one.at, size(one.size), one.shown, one.until), (0, file.len(), 0, told));
        assert_eq!(one.begins, Some(true));
        assert!(found.sample(0, 1).is_none());
        assert_eq!(found.at(0, 1000), Shown::Sample(0));
    }
}
