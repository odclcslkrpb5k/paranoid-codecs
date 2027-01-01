//! What is made is read again, by our own reader and by another.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests panic"
)]
use paranoid_deflate::{Deflate, Effort, Zlib, deflate, zlib};

const ALL: [Effort; 3] = [Effort::Fast, Effort::Normal, Effort::Small];

/// Numbers by lot (xorshift64).
struct Lot(u64);

impl Lot {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 9).unwrap() % below.max(1)
    }
}

/// Bytes of so many kinds, and repeats of what was there, near and far, short and long.
fn some(lot: &mut Lot, size: usize, kinds: usize) -> Vec<u8> {
    let mut own = Vec::new();
    while own.len() < size {
        if own.len() > 10 && lot.next(3) == 0 {
            let back = 1 + lot.next(own.len().min(33_000));
            for _ in 0..lot.next(400) {
                own.push(own[own.len() - back]);
            }
        } else {
            own.push(u8::try_from(lot.next(kinds)).unwrap());
        }
    }
    own
}

fn is_read(made: &[u8], own: &[u8], name: &str) {
    let back = paranoid_inflate::zlib(made, own.len() + 1);
    assert_eq!(back.problem, None, "{name}");
    assert!(back.data == own, "{name}");
    let other = miniz_oxide::inflate::decompress_to_vec_zlib(made).unwrap();
    assert!(other == own, "{name}");
}

/// Given at once or in pieces, the same comes of it.
#[test]
fn what_is_made_is_read() {
    let mut lot = Lot(7);
    let mut all = vec![vec![], vec![1], vec![1, 2, 3], vec![0; 300_000], some(&mut lot, 65_535, 9)];
    for turn in 0..40 {
        let size = lot.next(150_000);
        let kinds = 1 + lot.next(256.min(1 + turn * 7));
        all.push(some(&mut lot, size, kinds));
    }
    for (turn, own) in all.iter().enumerate() {
        for effort in ALL {
            let name = format!("{turn} {effort:?}");
            let made = zlib(own, effort).unwrap();
            is_read(&made, own, &name);
            let (mut writer, mut pieces) = (Zlib::new(effort).unwrap(), Vec::new());
            let mut rest = own.as_slice();
            while !rest.is_empty() {
                let (piece, after) = rest.split_at((1 + lot.next(70_000)).min(rest.len()));
                writer.push(piece, &mut pieces).unwrap();
                rest = after;
            }
            writer.finish(&mut pieces).unwrap();
            assert!(pieces == made, "{name}");
        }
    }
}

/// What cannot be made smaller is hardly larger.
#[test]
fn nothing_grows() {
    let mut lot = Lot(3);
    for size in [0, 1, 100, 16_384, 65_535, 200_000] {
        let own: Vec<u8> = (0..size).map(|_| u8::try_from(lot.next(256)).unwrap()).collect();
        for effort in ALL {
            let made = zlib(&own, effort).unwrap();
            is_read(&made, &own, "by lot");
            assert!(made.len() <= size + 11 + size / 16_384 * 5, "{size} {}", made.len());
        }
    }
}

/// As small as what others make, or smaller; and the more effort, the smaller.
#[test]
fn as_small_as_others() {
    let mut lot = Lot(11);
    let text = include_bytes!("../src/find.rs").repeat(1);
    let few = some(&mut lot, 300_000, 20);
    for own in [&text, &few] {
        let sizes = ALL.map(|effort| zlib(own, effort).unwrap().len());
        assert!(sizes[0] >= sizes[1] && sizes[1] >= sizes[2], "{sizes:?}");
        for (size, level) in sizes.iter().zip([1u8, 6, 9]) {
            let other = miniz_oxide::deflate::compress_to_vec_zlib(own, level).len();
            // (Of what is made by lot, where repeats lie anywhere, a few in a hundred more.)
            let more = if own.len() < 100_000 { other / 200 } else { other / 20 };
            assert!(*size <= other + more, "{size} {other} {level}");
        }
    }
    // (So little is best written with the codes that are always there, and what is all the same takes almost nothing.)
    assert!(deflate(b"abcabcabcabc", Effort::Normal).unwrap().len() <= 7);
    assert!(deflate(&vec![9; 1 << 20], Effort::Fast).unwrap().len() < 1100);
}

/// Of deflate alone there is nothing but deflate.
#[test]
fn without_a_wrapper() {
    let own = b"a rose is a rose is a rose";
    let mut made = vec![42];
    let mut writer = Deflate::new(Effort::Small).unwrap();
    writer.push(own, &mut made).unwrap();
    writer.finish(&mut made).unwrap();
    assert_eq!(made[0], 42);
    assert_eq!(made[1..], deflate(own, Effort::Small).unwrap());
    assert_eq!(paranoid_inflate::inflate(&made[1..], 100).data, own);
    let wrapped = zlib(own, Effort::Small).unwrap();
    assert_eq!(wrapped[2..wrapped.len() - 4], made[1..]);
}
