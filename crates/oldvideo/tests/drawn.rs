//! Each kind of stored thing, by hand, and the picture it draws: a letter for each pixel, which is the number of its colour.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: built inputs, where a failure is a test failure"
)]

use paranoid_oldvideo::{Codec, Limits, Palette, Picture, Run, Setup, repaint};
use std::sync::atomic::AtomicBool;

/// A palette whose colours are their own numbers, in red.
fn numbered() -> Palette {
    let mut own = [[0; 3]; 256];
    for (to, number) in own.iter_mut().zip(0..=255) {
        *to = [number, 0, 7];
    }
    own
}

fn setup(codec: Codec, (width, height): (u32, u32), bits: u8) -> Setup {
    Setup { codec, width, height, bits, palette: (bits <= 8).then(numbered) }
}

/// The pictures of a film, and of each whether nothing before it is needed and whether it could be read.
fn film(setup: &Setup, samples: &[&[u8]]) -> Vec<(Picture, bool, bool)> {
    let mut run = Run::new(Limits::default(), setup).unwrap();
    for own in samples {
        run.push(own).unwrap();
    }
    let go = AtomicBool::new(false);
    let mut all = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| samples[at], &go).unwrap().unwrap();
        let said = run.said(at);
        assert_eq!(own.complete, said.sound);
        all.push((own, said.begins, said.sound));
    }
    all
}

/// The numbers of the pixels as letters: 0 to 9, and then from `a` on.
fn letters(own: &Picture) -> String {
    let mut all = String::new();
    for line in own.pixels.chunks(usize::try_from(own.width).unwrap() * 4) {
        for own in line.chunks(4) {
            assert_eq!(own[1..], [0, 7, 255]);
            all.push(char::from_digit(own[0].into(), 36).unwrap());
        }
        all.push(' ');
    }
    all.trim_end().to_owned()
}

/// Red, green and blue of a line's pixels, and how opaque they are.
fn line(own: &Picture, y: usize) -> &[[u8; 4]] {
    let wide = usize::try_from(own.width).unwrap();
    &own.pixels.as_chunks().0[y * wide..][..wide]
}

const WHITE: [u8; 4] = [255; 4];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

#[test]
fn microsoft_video_1_of_8_bits() {
    // From the lowest squares up: two colours, eight, one, and one that stays.
    let all = [&[1, 0, 5, 6][..], &[0, 0x90, 1, 2, 3, 4, 5, 6, 7, 8], &[9, 0x80, 1, 0x84]].concat();
    let own = film(&setup(Codec::Video1, (8, 8), 8), &[&all, &[2, 0x84, 3, 0x83, 1, 0x84]]);
    assert_eq!(
        letters(&own[0].0),
        "99990000 99990000 99990000 99990000 66665687 66666688 66662244 56662244"
    );
    assert_eq!(
        letters(&own[1].0),
        "33330000 33330000 33330000 33330000 66665687 66666688 66662244 56662244"
    );
    assert_eq!((own[0].1, own[1].1, own[1].2), (true, false, true));
}

#[test]
fn microsoft_video_1_of_16_bits() {
    let red = [0, 0x7C];
    // One colour (whose first bit says that it is one); two; and eight, which the first bit of the first says.
    let eight = [[1, 0x80], [2, 0], [3, 0], [4, 0], [5, 0], [6, 0], [7, 0], [8, 0]];
    let all = [&[0, 0xFC, 1, 0], &red[..], &[0xFF, 0x7F], &[0, 0], eight.as_flattened()].concat();
    let own = film(&setup(Codec::Video1, (12, 4), 16), &[&all]);
    let own = &own[0].0;
    assert_eq!(line(own, 0)[..8], [RED, RED, RED, RED, WHITE, WHITE, WHITE, WHITE]);
    assert_eq!(line(own, 3)[..8], [RED, RED, RED, RED, RED, WHITE, WHITE, WHITE]);
    // (Five bits, of which the highest are said again: blue of 2, 4, 6 and 8 of 31.)
    let blue = |own: u8| [0, 0, own, 255];
    assert_eq!(line(own, 3)[8..], [blue(16), blue(16), blue(33), blue(33)]);
    assert_eq!(line(own, 0)[8..], [blue(49), blue(49), blue(66), blue(66)]);
}

#[test]
fn microsoft_rle() {
    // Three alike; the next line; a step; three as they are, and a byte that makes them even; the next line; and the end.
    let all =
        [&[3, 7, 0, 0][..], &[0, 2, 1, 0], &[0, 3, 1, 2, 3, 0xEE], &[0, 0, 6, 4, 0, 1]].concat();
    // Up two lines at once.
    let more = [0, 2, 4, 2, 2, 9, 0, 1];
    let own = film(&setup(Codec::Rle, (6, 3), 8), &[&all, &more]);
    assert_eq!(letters(&own[0].0), "444444 012300 777000");
    assert_eq!(letters(&own[1].0), "444499 012300 777000");
    // Of 4 bits: five of two in turn; and three as they are, in two bytes.
    let all = [&[5, 0x12, 0, 0][..], &[0, 3, 0x34, 0x5F, 2, 0x67], &[0, 0, 0, 1]].concat();
    let own = film(&setup(Codec::Rle, (5, 2), 4), &[&all]);
    assert_eq!(letters(&own[0].0), "34567 12121");
    // One that is not packed at all, from the lowest line up, each as long as whole fours of bytes.
    let own = film(&setup(Codec::Rle, (3, 2), 8), &[&[1, 2, 3, 0, 4, 5, 6, 0]]);
    assert_eq!((letters(&own[0].0).as_str(), own[0].1), ("456 123", true));
    let own = film(&setup(Codec::Rle, (3, 2), 4), &[&[0x12, 0x30, 0, 0, 0x45, 0x60, 0, 0]]);
    assert_eq!(letters(&own[0].0), "456 123");
}

/// A picture of Animation: which lines, and what they hold.
fn animation(from: u8, count: u8, own: &[u8]) -> Vec<u8> {
    [&[0, 0, 0, 0, 0, 8, 0, from, 0, 0, 0, count, 0, 0][..], own].concat()
}

#[test]
fn quicktime_animation_of_few_colours() {
    // Four as they are, and four that come twice; the next line begins with four that stay. Then nothing more.
    let all = animation(1, 2, &[1, 1, 1, 2, 3, 4, 0xFE, 5, 6, 7, 8, 0xFF, 2, 1, 9, 9, 9, 9, 0xFF]);
    let own = film(&setup(Codec::Animation, (12, 3), 8), &[&all, &[0, 0, 0, 8]]);
    assert_eq!(letters(&own[0].0), "000000000000 123456785678 000099990000");
    assert_eq!((letters(&own[1].0), own[1].2), (letters(&own[0].0), true));
    // A step in the midst of a line.
    let all = animation(0, 1, &[1, 1, 1, 1, 1, 1, 0, 2, 1, 3, 3, 3, 3, 0xFF]);
    let own = film(&setup(Codec::Animation, (12, 1), 8), &[&all]);
    assert_eq!(letters(&own[0].0), "111100003333");
    // As many pixels as the line has, but four of them twice, and four of what was before are left.
    let all = animation(0, 1, &[1, 2, 1, 1, 1, 1, 2, 2, 2, 2, 0, 0, 1, 3, 3, 3, 3, 0xFF]);
    let own = film(&setup(Codec::Animation, (12, 1), 8), &[&all, &all]);
    assert_eq!((letters(&own[1].0).as_str(), own[1].1), ("111133330000", false));
    // Of 4 bits and of 2, so many at once as 32 bits have.
    let all = animation(0, 1, &[1, 1, 0x12, 0x34, 0x56, 0x78, 0xFF]);
    assert_eq!(letters(&film(&setup(Codec::Animation, (8, 1), 4), &[&all])[0].0), "12345678");
    let all = animation(0, 1, &[1, 1, 0b0001_1011, 0, 0xFF, 0b1110_0100, 0xFF]);
    let own = film(&setup(Codec::Animation, (16, 1), 2), &[&all]);
    assert_eq!(letters(&own[0].0), "0123000033333210");
    // Of one bit: how far on, and whether to the next line, is before each run.
    let all = animation(
        0,
        3,
        &[0x80, 1, 0x80, 1, 0, 1, 0xFF, 0xFF, 0x81, 0xFF, 0x80, 0xFE, 0xF0, 0, 0, 0],
    );
    let own = film(&setup(Codec::Animation, (32, 3), 1), &[&all]);
    assert_eq!(
        letters(&own[0].0),
        "10000000000000011111111111111111 00000000000000000000000000000000 11110000000000001111000000000000"
    );
}

#[test]
fn quicktime_animation_of_many_colours() {
    let one =
        |bits, own: &[u8]| film(&setup(Codec::Animation, (3, 1), bits), &[&animation(0, 1, own)]);
    let own = one(16, &[2, 0xFE, 0x7C, 0, 0xFF]);
    assert_eq!(line(&own[0].0, 0), [BLACK, RED, RED]);
    let own = one(24, &[1, 1, 1, 2, 3, 0xFE, 255, 255, 255, 0xFF]);
    assert_eq!((line(&own[0].0, 0), own[0].1), (&[[1, 2, 3, 255], WHITE, WHITE][..], true));
    // How opaque it is comes first.
    let own = one(32, &[1, 3, 4, 1, 2, 3, 5, 1, 2, 3, 6, 1, 2, 3, 0xFF]);
    assert_eq!(line(&own[0].0, 0), [[1, 2, 3, 4], [1, 2, 3, 5], [1, 2, 3, 6]]);
}

#[test]
fn quicktime_video() {
    let white = [0x7F, 0xFF];
    let all = [
        &[0xE1, 0, 0, 0][..],
        // Two of one colour.
        &[0xA1, 0x7C, 0],
        // One of four: two that are told, and two between them.
        &[0xC0, 0x7F, 0xFF, 0, 0, 0b0001_1011, 0, 0xFF, 0xAA],
        // The same without a code, which the first bit of the second colour says.
        &[0, 0, 0xFF, 0xFF, 0b0001_1011, 0, 0, 0],
        // One that stays; and one of sixteen colours.
        &[0x80],
        &[0x7C, 0],
        &white.repeat(14),
        &[0, 0],
    ]
    .concat();
    let own = film(&setup(Codec::Video, (12, 8), 16), &[&all]);
    let own = &own[0].0;
    let grey = |own: u8| [own, own, own, 255];
    // (11 and 21 parts of 32 of 31: 10 and 20, and so in eight bits.)
    let (dark, light) = (grey(82), grey(165));
    assert_eq!(line(own, 0)[..8], [RED; 8]);
    assert_eq!(line(own, 0)[8..], [BLACK, dark, light, WHITE]);
    assert_eq!((line(own, 1)[8], line(own, 2)[8], line(own, 3)[8]), (BLACK, WHITE, light));
    assert_eq!(line(own, 4)[..4], [WHITE, light, dark, BLACK]);
    assert_eq!(line(own, 4)[4..], [BLACK, BLACK, BLACK, BLACK, RED, WHITE, WHITE, WHITE]);
    assert_eq!(line(own, 7)[8..], [WHITE, WHITE, WHITE, BLACK]);
}

#[test]
fn quicktime_graphics() {
    let one = |own: &[u8]| {
        let own = [&[0xE1, 0, 0, 0][..], own].concat();
        let own = film(&setup(Codec::Graphics, (8, 8), 8), &[&own]);
        assert!(own[0].2);
        letters(&own[0].0)
    };
    // One colour; the same again; one that stays, and one whose count is in a byte.
    assert_eq!(
        one(&[0x60, 5, 0x20, 0x00, 0x70, 0, 6]),
        "55555555 55555555 55555555 55555555 00006666 00006666 00006666 00006666"
    );
    // The two before, again.
    assert_eq!(
        one(&[0x60, 1, 0x60, 2, 0x40]),
        "11112222 11112222 11112222 11112222 11112222 11112222 11112222 11112222"
    );
    // Two colours, which are said once and are known by their number after that.
    assert_eq!(
        one(&[0x80, 1, 2, 0x80, 1, 0x80, 3, 4, 0, 0, 0x91, 0, 0xFF, 0, 0, 0xF0]),
        "21113333 11113333 11113333 11123333 22221111 22221111 11112222 11111111"
    );
    // Four, and eight.
    assert_eq!(
        one(&[0xA0, 1, 2, 3, 4, 0x1B, 0, 0, 0xFF, 0xB0, 0, 0xFF, 0, 0, 0]),
        "12344444 11111111 11111111 44441111 00000000 00000000 00000000 00000000"
    );
    // (Twelve bits of each two bytes are a line, and what is left over makes the last one: 0 to 7, 7 to 4 and 3 to 0.)
    let bits = [0o0123, 0o4567, 0o7654].map(|own| u16::to_be_bytes(own << 4));
    let mut bits = bits.concat();
    (bits[1], bits[3], bits[5]) =
        (bits[1] | 0o0321u16.to_be_bytes()[0], bits[3] | 0xD, bits[5] | 1);
    let own = [&[0xC0, 1, 2, 3, 4, 5, 6, 7, 8][..], &bits, &[0xD0, 0], &[0; 6]].concat();
    assert_eq!(
        one(&own),
        "12341111 56781111 87651111 14321111 00000000 00000000 00000000 00000000"
    );
    // Sixteen, as they are.
    let own = [&[0xE0][..], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]].concat();
    assert_eq!(
        one(&own),
        "12340000 56780000 9abc0000 defg0000 00000000 00000000 00000000 00000000"
    );
}

/// A strip of Cinepak: its sides, and its parts.
fn strip(top: u8, bottom: u8, right: u8, parts: &[(u8, &[u8])]) -> Vec<u8> {
    let long = |own: usize| u8::try_from(own).unwrap();
    let mut own = Vec::new();
    for (kind, inside) in parts {
        own.extend([*kind, 0, 0, long(inside.len() + 4)]);
        own.extend(*inside);
    }
    [&[0x10, 0, 0, long(own.len() + 12), 0, top, 0, 0, 0, bottom, 0, right][..], &own].concat()
}

/// A picture of them.
fn cinepak(flags: u8, strips: &[Vec<u8>]) -> Vec<u8> {
    let count = u8::try_from(strips.len()).unwrap();
    [&[flags, 0, 0, 0, 0, 0, 0, 0, 0, count][..], &strips.concat()].concat()
}

#[test]
fn cinepak_of_a_palette() {
    let form = setup(Codec::Cinepak, (8, 8), 8);
    let books: [(u8, &[u8]); 2] =
        [(0x24, &[1, 2, 3, 4, 5, 6, 7, 8]), (0x26, &[9, 9, 9, 9, 1, 2, 3, 4])];
    // One of four small squares, and one of one made larger. The second strip goes on below it, with the books of the first.
    let above = strip(0, 4, 8, &[books[0], books[1], (0x30, &[0x80, 0, 0, 0, 0, 1, 0, 1, 1])]);
    let below = strip(0, 4, 8, &[(0x32, &[0, 1])]);
    // Then only what changes: the first entry of a book, and the second square.
    let marks = [0x80, 0, 0, 0, 8, 8, 8, 8];
    let first = strip(0, 4, 8, &[(0x25, &marks), (0x31, &[0x60, 0, 0, 0, 0, 0, 0, 0])]);
    let stays = strip(4, 8, 8, &[(0x31, &[0, 0, 0, 0])]);
    let all = [cinepak(0, &[above, below]), cinepak(1, &[first, stays])];
    let own = film(&form, &[&all[0], &all[1]]);
    assert_eq!(
        letters(&own[0].0),
        "12561122 34781122 12563344 34783344 99991122 99991122 99993344 99993344"
    );
    assert_eq!(
        letters(&own[1].0),
        "12568888 34788888 12568888 34788888 99991122 99991122 99993344 99993344"
    );
    assert_eq!((own[0].1, own[1].1, own[1].2), (true, false, true));
    // One that draws all, but from a book that it has from the picture before.
    let own = strip(0, 8, 8, &[(0x32, &[0, 1, 0, 1])]);
    let own = cinepak(1, &[own]);
    let own = film(&form, &[&all[0], &own]);
    assert_eq!((own[1].1, own[1].2), (false, true));
    assert!(letters(&own[1].0).starts_with("99991122 "));
}

#[test]
fn cinepak_of_colours() {
    let form = Setup { palette: None, ..setup(Codec::Cinepak, (4, 4), 24) };
    let book = [100, 0, 255, 50, 10, 0xEC];
    let own = strip(0, 4, 4, &[(0x22, &book), (0x32, &[0])]);
    let own = &film(&form, &[&cinepak(0, &[own])])[0].0;
    // (Red is lighter by twice the second, -20; blue by twice the first, 10; and green darker by half the first and all of the second.)
    assert_eq!(
        line(own, 0),
        [[60, 115, 120, 255], [60, 115, 120, 255], [0, 15, 20, 255], [0, 15, 20, 255]]
    );
    assert_eq!(line(own, 3)[1..3], [[215, 255, 255, 255], [10, 65, 70, 255]]);
    // Greys without a palette are what they are.
    let own = strip(0, 4, 4, &[(0x26, &[7, 8, 9, 10]), (0x32, &[0])]);
    let own = &film(&form, &[&cinepak(0, &[own])])[0].0;
    assert_eq!((line(own, 0)[0], line(own, 3)[3]), ([7, 7, 7, 255], [10, 10, 10, 255]));
}

/// A description of pictures as Windows has it.
fn windows(name: [u8; 4], bits: u8, palette: &[u8]) -> Vec<u8> {
    let mut own = [0; 40];
    (own[0], own[4], own[14]) = (40, 6, bits);
    // (A height below 0.)
    own[8..12].copy_from_slice(&(-4i32).to_le_bytes());
    own[16..20].copy_from_slice(&name);
    [&own[..], palette].concat()
}

#[test]
fn what_a_windows_film_says() {
    let own = Setup::of_windows(&windows(*b"MSVC", 8, &[1, 2, 3, 0, 4, 5, 6, 0])).unwrap();
    assert_eq!((own.codec, own.width, own.height, own.bits), (Codec::Video1, 6, 4, 8));
    assert_eq!(own.palette.unwrap()[..3], [[3, 2, 1], [6, 5, 4], [0; 3]]);
    for (name, wanted) in [
        (*b"cvid", Some(Codec::Cinepak)),
        (*b"CRAM", Some(Codec::Video1)),
        (*b"WHAM", Some(Codec::Video1)),
        ([1, 0, 0, 0], Some(Codec::Rle)),
        ([2, 0, 0, 0], Some(Codec::Rle)),
        (*b"mrle", Some(Codec::Rle)),
        (*b"rpza", Some(Codec::Video)),
        (*b"smc ", Some(Codec::Graphics)),
        ([0; 4], None),
        (*b"XVID", None),
    ] {
        let own = Setup::of_windows(&windows(name, 24, &[]));
        assert_eq!(own.map(|own| own.codec), wanted);
        assert!(own.is_none_or(|own| own.palette.is_none()));
    }
    assert_eq!(Setup::of_windows(&windows(*b"cvid", 24, &[])[..19]), None);
    // Its palette can change: two colours from the second on, and all.
    let mut own = numbered();
    repaint(&mut own, &[1, 2, 0, 0, 9, 8, 7, 0, 6, 5, 4, 0, 1, 1, 1, 1]);
    assert_eq!(own[..4], [[0, 0, 7], [9, 8, 7], [6, 5, 4], [3, 0, 7]]);
    repaint(&mut own, &[&[0; 4][..], &[1, 2, 3, 0].repeat(256)].concat());
    assert_eq!(own, [[1, 2, 3]; 256]);
}

/// One of `QuickTime`.
fn quicktime(name: [u8; 4], depth: u8, more: &[u8]) -> Vec<u8> {
    let mut own = vec![0; 74];
    (own[25], own[27]) = (6, 4);
    let long = u32::try_from(own.len() + more.len() + 10).unwrap();
    [&long.to_be_bytes()[..], &name, &own, &[0, depth], more].concat()
}

#[test]
fn what_a_quicktime_film_says() {
    // Its own palette: two colours from the second on. (A colour has 16 bits, and one more number before it.)
    let table = [0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 9, 9, 8, 8, 7, 7, 0, 0, 6, 6, 5, 5, 4, 4];
    let first = quicktime(*b"rle ", 8, &table);
    let second = quicktime(*b"smc ", 40, &[0, 40]);
    let both = [&first[..], &second].concat();
    let own = Setup::of_quicktime(&both, 0).unwrap();
    assert_eq!((own.codec, own.width, own.height, own.bits), (Codec::Animation, 6, 4, 8));
    assert_eq!(own.palette.unwrap()[..4], [[0; 3], [9, 8, 7], [6, 5, 4], [0; 3]]);
    // Greys, from white on.
    let own = Setup::of_quicktime(&both, 1).unwrap();
    assert_eq!((own.codec, own.bits), (Codec::Graphics, 8));
    assert_eq!(own.palette.unwrap()[..2], [[255; 3], [254; 3]]);
    assert_eq!(Setup::of_quicktime(&both, 2), None);
    // The one that all know; without its length, as some of Matroska are.
    let own = Setup::of_quicktime(&quicktime(*b"rle ", 4, &[0xFF, 0xFF])[4..], 0).unwrap();
    assert_eq!(own.palette.unwrap()[..2], [[255; 3], [0xFC, 0xF3, 5]]);
    // Many colours have none, and greys of Cinepak are no numbers.
    for (name, depth) in [(*b"rpza", 16), (*b"rle ", 24), (*b"cvid", 24), (*b"cvid", 40)] {
        let own = Setup::of_quicktime(&quicktime(name, depth, &[0xFF, 0xFF]), 0).unwrap();
        assert_eq!(own.palette, None);
    }
    assert_eq!(Setup::of_quicktime(&quicktime(*b"avc1", 24, &[0xFF, 0xFF]), 0), None);
}
