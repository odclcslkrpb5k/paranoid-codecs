//! MP4 and MOV, written here from a plain list of samples, which what is read is compared with.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::trivially_copy_pass_by_ref,
    reason = "a test: films written here and their comparison, where a failure is a test failure"
)]

use paranoid_film::{
    About, Colour, Container, Crop, Error, Fields, Film, Key, Kind, Limits, Reader, Sample, Shown,
    Value,
};
use proptest::prelude::*;
use std::process::Command;

/// A sample as it is written: its size, how long it is, how much later than decoded it is shown, and whether decoding can
/// begin with it.
#[derive(Debug, Clone, Copy)]
struct One {
    size: u32,
    long: u32,
    later: i32,
    begins: bool,
}

fn one(size: u32, long: u32, later: i32, begins: bool) -> One {
    One { size, long, later, begins }
}

fn four(own: usize) -> [u8; 4] {
    u32::try_from(own).unwrap().to_be_bytes()
}

fn pack(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let inside = parts.concat();
    [&four(inside.len() + 8)[..], kind, &inside].concat()
}

fn fours(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|own| own.to_be_bytes()).collect()
}

/// What a film is written with, besides its samples.
#[derive(Debug, Clone)]
struct How {
    /// Samples in each chunk, the last number for all that follow.
    chunks: Vec<u32>,
    /// Bytes between chunks.
    apart: usize,
    is_long: bool,
    /// Bits of a size, or 0 for one size of all.
    bits: u32,
    head: Vec<u8>,
    edits: Vec<(u32, i32)>,
    matrix: [i32; 4],
    handler: [u8; 4],
    form: Vec<u8>,
    /// Boxes among the tables, after all others.
    more: Vec<u8>,
    is_last: bool,
}

/// A picture's description: 1280 by 720, and what boxes follow.
fn picture(codec: &[u8; 4], boxes: &[&[u8]]) -> Vec<u8> {
    let mut own = vec![0; 78];
    own[7] = 1;
    own[24..28].copy_from_slice(&[5, 0, 2, 0xD0]);
    pack(codec, &[&own, &boxes.concat()])
}

impl Default for How {
    fn default() -> Self {
        Self {
            chunks: vec![3],
            apart: 5,
            is_long: false,
            bits: 32,
            head: pack(b"ftyp", &[b"isom\0\0\0\0"]),
            edits: Vec::new(),
            matrix: [1, 0, 0, 1],
            handler: *b"vide",
            form: picture(b"av01", &[&pack(b"av1C", &[&[0x81, 5]])]),
            more: Vec::new(),
            is_last: true,
        }
    }
}

const SECOND: u32 = 24000;
/// The film's own units a second: a quarter of a track's.
const FILM: u32 = 6000;

/// Runs of numbers that are alike, as `stts` and `ctts` have them.
fn runs(all: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut own: Vec<[u32; 2]> = Vec::new();
    for value in all {
        match own.last_mut() {
            Some(last) if last[1] == value => last[0] += 1,
            _ => own.push([1, value]),
        }
    }
    own.concat()
}

fn table(kind: &[u8; 4], width: usize, own: &[u32]) -> Vec<u8> {
    pack(kind, &[&[0; 4], &four(own.len() / width), &fours(own)])
}

/// `stbl`, of samples whose chunks begin at `begins`.
fn tables(all: &[One], how: &How, begins: &[usize]) -> Vec<u8> {
    let mut parts = vec![pack(b"stsd", &[&[0; 4], &four(1), &how.form])];
    parts.push(table(b"stts", 2, &runs(all.iter().map(|own| own.long))));
    if all.iter().any(|own| own.later != 0) {
        parts.push(table(b"ctts", 2, &runs(all.iter().map(|own| own.later.cast_unsigned()))));
    }
    if all.iter().any(|own| !own.begins) {
        let keys = (1..).zip(all).filter(|own| own.1.begins).map(|own| own.0);
        parts.push(table(b"stss", 1, &keys.collect::<Vec<_>>()));
    }
    let chunks = (1..).zip(&how.chunks).flat_map(|(number, count)| [number, *count, 1]);
    parts.push(table(b"stsc", 3, &chunks.collect::<Vec<_>>()));
    let count = four(all.len());
    let sizes = all.iter().map(|own| own.size);
    parts.push(match how.bits {
        0 => pack(b"stsz", &[&[0; 4], &fours(&[all[0].size]), &count]),
        32 => pack(b"stsz", &[&[0; 8], &count, &fours(&sizes.collect::<Vec<_>>())]),
        bits => {
            let nibbles: Vec<u8> = sizes
                .flat_map(|own| (0..bits / 4).rev().map(move |by| (own >> (by * 4)) as u8 & 15))
                .collect();
            let bytes: Vec<u8> =
                nibbles.chunks(2).map(|own| own[0] << 4 | own.get(1).unwrap_or(&0)).collect();
            pack(b"stz2", &[&[0; 4], &fours(&[bits]), &count, &bytes])
        }
    });
    parts.push(if how.is_long {
        let own: Vec<u8> = begins.iter().flat_map(|own| (*own as u64).to_be_bytes()).collect();
        pack(b"co64", &[&[0; 4], &four(begins.len()), &own])
    } else {
        let own: Vec<u32> = begins.iter().map(|own| u32::try_from(*own).unwrap()).collect();
        table(b"stco", 1, &own)
    });
    pack(b"stbl", &[&parts.concat(), &how.more])
}

fn trak(id: u32, all: &[One], how: &How, begins: &[usize]) -> Vec<u8> {
    let [a, b, c, d] = how.matrix.map(|own| (own * 0x1_0000).cast_unsigned());
    let mut head = fours(&[3, 0, 0, id, 0, 0, 0, 0, 0, 0]);
    head.extend(fours(&[a, b, 0, c, d, 0, 0, 0, 0x4000_0000, 1280 << 16, 720 << 16]));
    let edits: Vec<u32> =
        (how.edits.iter()).flat_map(|own| [own.0, own.1.cast_unsigned(), 0x1_0000]).collect();
    let edits =
        if edits.is_empty() { Vec::new() } else { pack(b"edts", &[&table(b"elst", 3, &edits)]) };
    // (`deu`, in five bits for each letter.)
    let times = pack(b"mdhd", &[&fours(&[0, 0, 0, SECOND, 0]), &0x10B5u16.to_be_bytes(), &[0; 2]]);
    let handler = pack(b"hdlr", &[&[0; 8], &how.handler, &[0; 13]]);
    let inside = pack(b"minf", &[&tables(all, how, begins)]);
    pack(b"trak", &[&pack(b"tkhd", &[&head]), &edits, &pack(b"mdia", &[&times, &handler, &inside])])
}

fn moov(traks: &[u8], more: &[u8]) -> Vec<u8> {
    let head = pack(b"mvhd", &[&fours(&[0, 0, 0, FILM, 0]), &[0; 80]]);
    pack(b"moov", &[&head, traks, more])
}

/// How many samples are in each chunk.
fn chunks(count: usize, how: &How) -> Vec<usize> {
    let mut left = count;
    let mut own = Vec::new();
    while left > 0 {
        let size = how.chunks[own.len().min(how.chunks.len() - 1)] as usize;
        own.push(size);
        left = left.saturating_sub(size);
    }
    own
}

/// A film of one track, and where each sample was put.
fn film(all: &[One], how: &How) -> (Vec<u8>, Vec<u64>) {
    let parts = chunks(all.len(), how);
    let write = |from: usize| {
        let (mut data, mut begins, mut places) = (Vec::new(), Vec::new(), Vec::new());
        let mut left = all.iter();
        for size in &parts {
            data.extend(vec![0xEE; how.apart]);
            begins.push(from + data.len());
            for own in left.by_ref().take(*size) {
                places.push((from + data.len()) as u64);
                data.extend(vec![0xAB; own.size as usize]);
            }
        }
        (pack(b"mdat", &[&data]), begins, places)
    };
    let index = |begins: &[usize]| moov(&trak(7, all, how, begins), &[]);
    // (The index is as long whatever places it says.)
    let before = how.head.len() + if how.is_last { 0 } else { index(&vec![0; parts.len()]).len() };
    let (data, begins, places) = write(before + 8);
    let index = index(&begins);
    let film =
        if how.is_last { [&how.head[..], &data, &index] } else { [&how.head[..], &index, &data] };
    (film.concat(), places)
}

/// Reads it all, giving `more` bytes than were wanted each time.
fn read(bytes: &[u8], more: usize, limits: Limits) -> (Reader, Result<(), Error>, usize) {
    let length = bytes.len() as u64;
    let mut reader = Reader::new(length, limits);
    let mut times = 0;
    while let Some(wanted) = reader.wants() {
        assert!(wanted.start < wanted.end && wanted.end <= length, "{wanted:?}");
        times += 1;
        let to = bytes.len().min(wanted.end as usize + more);
        let result = reader.give(&bytes[wanted.start as usize..to]);
        if result.is_err() {
            return (reader, result, times);
        }
    }
    (reader, Ok(()), times)
}

fn whole(bytes: &[u8]) -> Reader {
    let (reader, result, _) = read(bytes, 0, Limits::default());
    assert_eq!(result, Ok(()));
    reader
}

fn all(film: &Film, track: usize) -> Vec<Sample> {
    (0..film.count(track)).map(|number| film.sample(track, number).unwrap()).collect()
}

/// When each sample is shown, by adding up.
fn shown(all: &[One]) -> Vec<i64> {
    let mut decoded = 0;
    let mut own = Vec::new();
    for one in all {
        own.push(decoded + i64::from(one.later));
        decoded += i64::from(one.long);
    }
    own
}

/// What is said of each sample, held against the list it was written from, found the slow way.
fn compare(film: &Film, track: usize, from: &[One], places: &[u64], moved: i64) {
    let times: Vec<i64> = shown(from).iter().map(|own| own + moved).collect();
    assert_eq!(film.count(track), from.len());
    for (number, own) in all(film, track).iter().enumerate() {
        let one = &from[number];
        assert_eq!((own.at, own.size, own.form), (places[number], one.size, 0), "sample {number}");
        assert_eq!((own.shown, own.begins), (times[number], Some(one.begins)), "sample {number}");
        let next = times.iter().filter(|time| **time > times[number]).min().copied();
        let next = next.or((one.long > 0).then(|| times[number] + i64::from(one.long)));
        assert_eq!(own.until, next, "sample {number}");
        let last = |to: usize| from[..to].iter().rposition(|own| own.begins);
        // (What follows one, but is shown before it, is made of others.)
        let is_led = |own: &usize| times[number] < times[*own];
        let begin =
            last(number + 1).map(|own| Some(own).filter(is_led).and_then(last).unwrap_or(own));
        assert_eq!(film.begin(track, number), begin, "sample {number}");
    }
    let last = times.iter().max().copied().unwrap_or(0);
    for time in times.iter().flat_map(|own| [own - 1, *own, own + 1]).chain([i64::MIN, last + 9]) {
        // Of those shown by then the last; of several at once the one decoded last.
        let best = times.iter().filter(|own| **own <= time).max();
        let best = best.and_then(|best| times.iter().rposition(|own| own == best));
        assert_eq!(film.at(track, time), best.map_or(Shown::Nothing, Shown::Sample), "at {time}");
    }
}

/// Pictures in groups of four, of which the last is decoded first, as codecs do.
fn reordered(count: usize) -> Vec<One> {
    let later = [3000, -1000, -1000, -1000];
    (0..count).map(|n| one(20 + n as u32 % 7, 1000, later[n % 4], n % 12 == 0)).collect()
}

#[test]
fn every_sample_is_where_and_when_it_was_written() {
    let samples = reordered(300);
    for how in [
        How::default(),
        How { is_last: false, is_long: true, chunks: vec![1, 5, 2], ..How::default() },
        How { bits: 8, chunks: vec![300], ..How::default() },
        How { bits: 16, chunks: vec![1], apart: 0, ..How::default() },
        How { head: Vec::new(), ..How::default() },
    ] {
        let (bytes, places) = film(&samples, &how);
        compare(whole(&bytes).film(), 0, &samples, &places, 0);
    }
    let small: Vec<One> = (0..200u32).map(|n| one(n % 16, 1 + n % 2, 0, true)).collect();
    let (bytes, places) = film(&small, &How { bits: 4, ..How::default() });
    compare(whole(&bytes).film(), 0, &small, &places, 0);
    let alike = [one(9, 5, 0, true); 150];
    let (bytes, places) = film(&alike, &How { bits: 0, ..How::default() });
    compare(whole(&bytes).film(), 0, &alike, &places, 0);
}

/// A film whose index is compressed, as `QuickTime` could write it: in blocks that are kept as they are. (Any others are for tests of `paranoid-inflate`.)
fn packed(film: &[u8], kind: &[u8; 4]) -> Vec<u8> {
    let at = film.windows(4).position(|own| own == b"moov").unwrap() - 4;
    let (before, index) = film.split_at(at);
    let mut stream = vec![0x78, 1];
    let count = index.chunks(60_000).count();
    for (own, number) in index.chunks(60_000).zip(1..) {
        let long = u16::try_from(own.len()).unwrap();
        stream.push(u8::from(number == count));
        stream.extend([long.to_le_bytes(), (!long).to_le_bytes()].concat());
        stream.extend(own);
    }
    stream.extend(paranoid_inflate::adler32(index).to_be_bytes());
    let data = pack(b"cmvd", &[&four(index.len()), &stream]);
    let own = pack(b"moov", &[&pack(b"cmov", &[&pack(b"dcom", &[kind]), &data])]);
    [before, &own].concat()
}

#[test]
fn a_compressed_index_is_read_as_any_other() {
    let samples = reordered(3000);
    let (bytes, places) = film(&samples, &How::default());
    let own = packed(&bytes, b"zlib");
    compare(whole(&own).film(), 0, &samples, &places, 0);
    // It has to have room as it is and unpacked, both at once.
    let index = own.len() - own.windows(4).position(|own| own == b"moov").unwrap();
    let limits = |index| Limits { index, ..Limits::default() };
    assert_eq!(read(&own, 0, limits(index * 3)).1, Ok(()));
    assert_eq!(read(&own, 0, limits(index * 3 / 2)).1, Err(Error::TooLarge));
    let none = Err(Error::Invalid("a film without tracks"));
    assert_eq!(read(&packed(&bytes, b"none"), 0, Limits::default()).1, none);
    // One in another is not unpacked once more.
    assert_eq!(read(&packed(&own, b"zlib"), 0, Limits::default()).1, none);
}

/// Programs that write a new index make the old one free; and some wrote none.
#[test]
fn an_index_that_was_given_up_is_better_than_none() {
    let renamed = |film: &[u8]| {
        let at = film.windows(4).position(|own| own == b"moov").unwrap();
        [&film[..at], b"free", &film[at + 4..]].concat()
    };
    let samples = reordered(300);
    for is_last in [true, false] {
        let (bytes, places) = film(&samples, &How { is_last, ..How::default() });
        compare(whole(&renamed(&bytes)).film(), 0, &samples, &places, 0);
        // One that is there counts, wherever it is.
        let other = renamed(&film(&reordered(7), &How { is_last, ..How::default() }).0);
        let both = [&bytes, &other[..]].concat();
        compare(whole(&both).film(), 0, &samples, &places, 0);
        let both = [&other[..], &moov(&[], &[]), &bytes].concat();
        let none = Err(Error::Invalid("a film without tracks"));
        assert_eq!(read(&both, 0, Limits::default()).1, none);
    }
    // Compressed, and in a film that is cut off.
    let (bytes, places) = film(&samples, &How { is_last: false, ..How::default() });
    let cut = renamed(&bytes);
    compare(whole(&cut[..cut.len() - 1]).film(), 0, &samples, &places, 0);
    let (bytes, places) = film(&samples, &How::default());
    compare(whole(&renamed(&packed(&bytes, b"zlib"))).film(), 0, &samples, &places, 0);
    // Room for it is asked for as for any other.
    let small = Limits { index: 100, ..Limits::default() };
    assert_eq!(read(&renamed(&bytes), 0, small).1, Err(Error::TooLarge));
    // What is free and was never an index is none.
    let free = [&pack(b"ftyp", &[b"isom\0\0\0\0"])[..], &pack(b"free", &[&[0; 50]])].concat();
    assert_eq!(read(&free, 0, Limits::default()).1, Err(Error::Truncated));
}

/// A still picture of another codec, and then the film.
#[test]
fn a_track_tells_of_what_most_samples_have() {
    let samples = reordered(30);
    let both = [picture(b"jpeg", &[]), picture(b"SVQ1", &[])].concat();
    // How many samples each of the first chunks has, and their descriptions; then which the track's is.
    for (chunks, forms, wanted) in [
        (vec![1, 3], vec![1, 2], 1),
        (vec![1, 3, 3, 4], vec![2, 1, 1, 1], 0),
        (vec![9, 1, 9, 1, 9], vec![2, 1, 2, 1, 2], 1),
        (vec![1, 3], vec![1, 3], 0),
    ] {
        let (mut bytes, _) = film(&samples, &How { chunks, form: both.clone(), ..How::default() });
        let at = bytes.windows(4).position(|own| own == b"stsc").unwrap() + 12;
        for (own, form) in forms.iter().enumerate() {
            bytes[at + own * 12 + 11] = *form;
        }
        let film = whole(&bytes);
        let track = &film.film().tracks()[0];
        assert_eq!((track.form, &track.codec), (wanted, [b"jpeg", b"SVQ1"][wanted]), "{forms:?}");
        let first = film.film().sample(0, 0).unwrap();
        assert_eq!(first.form, usize::from(forms[0]) - 1);
    }
}

#[test]
fn a_track_says_what_it_is() {
    let boxes = [
        pack(b"av1C", &[&[0x81, 5]]),
        pack(b"pasp", &[&fours(&[4, 3])]),
        pack(b"colr", &[b"nclx", &[0, 9, 0, 16, 0, 9, 0x80]]),
        pack(b"fiel", &[&[2, 14]]),
        pack(b"clap", &[&fours(&[1270, 1, 700, 1, 1, 1, (-4i32).cast_unsigned(), 1])]),
    ];
    let boxes: Vec<&[u8]> = boxes.iter().map(|own| &own[..]).collect();
    let how = How { form: picture(b"av01", &boxes), matrix: [0, 1, -1, 0], ..How::default() };
    let reader = whole(&film(&reordered(5), &how).0);
    let [track] = reader.film().tracks() else { panic!("not one track") };
    assert_eq!((track.kind, track.codec, track.size), (Kind::Picture, *b"av01", (1280, 720)));
    assert_eq!((track.id, track.second, track.is_default), (7, (SECOND, 1), true));
    assert_eq!((track.language, track.pixel), (Some(*b"deu"), (4, 3)));
    assert_eq!((track.turn, track.is_mirrored), (1, false));
    assert_eq!(track.crop, Some(Crop { x: 6, y: 6, width: 1270, height: 700 }));
    let Some(Colour { primaries: 9, transfer: 16, matrix: 9, is_full: Some(true), .. }) =
        track.colour
    else {
        panic!("{:?}", track.colour)
    };
    let fields = Fields { is_upper_stored_first: false, is_upper_shown_first: true };
    assert_eq!(track.fields, Some(fields));
    assert_eq!(track.setup(*b"av1C"), Some(&[0x81, 5][..]));
    assert_eq!(track.setup(*b"hvcC"), None);
    // One that nobody here knows is named.
    let how = How { form: picture(b"zzzz", &[]), handler: *b"what", ..How::default() };
    let reader = whole(&film(&reordered(5), &how).0);
    let track = &reader.film().tracks()[0];
    assert_eq!((track.kind, track.codec, reader.film().count(0)), (Kind::Other, *b"zzzz", 5));
}

#[test]
fn a_palette_lies_before_the_boxes() {
    let table = [&[0; 4][..], &[0, 0, 0, 1], &[7; 16]].concat();
    let box_after = pack(b"pasp", &[&fours(&[4, 3])]);
    // (How many bits; and the number of the palette, where 0 is one of its own.)
    for (codec, depth, which, has_one) in [
        (b"rle ", 8, 0u16, true),
        (b"smc ", 2, 0, true),
        (b"rle ", 8, 0xFFFF, false),
        (b"rle ", 24, 0, false),
        (b"rle ", 40, 40, false),
        (b"av01", 24, 0, false),
    ] {
        let more = if has_one { &table[..] } else { &[] };
        let mut own = picture(codec, &[more, &box_after]);
        own[83] = depth;
        own[84..86].copy_from_slice(&which.to_be_bytes());
        let how = How { form: own.clone(), ..How::default() };
        let reader = whole(&film(&reordered(5), &how).0);
        let track = &reader.film().tracks()[0];
        assert_eq!((track.codec, track.pixel), (*codec, (4, 3)), "{depth} {which}");
        // All that is said, for those that need it.
        let wanted = (codec != b"av01").then_some(&own[..]);
        assert_eq!(track.setup(*b"stsd"), wanted);
    }
}

#[test]
fn sound_that_stands_alone_can_be_begun_with() {
    // Runs of samples with their group, in either form of the table, and another table before it.
    let table = |kind: &[u8; 4], version: u32, own: &[u32]| {
        let more = if version == 0 { Vec::new() } else { four(9).to_vec() };
        let count = four(own.len() / 2);
        pack(b"sbgp", &[&fours(&[version << 24]), kind, &more, &count, &fours(own)])
    };
    // (The key is the 6th: only the group knows of the rest. Many runs are as in a long film.)
    let few = [0, 1, 3, 0, 0, 2, 1, 1, 3, 0, 2, 2, 4, 0];
    let long: Vec<u32> = [2, 0, 1, 1].repeat(300);
    for (version, own) in [(0, &few[..]), (1, &few), (0, &long)] {
        let all: Vec<One> = (0..1000).map(|at| one(4, 1024, 0, at == 5)).collect();
        let more = [table(b"roll", 0, &[1000, 1]), table(b"prol", version, own)].concat();
        let how = How { more, handler: *b"soun", ..How::default() };
        let reader = whole(&film(&all, &how).0);
        let groups = own.chunks(2).flat_map(|own| (0..own[0]).map(|_| own[1] > 0));
        let mut last = None;
        for (at, is_alone) in groups.chain(std::iter::repeat(false)).take(1000).enumerate() {
            if is_alone || at == 5 {
                last = Some(at);
            }
            assert_eq!(reader.film().begin(0, at), last, "{version}, {at}");
        }
    }
}

#[test]
fn texts_say_whether_all_are_to_be_shown() {
    // (Only some, all but those below others, and neither.)
    for (flags, is_forced) in [(0xC000_0000, true), (0x4000_0000, false), (0x2000_0000, false)] {
        let own = [&[0, 0, 0, 0, 0, 0, 0, 1][..], &fours(&[flags]), &[0; 26]].concat();
        let how = How { form: pack(b"tx3g", &[&own]), handler: *b"sbtl", ..How::default() };
        let reader = whole(&film(&reordered(5), &how).0);
        let track = &reader.film().tracks()[0];
        assert_eq!((track.kind, track.codec, track.is_forced), (Kind::Text, *b"tx3g", is_forced));
        assert_eq!(track.setup(*b"tx3g").map(<[u8]>::len), Some(30));
    }
}

#[test]
fn sound_says_how_much_there_is_of_it() {
    let sound = |version: u8, more: &[u8]| {
        let mut own = vec![0; 28];
        (own[7], own[9], own[17], own[19]) = (1, version, 2, 16);
        own[24..26].copy_from_slice(&48000u16.to_be_bytes());
        let how = How { form: pack(b"mp4a", &[&own, more]), handler: *b"soun", ..How::default() };
        let reader = whole(&film(&[one(4, 1024, 0, true); 9], &how).0);
        let track = reader.film().tracks()[0].clone();
        let sound = track.sound.unwrap();
        (track.kind, sound.channels, sound.rate, track.setup(*b"esds").map(<[u8]>::to_vec))
    };
    let setup = pack(b"esds", &[&[1, 2, 3]]);
    let expected = (Kind::Sound, 2, 48000, Some(vec![1, 2, 3]));
    assert_eq!(sound(0, &setup), expected);
    // QuickTime's first version says 16 bytes more, and has it within another box.
    assert_eq!(sound(1, &[&[0; 16][..], &pack(b"wave", &[&setup])].concat()), expected);
    let second = [&[0; 4][..], &96000f64.to_be_bytes(), &fours(&[6]), &[0; 20], &setup].concat();
    assert_eq!(sound(2, &second), (Kind::Sound, 6, 96000, Some(vec![1, 2, 3])));
}

#[test]
fn sound_is_named_by_what_it_is() {
    let named = |form: &[u8; 4], setup: &[u8]| {
        let own = [&[0; 28][..], &pack(b"esds", &[setup])].concat();
        let how = How { form: pack(form, &[&own]), handler: *b"soun", ..How::default() };
        whole(&film(&[one(4, 1152, 0, true); 9], &how).0).film().tracks()[0].codec
    };
    let short = |own: u8| [&[0, 0, 0, 0, 3, 25, 0, 1, 0, 4, 17, own][..], &[0; 16]].concat();
    for (own, name) in [
        (0x40, b"mp4a"),
        (0x66, b"mp4a"),
        (0x67, b"mp4a"),
        (0x68, b"mp4a"),
        (0x69, b"mpga"),
        (0x6B, b"mpga"),
        (0xA5, b"ac-3"),
        (0xA6, b"ec-3"),
        (0xA9, b"dtsc"),
        (0xAD, b"Opus"),
        (0x6A, b"????"),
        (0xDD, b"????"),
    ] {
        assert_eq!(named(b"mp4a", &short(own)), *name, "{own}");
        // Only where the name says nothing.
        assert_eq!(named(b"alac", &short(own)), *b"alac");
    }
    // Lengths of four bytes, and all that can come before: another stream, an address, and a clock.
    let long = [
        &[0, 0, 0, 0, 3, 0x80, 0x80, 0x80, 40, 0, 1, 0xE0, 0, 7, 3][..],
        b"abc",
        &[0, 9, 4, 0x80, 0x80, 0x80, 17, 0x6B],
        &[0; 16],
    ]
    .concat();
    assert_eq!(named(b"mp4a", &long), *b"mpga");
    // Cut off anywhere it says nothing.
    for count in 0..long.len().checked_sub(17).unwrap() {
        assert_eq!(named(b"mp4a", &long[..count]), *b"mp4a", "{count}");
    }
    assert_eq!([named(b".mp3", &[]), named(b"ms\0U", &[])], [*b"mpga"; 2]);
}

/// What `FFmpeg` writes, with its own way of saying what the sound is.
#[test]
fn sound_that_ffmpeg_writes_is_named_by_what_it_is() {
    for (codec, end, name) in [
        ("aac", "mp4", b"mp4a"),
        ("libmp3lame", "mp4", b"mpga"),
        ("libmp3lame", "mov", b"mpga"),
        ("mp2", "mp4", b"mpga"),
        ("ac3", "mp4", b"ac-3"),
        ("libopus", "mp4", b"Opus"),
    ] {
        let path =
            std::env::temp_dir().join(format!("film-named-{}-{codec}.{end}", std::process::id()));
        let file = path.to_str().unwrap();
        let args = "-v error -y -f lavfi -i sine=r=48000:d=0.5 -c:a";
        let args = args.split(' ').chain([codec, file]);
        assert!(Command::new("ffmpeg").args(args).status().unwrap().success(), "{codec}");
        let reader = whole(&std::fs::read(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        let [track] = reader.film().tracks() else { panic!("not one track") };
        assert_eq!((track.kind, &track.codec), (Kind::Sound, name), "{codec} in {end}");
        // (What a decoder of Opus is given.)
        assert_eq!(track.setup(*b"dOps").is_some(), codec == "libopus");
    }
}

/// Plain sound of more than 65,535 samples a second is only in the second version of `QuickTime`'s descriptions, which says itself what it is.
#[test]
fn plain_sound_of_high_rates_is_named_by_what_it_is() {
    for (codec, name, is_low, bits) in [
        ("pcm_s16le", b"ipcm", 1, 16),
        ("pcm_s24be", b"ipcm", 0, 24),
        ("pcm_f32le", b"fpcm", 1, 32),
        ("pcm_f64be", b"fpcm", 0, 64),
    ] {
        let path =
            std::env::temp_dir().join(format!("film-plain-{}-{codec}.mov", std::process::id()));
        let file = path.to_str().unwrap();
        let args = "-v error -y -f lavfi -i sine=r=96000:d=0.5 -ac 2 -c:a";
        let args = args.split(' ').chain([codec, file]);
        assert!(Command::new("ffmpeg").args(args).status().unwrap().success(), "{codec}");
        let mut bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let reader = whole(&bytes);
        let [track] = reader.film().tracks() else { panic!("not one track") };
        assert_eq!((track.kind, &track.codec), (Kind::Sound, name), "{codec}");
        assert_eq!(track.setup(*b"pcmC"), Some(&[0, 0, 0, 0, is_low, bits][..]), "{codec}");
        // What has no name of its own keeps the one it has: numbers without a sign or a point, and 16 bits in the lower ones of 32.
        let at = bytes.windows(4).position(|own| own == b"lpcm").unwrap() + 4;
        let mut others = bytes.clone();
        others[at + 55] = 8;
        bytes[at + 51] = 16;
        (bytes[at + 55], bytes[at + 59]) = (4, 8);
        for own in [&others, &bytes] {
            let reader = whole(own);
            assert_eq!(reader.film().tracks()[0].codec, *b"lpcm", "{codec}");
            assert_eq!(reader.film().tracks()[0].setup(*b"pcmC"), None, "{codec}");
        }
    }
}

#[test]
fn sound_that_is_not_packed_is_given_in_chunks() {
    // 1000 moments, in chunks of 300, 300, and then 200.
    let moments = [one(1, 1, 0, true); 1000];
    let chunks = |codec: &[u8; 4], version: u8, bits: u8, more: &[u8]| {
        let mut own = vec![0; 28];
        (own[7], own[9], own[17], own[19]) = (1, version, 2, bits);
        let how = How {
            chunks: vec![300, 300, 200],
            bits: 0,
            handler: *b"soun",
            form: pack(codec, &[&own, more]),
            ..How::default()
        };
        let (bytes, places) = film(&moments, &how);
        let reader = whole(&bytes);
        let film = reader.film();
        let told = all(film, 0);
        assert!(told.iter().all(|own| own.begins == Some(true)));
        let at: Vec<_> = told.iter().map(|own| own.at).collect();
        assert_eq!(at, [places[0], places[300], places[600], places[800]]);
        let times: Vec<_> = told.iter().map(|own| (own.shown, own.until.unwrap())).collect();
        assert_eq!(times, [(0, 300), (300, 600), (600, 800), (800, 1000)]);
        let own = Shown::Sample;
        assert_eq!(
            [-1, 0, 299, 300, 799, 800, 5000].map(|time| film.at(0, time)),
            [Shown::Nothing, own(0), own(0), own(1), own(2), own(3), own(3)]
        );
        assert_eq!((film.begin(0, 2), film.sample(0, 4)), (Some(2), None));
        told.iter().map(|own| own.size).collect::<Vec<_>>()
    };
    // Two channels of 16 bits.
    assert_eq!(chunks(b"twos", 0, 16, &[]), [1200, 1200, 800, 800]);
    assert_eq!(chunks(b"ulaw", 0, 16, &[]), [600, 600, 400, 400]);
    // 64 moments in 68 bytes, as is known, and as a later description says: 64, 34, 68, 2.
    assert_eq!(chunks(b"ima4", 0, 16, &[]), [340, 340, 272, 272]);
    assert_eq!(chunks(b"zzzz", 1, 16, &fours(&[64, 34, 68, 2])), [340, 340, 272, 272]);
    // The last: of 5 bytes for one moment.
    let last = [&[0; 28][..], &fours(&[5, 1])].concat();
    assert_eq!(chunks(b"lpcm", 2, 16, &last), [1500, 1500, 1000, 1000]);
    // Nothing is told: each is as large as the table says.
    assert_eq!(chunks(b"zzzz", 0, 16, &[]), [600, 600, 400, 400]);
}

#[test]
fn a_fragment_that_goes_back_keeps_its_time() {
    let samples = [one(9, 1000, 0, true); 6];
    let more = pack(b"mvex", &[]);
    let how = How::default();
    let mut bytes = [&how.head[..], &moov(&trak(7, &[], &how, &[]), &more)].concat();
    // The second begins 500 before the first ends; and the third where the second does.
    for (part, time) in samples.chunks(2).zip([0, 1500, 3500]) {
        bytes.extend(fragment(part, bytes.len(), time).0);
    }
    let reader = whole(&bytes);
    let film = reader.film();
    let shown: Vec<_> = all(film, 0).iter().map(|own| own.shown).collect();
    assert_eq!(shown, [0, 1000, 1500, 2500, 3500, 4500]);
    let at = [999, 1499, 1500, 2499, 2500, 4500].map(|time| film.at(0, time));
    assert_eq!(at, [0, 1, 2, 2, 3, 5].map(Shown::Sample));
}

#[test]
fn turns_are_told() {
    let turn = |matrix| {
        let reader = whole(&film(&reordered(1), &How { matrix, ..How::default() }).0);
        let track = &reader.film().tracks()[0];
        (track.turn, track.is_mirrored)
    };
    assert_eq!(
        [[1, 0, 0, 1], [0, 1, -1, 0], [-1, 0, 0, -1], [0, -1, 1, 0]].map(turn),
        [(0, false), (1, false), (2, false), (3, false)]
    );
    assert_eq!(
        [[-1, 0, 0, 1], [0, -1, -1, 0], [1, 0, 0, -1], [0, 1, 1, 0], [1, 1, 0, 1]].map(turn),
        [(0, true), (1, true), (2, true), (3, true), (0, false)]
    );
}

#[test]
fn edits_say_when_a_track_begins_and_ends() {
    let samples = reordered(40);
    let edited = |edits: &[(u32, i32)], moved: i64| {
        let how = How { edits: edits.to_vec(), ..How::default() };
        let (bytes, places) = film(&samples, &how);
        let reader = whole(&bytes);
        compare(reader.film(), 0, &samples, &places, moved);
        let track = &reader.film().tracks()[0];
        (track.starts, track.ends, track.is_edited)
    };
    // From 2000 on, for 5000 of the film's units.
    assert_eq!(edited(&[(5000, 2000)], -2000), (0, Some(20000), false));
    // Late by 250 of them.
    assert_eq!(edited(&[(250, -1), (5000, 2000)], -1000), (1000, Some(21000), false));
    // In fragments the length is not known.
    assert_eq!(edited(&[(0, 2000)], -2000), (0, None, false));
    // In parts: from where the first begins.
    assert_eq!(edited(&[(500, 0), (500, 9000)], 0), (0, None, true));
    assert_eq!(edited(&[(500, 0), (500, -1)], 0), (0, Some(2000), false));
    assert_eq!(edited(&[(500, -1)], 0), (0, None, false));
}

#[test]
fn little_is_read_for_the_index() {
    let samples = reordered(3000);
    for is_last in [true, false] {
        let (bytes, places) = film(&samples, &How { is_last, ..How::default() });
        let (reader, result, times) = read(&bytes, 0, Limits::default());
        // The beginning; the header of what is at the end, if it is there; and the index.
        assert_eq!((result, times), (Ok(()), if is_last { 3 } else { 2 }));
        let small = Limits { range: 100, ..Limits::default() };
        let (other, result, times) = read(&bytes, 0, small);
        assert_eq!(result, Ok(()));
        assert!(times > 100, "{times}");
        compare(other.film(), 0, &samples, &places, 0);
        assert_eq!(reader.film().tracks(), other.film().tracks());
    }
}

/// A fragment of samples, whose bytes follow it.
fn fragment(all: &[One], from: usize, time: u64) -> (Vec<u8>, Vec<u64>) {
    let write = |away: usize| {
        let each = all.iter().flat_map(|own| {
            [own.long, own.size, u32::from(!own.begins) << 16, own.later.cast_unsigned()]
        });
        let run = pack(
            b"trun",
            &[
                &fours(&[0x0100_0F01]),
                &four(all.len()),
                &four(away),
                &fours(&each.collect::<Vec<_>>()),
            ],
        );
        let time = pack(b"tfdt", &[&[1, 0, 0, 0], &time.to_be_bytes()]);
        let part = pack(b"traf", &[&pack(b"tfhd", &[&fours(&[0x2_0000, 7])]), &time, &run]);
        pack(b"moof", &[&pack(b"mfhd", &[&[0; 8]]), &part])
    };
    let head = write(write(0).len() + 8);
    let mut at = from + head.len() + 8;
    let places = all.iter().map(|own| {
        let own_at = at as u64;
        at += own.size as usize;
        own_at
    });
    let places = places.collect();
    let size = all.iter().map(|own| own.size as usize).sum();
    ([head, pack(b"mdat", &[&vec![0xAB; size]])].concat(), places)
}

/// A film in fragments of so many samples.
fn fragments(all: &[One], each: usize) -> (Vec<u8>, Vec<u64>, Vec<usize>) {
    let how = How::default();
    let more = pack(b"mvex", &[&pack(b"trex", &[&fours(&[0, 7, 1, 0, 0, 0])])]);
    let mut bytes =
        [how.head.clone(), moov(&trak(7, &[], &How { bits: 32, ..how }, &[]), &more)].concat();
    let (mut places, mut ends, mut time) = (Vec::new(), vec![bytes.len()], 0);
    for own in all.chunks(each) {
        let (part, where_to) = fragment(own, bytes.len(), time);
        bytes.extend(part);
        places.extend(where_to);
        ends.push(bytes.len());
        time += own.iter().map(|own| u64::from(own.long)).sum::<u64>();
    }
    (bytes, places, ends)
}

#[test]
fn a_film_in_fragments_is_read_as_far_as_it_is_there() {
    let samples = reordered(120);
    let (bytes, places, ends) = fragments(&samples, 8);
    compare(whole(&bytes).film(), 0, &samples, &places, 0);
    // Asked while it is read.
    let mut reader = Reader::new(bytes.len() as u64, Limits::default());
    while let Some(wanted) = reader.wants()
        && reader.film().count(0) < 16
    {
        reader.give(&bytes[wanted.start as usize..wanted.end as usize]).unwrap();
    }
    let film = reader.film();
    assert_eq!((film.count(0), film.is_whole()), (16, false));
    // Of the third fragment some may be shown 1000 before 16000.
    assert_eq!([14999, 15000].map(|time| film.at(0, time)), [Shown::Sample(15), Shown::NotYet]);
    assert_eq!(film.sample(0, 12).unwrap().until, None);
    // Cut off, it has the fragments that are whole.
    for cut in ends[0]..=bytes.len() {
        let (reader, result, _) = read(&bytes[..cut], 0, Limits::default());
        let known = reader.film().count(0);
        let least = ends.iter().filter(|end| **end <= cut).count() - 1;
        assert!(known == least * 8 || known == least * 8 + 8, "{known} at {cut}");
        assert_eq!(result.is_ok(), ends.contains(&cut), "at {cut}");
        assert!(reader.film().is_whole());
    }
}

#[test]
fn a_fragment_goes_by_what_is_usual() {
    // Nothing is said of each sample but by the film, the part, and the run's first.
    let usual = pack(b"mvex", &[&pack(b"trex", &[&fours(&[0, 7, 1, 500, 30, 0x1_0000])])]);
    let how = How::default();
    let head = [how.head.clone(), moov(&trak(7, &[], &how, &[]), &usual)].concat();
    // The second run and the second part go on where the one before ended.
    let first_run = pack(b"trun", &[&fours(&[5, 3, 200, 0])]);
    let run = pack(b"trun", &[&fours(&[0, 2])]);
    let one_part = pack(b"traf", &[&pack(b"tfhd", &[&fours(&[0, 7])]), &first_run, &run]);
    let other = pack(b"tfhd", &[&fours(&[0x18, 7, 250, 40])]);
    let of_none = pack(b"traf", &[&pack(b"tfhd", &[&fours(&[0, 8])]), &run]);
    let moof = pack(b"moof", &[&one_part, &of_none, &pack(b"traf", &[&other, &run])]);
    let reader = whole(&[&head[..], &moof, &pack(b"mdat", &[&[0; 500]])].concat());
    let at = head.len() as u64 + 200;
    let told: Vec<_> = (all(reader.film(), 0).iter())
        .map(|own| (own.at - at, own.size, own.shown, own.until.unwrap(), own.begins.unwrap()))
        .collect();
    assert_eq!(
        told,
        [
            (0, 30, 0, 500, true),
            (30, 30, 500, 1000, false),
            (60, 30, 1000, 1500, false),
            (90, 30, 1500, 2000, false),
            (120, 30, 2000, 2500, false),
            (150, 40, 2500, 2750, false),
            (190, 40, 2750, 3000, false),
        ]
    );
}

#[test]
fn a_run_of_any_number_is_no_larger_than_allowed() {
    let more = pack(b"mvex", &[]);
    let head = [pack(b"ftyp", &[]), moov(&trak(7, &[], &How::default(), &[]), &more)].concat();
    let run = pack(b"trun", &[&fours(&[0, u32::MAX])]);
    let part = pack(b"traf", &[&pack(b"tfhd", &[&fours(&[0, 7])]), &run]);
    let bytes = [&head[..], &pack(b"moof", &[&part])].concat();
    let (reader, result, _) = read(&bytes, 0, Limits::default());
    assert_eq!((result, reader.film().count(0)), (Err(Error::TooLarge), 0));
    // And an index larger than allowed is not read.
    let (bytes, _) = film(&reordered(100), &How::default());
    let small = Limits { index: 500, ..Limits::default() };
    let (reader, result, _) = read(&bytes, 0, small);
    assert_eq!((result, reader.film().tracks().len()), (Err(Error::TooLarge), 0));
}

#[test]
fn a_table_that_promises_more_than_there_is_has_what_there_is() {
    // Four thousand million samples of one size, in one chunk, without a byte for each.
    let how = How { bits: 0, chunks: vec![u32::MAX], ..How::default() };
    let (mut bytes, _) = film(&[one(4, 1, 0, true)], &how);
    let find = |kind: &[u8; 4], bytes: &[u8]| bytes.windows(4).position(|own| own == kind).unwrap();
    let (times, sizes) = (find(b"stts", &bytes), find(b"stsz", &bytes));
    bytes[times + 12..times + 16].fill(0xFF);
    bytes[sizes + 12..sizes + 16].fill(0xFF);
    let reader = whole(&bytes);
    let film = reader.film();
    assert_eq!(film.count(0), u32::MAX as usize);
    let far = film.sample(0, 3_000_000_000).unwrap();
    let first = film.sample(0, 0).unwrap();
    assert_eq!(
        (far.at - first.at, far.shown, far.until),
        (12_000_000_000, 3_000_000_000, Some(3_000_000_001))
    );
    assert_eq!(film.at(0, 2_999_999_999), Shown::Sample(2_999_999_999));
    assert_eq!(film.sample(0, u32::MAX as usize), None);
}

#[test]
fn what_makes_no_sense_is_said() {
    let (good, _) = film(&reordered(20), &How::default());
    let find = |kind: &[u8; 4]| good.windows(4).position(|own| own == kind).unwrap();
    let with = |at: usize, own: &[u8]| {
        let mut bytes = good.clone();
        bytes[at..at + own.len()].copy_from_slice(own);
        let (reader, result, _) = read(&bytes, 0, Limits::default());
        (result, reader.film().skipped())
    };
    let none = (Err(Error::Invalid("a film without tracks")), 1);
    // Chunks that do not begin with the first; no unit of time; a table that is not there.
    assert_eq!(with(find(b"stsc") + 12, &four(2)), none);
    assert_eq!(with(find(b"mdhd") + 16, &four(0)), none);
    assert_eq!(with(find(b"stco"), b"none"), none);
    assert_eq!(with(find(b"trak"), b"none"), (none.0, 0));
    let short = Err(Error::Invalid("a box shorter than its header"));
    assert_eq!(with(find(b"mdat") - 4, &four(7)).0, short);
    assert_eq!(with(find(b"moov"), b"none").0, Err(Error::Truncated));
    for cut in 1..good.len() {
        let (reader, result, _) = read(&good[..cut], 0, Limits::default());
        assert!(result.is_err() && reader.film().tracks().is_empty(), "cut at {cut}");
    }
    // The list of places to begin at, out of order, is not believed.
    let mut bytes = good.clone();
    let keys = find(b"stss");
    bytes[keys + 12..keys + 16].copy_from_slice(&four(20));
    let reader = whole(&bytes);
    assert_eq!(
        (reader.film().sample(0, 0).unwrap().begins, reader.film().begin(0, 5)),
        (None, None)
    );
}

fn some() -> impl Strategy<Value = One> {
    (0u32..16, 0u32..4, -6i32..7, any::<bool>())
        .prop_map(|(size, long, later, begins)| one(size, long, later, begins))
}

proptest! {
    /// Whatever the samples, they are found as they were written; however they are given.
    #[test]
    fn any_film_is_as_it_was_written(
        samples in proptest::collection::vec(some(), 1..400),
        chunks in proptest::collection::vec(1u32..90, 1..4),
        bits in prop_oneof![Just(4u32), Just(8), Just(16), Just(32)],
        (is_last, is_long, apart) in (any::<bool>(), any::<bool>(), 0usize..9),
        (more, range) in (0usize..3000, 0usize..500),
    ) {
        let how = How { chunks, apart, is_long, bits, is_last, ..How::default() };
        let (bytes, places) = film(&samples, &how);
        let (reader, result, _) = read(&bytes, more, Limits { range, ..Limits::default() });
        prop_assert_eq!(result, Ok(()));
        compare(reader.film(), 0, &samples, &places, 0);
    }

    #[test]
    fn any_film_in_fragments_is_as_it_was_written(
        samples in proptest::collection::vec(some(), 1..200),
        each in 1usize..50,
        more in 0usize..3000,
    ) {
        let (bytes, places, _) = fragments(&samples, each);
        let (reader, result, _) = read(&bytes, more, Limits::default());
        prop_assert_eq!(result, Ok(()));
        compare(reader.film(), 0, &samples, &places, 0);
    }

    /// Damage never panics, never asks for ever, and says the same however the bytes are given.
    #[test]
    fn damage_has_an_end(
        at in proptest::collection::vec((0usize..2000, any::<u8>()), 1..6),
        in_fragments in any::<bool>(),
        more in 0usize..3000,
    ) {
        let samples = reordered(40);
        let mut bytes =
            if in_fragments { fragments(&samples, 9).0 } else { film(&samples, &How::default()).0 };
        for (at, value) in at {
            if let Some(slot) = bytes.get_mut(at) {
                *slot = value;
            }
        }
        let (one, first, _) = read(&bytes, 0, Limits::default());
        let (other, second, _) = read(&bytes, more, Limits::default());
        prop_assert_eq!(first, second);
        prop_assert_eq!(one.film().tracks(), other.film().tracks());
        for track in 0..one.film().tracks().len() {
            prop_assert_eq!(one.film().count(track), other.film().count(track));
            for number in 0..one.film().count(track).min(100) {
                let own = one.film().sample(track, number);
                prop_assert_eq!(own, other.film().sample(track, number));
            }
        }
    }
}

/// What a film says, without what all have: the thing, the name, the value, and the language.
type Said = (About, Key, String, Value, Option<[u8; 3]>);

fn said(film: &Film) -> Vec<Said> {
    let all = film.notes().iter().cloned();
    all.map(|own| (own.about, own.key, own.name, own.value, own.language)).collect()
}

/// A film with these boxes in `moov`, and these in its track.
fn saying(moov_has: &[u8], trak_has: &[u8]) -> Vec<u8> {
    let how = How::default();
    let own = trak(1, &[one(3, 1, 0, true)], &how, &[9]);
    let own = pack(b"trak", &[&own[8..], trak_has]);
    [pack(b"ftyp", &[b"mp42\0\0\0\0isommp42"]), moov(&own, moov_has), pack(b"mdat", &[&[0; 9]])]
        .concat()
}

fn data(kind: u32, own: &[u8]) -> Vec<u8> {
    pack(b"data", &[&fours(&[kind, 0]), own])
}

#[test]
fn a_film_says_what_it_says() {
    let text = |own: &str| Value::Text(own.into());
    // As QuickTime has it: two languages, the second one of Macintosh's own numbers, with its letters.
    let word = |code: u16, own: &[u8]| {
        [&u16::try_from(own.len()).unwrap().to_be_bytes()[..], &code.to_be_bytes(), own].concat()
    };
    // German: d, e, u in five bits each.
    let name = pack(b"\xA9nam", &[&word(0x10B5, b"Titel"), &word(0, b"Caf\x8E")]);
    let place = pack(b"\xA9xyz", &[&word(0x15C7, b"+40.5-074.25+012/\0")]);
    // As telephones have it.
    let title = pack(b"titl", &[&[0; 4], &[0x15, 0xC7], b"\xFE\xFF\0H\0i\0\0"]);
    let spot = [
        &[0; 4][..],
        &[0x15, 0xC7],
        b"Here\0\0",
        &fours(&[0xFFFF_8000, 0x0001_4000, 0x0002_0000]),
        b"earth\0by hand\0",
    ];
    let spot = pack(b"loci", &[&spot.concat()]);
    let year = pack(b"yrrc", &[&[0, 0, 0, 0, 7, 0xE8]]);
    let odd = pack(b"XYZW", &[b"12345"]);
    // As iTunes has it.
    let named = [
        pack(b"mean", &[&[0; 4], b"com.example"]),
        pack(b"name", &[&[0; 4], b"mood"]),
        data(1, b"calm"),
    ];
    let list = [
        pack(b"\xA9ART", &[&data(1, "Zoë".as_bytes())]),
        pack(b"trkn", &[&data(0, &[0, 0, 0, 3, 0, 12, 0, 0])]),
        pack(b"tmpo", &[&data(21, &[0, 120])]),
        pack(b"covr", &[&data(13, b"\xFF\xD8\xFF\xE0abc")]),
        pack(b"----", &[&named.concat()]),
        pack(b"\xA9cmt", &[&data(1, b"bad \xFF")]),
    ];
    let kind = |own: &[u8; 4]| pack(b"hdlr", &[&[0; 8], own, &[0; 13]]);
    let itunes = pack(b"meta", &[&[0; 4], &kind(b"mdir"), &pack(b"ilst", &[&list.concat()])]);
    let user = pack(b"udta", &[&name, &place, &title, &spot, &year, &odd, &itunes, &[0; 4]]);
    // As Apple's cameras have it: names in a list of their own, and no version.
    let key = |own: &[u8]| pack(b"mdta", &[own]);
    let keys = [
        &[0; 4][..],
        &fours(&[3]),
        &key(b"com.apple.quicktime.make"),
        &key(b"com.apple.quicktime.location.ISO6709"),
        &key(b"com.android.capture.fps"),
    ];
    let list = [
        pack(&[0, 0, 0, 2], &[&data(1, b"+01.5+002.5/")]),
        pack(&[0, 0, 0, 1], &[&data(1, b"Apple")]),
        pack(&[0, 0, 0, 3], &[&data(23, &240f32.to_be_bytes())]),
    ];
    let apple = [kind(b"mdta"), pack(b"keys", &[&keys.concat()]), pack(b"ilst", &[&list.concat()])];
    let apple = pack(b"meta", &[&apple.concat()]);
    let own_name = pack(b"udta", &[&pack(b"name", &[b"Left eye"])]);
    let stored = saying(&[user, apple].concat(), &own_name);

    let film = whole(&stored);
    let film = film.film();
    assert_eq!(film.container(), Some(Container::Mp4));
    assert_eq!(film.brands(), [*b"mp42", *b"isom", *b"mp42"]);
    let at = |own: &[u8]| {
        u64::try_from(stored.windows(own.len()).position(|all| all == own).unwrap()).unwrap()
    };
    let spot = |latitude, longitude, altitude| Value::Place { latitude, longitude, altitude };
    let (all, eng) = (About::Film, Some(*b"eng"));
    let wanted: Vec<Said> = vec![
        (all, Key::Title, "©nam".into(), text("Titel"), Some(*b"deu")),
        (all, Key::Title, "©nam".into(), text("Café"), None),
        (all, Key::Location, "©xyz".into(), spot(40.5, -74.25, Some(12.0)), eng),
        (all, Key::Title, "titl".into(), text("Hi"), eng),
        (all, Key::Place, "loci/name".into(), text("Here"), eng),
        (all, Key::Location, "loci".into(), spot(1.25, -0.5, Some(2.0)), eng),
        (all, Key::Other, "loci/notes".into(), text("by hand"), eng),
        (all, Key::Date, "yrrc".into(), Value::Whole(2024), None),
        (all, Key::Other, "XYZW".into(), Value::Data { at: at(b"12345"), size: 5 }, None),
        (all, Key::Artist, "©ART".into(), text("Zoë"), None),
        (all, Key::Number, "trkn".into(), Value::Part { number: 3, of: 12 }, None),
        (all, Key::Other, "tmpo".into(), Value::Whole(120), None),
        (
            all,
            Key::Cover,
            "covr".into(),
            Value::File { kind: "image/jpeg".into(), at: at(b"\xFF\xD8\xFF"), size: 7 },
            None,
        ),
        (all, Key::Other, "com.example:mood".into(), text("calm"), None),
        (all, Key::Comment, "©cmt".into(), text("bad \u{FFFD}"), None),
        (
            all,
            Key::Location,
            "com.apple.quicktime.location.ISO6709".into(),
            spot(1.5, 2.5, None),
            None,
        ),
        (all, Key::Make, "com.apple.quicktime.make".into(), text("Apple"), None),
        (all, Key::Other, "com.android.capture.fps".into(), Value::Real(240.0), None),
        (About::Track(0), Key::Title, "name".into(), text("Left eye"), None),
    ];
    let own = said(film);
    for (own, wanted) in own.iter().zip(&wanted) {
        assert_eq!(own, wanted);
    }
    assert_eq!((own.len(), film.notes_left_out()), (wanted.len(), 0));
    let damaged: Vec<&str> =
        film.notes().iter().filter(|own| own.is_damaged).map(|own| own.name.as_str()).collect();
    assert_eq!(damaged, ["©cmt"]);
}

#[test]
fn there_is_an_end_to_what_a_film_says() {
    let word = |own: &[u8]| {
        let long = u16::try_from(own.len()).unwrap().to_be_bytes();
        pack(b"\xA9cmt", &[&long, &[0, 0], own])
    };
    // One text more than all together may have, and a longer list than there may be.
    let long = vec![b'a'; 65_000];
    let all = vec![word(&long); 20].concat();
    let film = whole(&saying(&pack(b"udta", &[&all]), &[]));
    let film = film.film();
    assert_eq!((film.notes().len(), film.notes_left_out()), (16, 4));
    let all = vec![word(b"a"); 5000].concat();
    let film = whole(&saying(&pack(b"udta", &[&all]), &[]));
    assert_eq!((film.film().notes().len(), film.film().notes_left_out()), (4096, 904));
    let own = vec![b'a'; 70_000];
    let list = pack(b"ilst", &[&pack(b"ldes", &[&data(1, &own)])]);
    let film = whole(&saying(&pack(b"meta", &[&[0; 4], &pack(b"hdlr", &[&[0; 25]]), &list]), &[]));
    let note = &film.film().notes()[0];
    assert!(note.is_cut && !note.is_damaged && note.key == Key::Synopsis);
    assert_eq!(note.value, Value::Text("a".repeat(65_535)));
}

#[test]
fn times_are_told_once() {
    // In a film of version 0: when it was made, and changed, since 1904.
    let mut stored = saying(&[], &[]);
    let find = |own: &[u8]| stored.windows(4).position(|all| all == own).unwrap() + 8;
    let (film, track) = (find(b"mvhd"), find(b"tkhd"));
    for (at, made, changed) in
        [(film, 3_786_912_000_u32, 3_786_912_001_u32), (track, 3_786_912_000, 3_786_912_009)]
    {
        stored[at..at + 8].copy_from_slice(&fours(&[made, changed]));
    }
    let time = |seconds| Value::Time { seconds, nanoseconds: 0 };
    // 2024-01-01.
    let wanted: Vec<Said> = vec![
        (About::Film, Key::Created, "created".into(), time(1_704_067_200), None),
        (About::Film, Key::Modified, "modified".into(), time(1_704_067_201), None),
        (About::Track(0), Key::Modified, "modified".into(), time(1_704_067_209), None),
    ];
    assert_eq!(said(whole(&stored).film()), wanted);
}

#[test]
fn what_ffmpeg_writes_of_a_film_is_told() {
    let folder = std::env::temp_dir().join(format!("paranoid-film-notes-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for (name, more, container) in [
        ("one.mp4", &[][..], Container::Mp4),
        ("two.mov", &[][..], Container::QuickTime),
        ("three.mov", &["-movflags", "use_metadata_tags"][..], Container::QuickTime),
        ("four.3gp", &["-s", "176x144"][..], Container::Mp4),
    ] {
        let path = folder.join(name);
        let ended = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=64x64:d=0.2",
                "-c:v",
                "mpeg4",
            ])
            .args(["-metadata", "title=Ein Märchen", "-metadata", "location=+48.8577+002.2950/"])
            .args([
                "-metadata",
                "comment=so what",
                "-metadata",
                "creation_time=2024-01-01T00:00:00Z",
            ])
            .args(more)
            .arg(&path)
            .output()
            .unwrap();
        assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stderr));
        let reader = whole(&std::fs::read(&path).unwrap());
        let film = reader.film();
        assert_eq!(film.container(), Some(container), "{name}");
        let find =
            |key| film.notes().iter().find(|own| own.key == key).map(|own| own.value.clone());
        assert_eq!(find(Key::Title), Some(Value::Text("Ein Märchen".into())), "{name}");
        let time = Value::Time { seconds: 1_704_067_200, nanoseconds: 0 };
        assert_eq!(find(Key::Created), Some(time), "{name}");
        let Some(Value::Place { latitude, longitude, .. }) = find(Key::Location) else {
            panic!("{name}: {:?}", film.notes());
        };
        assert!((latitude - 48.8577).abs() < 0.001 && (longitude - 2.295).abs() < 0.001, "{name}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
