//! Films against the sums that the encoder has put in them of its own pictures (`decoded picture hash`, §D.3.19): it and this decoder
//! know nothing of each other.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::many_single_char_names,
    clippy::disallowed_methods,
    reason = "a test: films that are known, where a failure is a test failure; and a digest, whose letters are those of its standard"
)]

mod x265;

use paranoid_hevc::{Limits, Picture, Run, cut, units};
use std::sync::atomic::AtomicBool;
use x265::{Asked, Drawn, moving, wide};

/// The digest of RFC 1321.
struct Md5 {
    state: [u32; 4],
    sines: Vec<u32>,
    rest: Vec<u8>,
    long: u64,
}

impl Md5 {
    fn new() -> Self {
        let sine = |i: u32| (f64::from(i).sin().abs() * 4_294_967_296.0).floor();
        let sines = (1..=64).map(|i| format!("{:.0}", sine(i)).parse().unwrap()).collect();
        let state = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
        Self { state, sines, rest: Vec::new(), long: 0 }
    }

    fn add(&mut self, data: &[u8]) {
        self.long += u64::try_from(data.len()).unwrap();
        self.rest.extend_from_slice(data);
        let all = std::mem::take(&mut self.rest);
        let blocks = all.as_chunks::<64>();
        self.rest = blocks.1.to_vec();
        for own in blocks.0 {
            self.block(own);
        }
    }

    fn block(&mut self, block: &[u8; 64]) {
        const TURNS: [[u32; 4]; 4] =
            [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
        let mut words = [0u32; 16];
        for (slot, own) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_le_bytes(*own);
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, 5 * i + 1),
                2 => (b ^ c ^ d, 3 * i + 5),
                _ => (c ^ (b | !d), 7 * i),
            };
            let sum = a.wrapping_add(f).wrapping_add(self.sines[i]).wrapping_add(words[g % 16]);
            (a, d, c) = (d, c, b);
            b = b.wrapping_add(sum.rotate_left(TURNS[i / 16][i % 4]));
        }
        for (own, new) in self.state.iter_mut().zip([a, b, c, d]) {
            *own = own.wrapping_add(new);
        }
    }

    fn end(mut self) -> Vec<u8> {
        let bits = self.long * 8;
        let more = 64 - (self.rest.len() + 9) % 64;
        let mut end = vec![0x80];
        end.resize(1 + more % 64, 0);
        end.extend(bits.to_le_bytes());
        self.add(&end);
        self.state.iter().flat_map(|own| own.to_le_bytes()).collect()
    }
}

/// The kinds of units that say something of the picture before them (`SUFFIX_SEI_NUT`), and what such a sum is there (§D.2.1).
const AFTER: u8 = 40;
const SUM: u8 = 132;

/// The sums of a picture that its sample has: of each plane 16 bytes.
fn told(sample: &[u8]) -> Vec<Vec<u8>> {
    let unit = units(sample).find(|own| own[0] >> 1 == AFTER).unwrap();
    // (Without the bytes that are only there so that nothing looks like a start code, §7.4.1.)
    let (mut plain, mut zeros) = (Vec::new(), 0);
    for own in &unit[2..] {
        if *own == 3 && zeros == 2 {
            zeros = 0;
            continue;
        }
        zeros = if *own == 0 { zeros + 1 } else { 0 };
        plain.push(*own);
    }
    let (head, sums) = plain.split_first_chunk().unwrap();
    let [kind, long, how]: &[u8; 3] = head;
    assert_eq!((*kind, *how), (SUM, 0), "not the digest that was asked for");
    sums[..usize::from(*long) - 1].chunks(16).map(<[u8]>::to_vec).collect()
}

fn sums(picture: &Picture) -> Vec<Vec<u8>> {
    let format = picture.format;
    let depths = [format.depth, format.colour_depth, format.colour_depth];
    let one = |(plane, depth): (_, u8)| {
        let bytes = if depth > 8 { 2 } else { 1 };
        let mut own = Md5::new();
        own.add(
            &wide(plane)
                .into_iter()
                .flat_map(|own| own.to_le_bytes().into_iter().take(bytes))
                .collect::<Vec<u8>>(),
        );
        own.end()
    };
    picture.planes.iter().zip(depths).map(one).collect()
}

/// Films of tools that say how one picture is made of others. (Their sides are whole blocks: what is hidden is in the sums too.)
fn films() -> Vec<Asked> {
    let plain =
        Asked { drawn: Drawn::Waves, size: (208, 136), layout: 1, depth: 8, coarse: 26, more: "" };
    let some = |more| Asked { more, ..plain };
    vec![
        some("--ctu 64 --bframes 4 --b-adapt 0"),
        some("--ctu 16 --bframes 0 --ref 5"),
        some("--ctu 32 --bframes 3 --rect --amp --rd 6 --ref 4 --me star --subme 7"),
        some("--ctu 32 --bframes 3 --max-merge 5 --no-temporal-mvp --weightb"),
        some("--ctu 32 --slices 2 --bframes 2 --constrained-intra"),
        some("--ctu 64 --bframes 3 --b-pyramid --tu-inter-depth 4 --limit-tu 0 --tskip --rd 4"),
        some("--ctu 32 --no-deblock --bframes 3 --no-sao"),
        some("--ctu 32 --deblock 4:-3 --bframes 3 --cbqpoffs 5 --crqpoffs -5"),
        some("--ctu 32 --scaling-list default --aq-mode 3 --qg-size 16 --bframes 2"),
        Asked { drawn: Drawn::Screen, more: "--ctu 32 --cu-lossless --bframes 3 --rd 4", ..plain },
        Asked { drawn: Drawn::Noise, coarse: 12, more: "--ctu 32 --bframes 3", ..plain },
        Asked { depth: 10, more: "--ctu 32 --bframes 4 --weightb --amp --rect", ..plain },
        Asked { depth: 12, layout: 2, more: "--ctu 32 --bframes 3", ..plain },
        Asked { depth: 10, layout: 3, more: "--ctu 64 --bframes 3 --rect", ..plain },
        Asked { layout: 0, more: "--ctu 32 --bframes 3", ..plain },
    ]
}

#[test]
fn films_are_what_their_encoder_says() {
    std::thread::scope(|scope| {
        for (number, asked) in (0u32..).zip(films()) {
            scope.spawn(move || check(asked, (1 + number % 5, number % 3)));
        }
    });
}

fn check(asked: Asked, by: (u32, u32)) {
    // (Longer than any run of pictures between two that are made of one before them.)
    const COUNT: usize = 11;
    let more = format!("--hash 1 {}", asked.more);
    let asked = Asked { more: more.leak(), ..asked };
    let film = moving(asked, COUNT, by);
    let samples: Vec<&[u8]> = cut(&film).collect();
    assert_eq!(samples.len(), COUNT, "{asked:?}");
    let mut run = Run::new(Limits::default());
    for sample in &samples {
        assert!(run.push(sample).unwrap().sound);
    }
    let made = (0..COUNT).filter(|own| run.uses(*own).next().is_some()).count();
    assert!(made + 1 >= COUNT, "{made} are made of others: {asked:?}");
    for (number, sample) in samples.iter().enumerate() {
        let own = run.picture(number, |own| samples[own], &AtomicBool::new(false));
        let own = own.unwrap().unwrap();
        assert!(own.complete);
        let (wanted, found) = (told(sample), sums(&own));
        assert_eq!(wanted.len(), own.planes.len());
        assert!(wanted == found, "picture {number} of {asked:?}");
    }
}

#[test]
fn the_digest_is_that_of_its_standard() {
    let of = |own: &[u8]| {
        let mut sum = Md5::new();
        sum.add(own);
        sum.end()
    };
    // (RFC 1321, §A.5.)
    assert_eq!(of(b"abc")[..4], [0x90, 0x01, 0x50, 0x98]);
    let long = b"12345678901234567890123456789012345678901234567890123456789012345678901234567890";
    assert_eq!(of(long)[..4], [0x57, 0xed, 0xf4, 0xa2]);
}
