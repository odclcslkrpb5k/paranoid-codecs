//! Archives made by RAR itself, from the tests of libarchive and of `rarfile` (docs/provenance.md): the checksums in them say
//! that all is right.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: its data is its own"
)]

mod made;

use made::{Writer, block, file, old_archive, old_file};
use paranoid_rar::{Error, Kind, Limits, Oddity, Rar, When};

const ENOUGH: Limits = Limits { max_output: 1 << 26, max_work: 1 << 40 };
static ARM: &[u8] = include_bytes!("arm.bin");
static BLAKE: &[u8] = include_bytes!("blake.bin");
static SOLID: &[u8] = include_bytes!("solid.bin");
static OLD: &[u8] = include_bytes!("old.bin");
static OLD_FILTER: &[u8] = include_bytes!("old-filter.bin");
static OLD_TABLES: &[u8] = include_bytes!("old-tables.bin");
static OLD_SOLID: &[u8] = include_bytes!("old-solid.bin");
static VOLUMES: [&[u8]; 3] = [
    include_bytes!("old-volume1.bin"),
    include_bytes!("old-volume2.bin"),
    include_bytes!("old-volume3.bin"),
];

fn open(data: &[u8]) -> Result<Rar<'_>, Error> {
    Rar::open(&[data], ENOUGH)
}

/// The size of each file, or why it is not right.
fn sizes(archive: &Rar<'_>) -> Vec<Result<usize, Error>> {
    let blocks: Vec<_> = (0..archive.blocks()).map(|at| archive.block(at, ENOUGH)).collect();
    archive
        .items()
        .map(|item| {
            let Some(at) = item.block() else { return Ok(0) };
            let block = &blocks[at];
            item.cut(&block.data).map(<[u8]>::len).map_err(|why| block.problem.unwrap_or(why))
        })
        .collect()
}

#[test]
fn files_packed_in_all_ways() {
    for (data, wanted) in [
        (ARM, &[90_808][..]),
        (BLAKE, &[814]),
        (SOLID, &[1200, 4096, 4096, 4096, 4096, 4096, 4096]),
        (OLD, &[20_111, 25, 20, 20_111, 0, 0]),
        (OLD_FILTER, &[204_288]),
        (OLD_TABLES, &[20_131_111]),
        (OLD_SOLID, &[2048, 2048]),
    ] {
        let archive = open(data).unwrap();
        assert_eq!(archive.problem(), None);
        let wanted: Vec<_> = wanted.iter().map(|&size| Ok(size)).collect();
        assert_eq!(sizes(&archive), wanted);
    }
    // All of a solid archive is one block, and else each file is.
    assert_eq!((open(SOLID).unwrap().blocks(), open(OLD).unwrap().blocks()), (1, 4));
}

/// Copies from far away are longer than they say, by one from each of these distances on: for RAR 5, and for RAR 3.
#[test]
fn copies_from_far_are_longer() {
    let slots: Vec<usize> = (0..64).collect();
    let low: Vec<usize> = (0..16).collect();
    for (is_old, steps) in [(false, &[0x101, 0x2001, 0x4_0001][..]), (true, &[0x2000, 0x4_0000])] {
        let copy = if is_old { 271 } else { 262 };
        let main = if is_old { vec![7, 256, copy] } else { vec![7, copy, 305] };
        let slots = &slots[..if is_old { 60 } else { 64 }];
        let mut writer = Writer::new([&main, slots, &low, &[]], 6, is_old);
        writer.symbol(0, 7);
        let mut size = 1;
        while size < 0x4_0010 {
            writer.copy(1, true);
            size += if is_old { 3 } else { 4097 };
        }
        let shortest = if is_old { 3 } else { 2 };
        for (&step, more) in steps.iter().zip(0..) {
            writer.copy(step - 1, false);
            writer.copy(step, false);
            size += 2 * (shortest + more) + 1;
        }
        let data = if is_old {
            writer.symbol(0, 256);
            writer.put(1, 2);
            old_archive(&[old_file("a", false, size, 0, &writer.bytes)])
        } else {
            made::archive(&[file(
                "a",
                1 << 7 | 3 << 10,
                size.into(),
                &block(&writer.bytes, writer.bits(), true, true),
            )])
        };
        let block = open(&data).unwrap().block(0, ENOUGH);
        assert_eq!((block.problem, block.data.len()), (None, size as usize));
        assert!(block.data.iter().all(|own| *own == 7));
    }
}

/// The lowest four bits of a distance can be told for the 16 copies that follow: they are those of the copy before.
#[test]
fn low_bits_of_distances_are_repeated() {
    let bytes: Vec<usize> = (0..50).collect();
    let main = [&bytes[..], &[256, 271]].concat();
    let mut writer = Writer::new([&main, &[12], &[3, 9, 16], &[]], 6, true);
    let mut wanted: Vec<u8> = Vec::new();
    for at in 0..200u32 {
        let own = (at * at * 7 + at / 3) % 50;
        writer.symbol(0, own as usize);
        wanted.push(own as u8);
    }
    let mut low = 0;
    for at in 0..40u32 {
        // Distances of 65 to 96: a bit, and the four that may be left out.
        let high = at / 2 % 2;
        writer.symbol(0, 271);
        writer.symbol(1, 12);
        writer.put(high, 1);
        match at {
            0 | 20 => {
                low = if at == 0 { 3 } else { 9 };
                writer.symbol(2, low as usize);
            }
            1 | 21 => writer.symbol(2, 16),
            2..17 | 22..37 => {}
            _ => writer.symbol(2, low as usize),
        }
        for _ in 0..3 {
            wanted.push(wanted[wanted.len() - (65 + high * 16 + low) as usize]);
        }
    }
    writer.symbol(0, 256);
    writer.put(1, 2);
    let size = wanted.len() as u32;
    let data = old_archive(&[old_file("a", false, size, 0, &writer.bytes)]);
    let block = open(&data).unwrap().block(0, ENOUGH);
    assert_eq!((block.problem, block.data), (None, wanted));
}

/// Noise for the model of RAR 3, in two files of which the second goes on with what the first one left, and with the byte
/// that it named for what is not a byte. The checksums are of what was made when files of RAR itself had been found right.
#[test]
fn the_model_goes_on_from_file_to_file() {
    let mut state = 3u32;
    let mut noise = |begin: &[u8]| {
        let more = (0..3000).map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as u8
        });
        begin.iter().copied().chain(more).collect::<Vec<u8>>()
    };
    // The model, new and of 1 MB and the order 6, with the byte 200; and as it is, without a word of that byte.
    let (first, second) = (noise(&[0x80 | 0x60 | 5, 0, 200]), noise(&[0x80]));
    let data = old_archive(&[
        old_file("a", false, 1500, FIRST, &first),
        old_file("b", true, 1500, SECOND, &second),
    ]);
    assert_eq!(sizes(&open(&data).unwrap()), [Ok(1500), Ok(1500)]);
}

/// What the two files unpack to.
const FIRST: u32 = 0xD404_D492;
const SECOND: u32 = 0xD1FE_8787;

#[test]
fn files_in_more_than_one_volume() {
    let archive = Rar::open(&VOLUMES, ENOUGH).unwrap();
    assert_eq!(sizes(&archive), [Ok(20_111)]);
    // The first, without the others; and the others, without the first.
    for some in [&VOLUMES[..1], &VOLUMES[..2], &VOLUMES[1..], &[VOLUMES[0], VOLUMES[2]]] {
        let archive = Rar::open(some, ENOUGH).unwrap();
        assert!(
            archive.items().all(|item| item.oddities().has(Oddity::CutShort) || some.len() == 2)
        );
        assert!(sizes(&archive).iter().all(Result::is_err), "{:?}", sizes(&archive));
    }
}

#[test]
fn what_is_said_of_files() {
    let links = open(include_bytes!("links.bin")).unwrap();
    let all: Vec<_> = links.items().map(|own| (own.name(), own.kind(), own.target())).collect();
    assert_eq!(
        all,
        [
            ("file.txt", Kind::File, None),
            ("symlink.txt", Kind::Link, Some("file.txt")),
            ("dirlink", Kind::Link, Some("dir")),
            ("dir", Kind::Folder, None),
        ]
    );
    let same = open(include_bytes!("same.bin")).unwrap();
    let same = same.items().last().unwrap();
    assert_eq!((same.kind(), same.target(), same.size()), (Kind::Same, Some("file.txt"), 0));
    // The content of an older link is where it leads.
    let old = open(include_bytes!("old-links.bin")).unwrap();
    let link = old.items().next().unwrap();
    assert_eq!((link.kind(), link.target(), link.permissions()), (Kind::Link, None, Some(0o777)));
    assert_eq!(link.cut(&old.block(link.block().unwrap(), ENOUGH).data), Ok(&b"data.txt"[..]));
    let when = When::Clock { year: 2020, month: 7, day: 26, hour: 23, minute: 13, second: 58 };
    assert_eq!(link.when(), Some(when));
    let times = open(include_bytes!("times.bin")).unwrap();
    let item = times.items().next().unwrap();
    assert_eq!(
        (item.when(), item.permissions()),
        (Some(When::Seconds(1_307_872_413)), Some(0o644))
    );
}

#[test]
fn names_in_all_ways() {
    let archive = open(include_bytes!("old-names.bin")).unwrap();
    let names: Vec<_> = archive.items().map(|item| item.name()).collect();
    assert_eq!(
        names,
        [
            "表だよ/新しいフォルダ/新規テキスト ドキュメント.txt",
            "表だよ/漢字長いファイル名long-filename-in-漢字.txt",
            "表だよ/新しいフォルダ",
            "表だよ",
            "表だよ/ファイル",
            "abcdefghijklmnopqrsテスト.txt",
        ]
    );
    for data in [&include_bytes!("versions.bin")[..], include_bytes!("old-versions.bin")] {
        let archive = open(data).unwrap();
        let all: Vec<_> = archive
            .items()
            .map(|item| (item.name(), item.oddities().iter().collect::<Vec<_>>()))
            .collect();
        let old = || vec![Oddity::OldVersion];
        assert_eq!(
            all,
            [("versioned.txt;1", old()), ("versioned.txt;2", old()), ("versioned.txt", vec![])]
        );
    }
}

#[test]
fn what_is_not_read_is_told() {
    let archive = open(include_bytes!("encrypted.bin")).unwrap();
    assert_eq!(sizes(&archive), [Err(Error::Unsupported("encryption")); 2]);
    // With remarks behind the heads, as only old archives have them.
    let archive = open(include_bytes!("oldest.bin")).unwrap();
    assert_eq!(
        (archive.problem(), sizes(&archive)),
        (None, vec![Err(Error::Unsupported("the packing of RAR 1 and 2")), Ok(8)])
    );
    assert_eq!(open(b"Rar?").unwrap_err(), Error::NotRar);
    assert_eq!(Rar::open(&[], ENOUGH).unwrap_err(), Error::NotRar);
    // Behind a program that unpacks it; and too far behind.
    for (before, is_found) in [(5000, true), ((1 << 20) + 1, false)] {
        let data = [&b"Rar!".repeat(before / 4 + 1)[..before], BLAKE].concat();
        assert_eq!(open(&data).is_ok(), is_found);
    }
}

/// Each byte of some archives is harmed: whatever is unpacked then without a word has its own checksum.
#[test]
fn harm_is_found() {
    for (data, step) in [(BLAKE, 1), (SOLID, 1), (OLD_SOLID, 1), (OLD, 97), (ARM, 997)] {
        let whole = open(data).unwrap();
        let wanted: Vec<_> = (0..whole.blocks()).map(|at| whole.block(at, ENOUGH).data).collect();
        for at in (8..data.len()).step_by(step) {
            let mut harmed = data.to_vec();
            harmed[at] ^= 0x10;
            let Ok(archive) = open(&harmed) else { continue };
            for (item, same) in archive.items().zip(whole.items()) {
                // Heads have sums too.
                assert_eq!(
                    (item.name(), item.size(), item.when(), item.permissions()),
                    (same.name(), same.size(), same.when(), same.permissions()),
                    "{at}"
                );
                let Some(block) = item.block() else { continue };
                let own = archive.block(block, ENOUGH);
                if let Ok(own) = item.cut(&own.data) {
                    assert_eq!(Ok(own), same.cut(&wanted[block]), "{at}");
                }
            }
            // And what was cut off there is told.
            let short = open(&data[..at]);
            assert!(
                short.is_err()
                    || sizes(&short.unwrap()).iter().all(|own| match own {
                        Ok(_) | Err(Error::CutShort) => true,
                        Err(_) => false,
                    })
            );
        }
    }
}

#[test]
fn limits_hold() {
    for data in [SOLID, OLD, ARM] {
        let archive = open(data).unwrap();
        for max_work in [0, archive.spent() - 1] {
            let limits = Limits { max_work, ..ENOUGH };
            assert_eq!(Rar::open(&[data], limits).unwrap_err(), Error::WorkLimit);
        }
        assert!(Rar::open(&[data], Limits { max_work: archive.spent(), ..ENOUGH }).is_ok());
        let whole = archive.block(0, ENOUGH);
        for max_work in [0, whole.spent / 2, whole.spent - 1] {
            let limits = Limits { max_work, ..ENOUGH };
            assert_eq!(archive.block(0, limits).problem, Some(Error::WorkLimit));
        }
        let few = archive.block(0, Limits { max_output: 1000, ..ENOUGH });
        assert!(few.problem == Some(Error::Limit) && few.data.len() <= 1000);
        // The names are paid for, and each more the more there are.
        assert_eq!(archive.block(0, Limits { max_work: whole.spent, ..ENOUGH }).problem, None);
    }
}

#[test]
fn copies_are_paid() {
    // A unit for each byte that is copied, and three for each that is filtered.
    for (filters, least) in [(&[][..], 2 << 20), (&[1], 5 << 20), (&[1, 32, 3], 11 << 20)] {
        let data = made::long(filters);
        let block = open(&data).unwrap().block(0, ENOUGH);
        assert_eq!((block.problem, block.data.len()), (None, 1 + 512 * 4097));
        assert!(block.spent >= least, "{}", block.spent);
    }
}

/// Packed data that ends before the file does, of each of the three packings.
#[test]
fn data_that_ends_too_early_is_told() {
    let model = [0x80 | 0x20 | 5, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut codes = Writer::new([&[7, 271], &[0], &[], &[]], 6, true);
    codes.symbol(0, 7);
    let mut new = Writer::new([&[7, 262], &[0], &[], &[]], 6, false);
    new.symbol(0, 7);
    for data in [
        old_archive(&[old_file("a", false, 1 << 20, 0, &model)]),
        old_archive(&[old_file("a", false, 1 << 20, 0, &codes.bytes)]),
        made::archive(&[file("a", 1 << 7, 1 << 20, &block(&new.bytes, new.bits(), false, true))]),
    ] {
        let block = open(&data).unwrap().block(0, ENOUGH);
        assert_eq!(block.problem, Some(Error::Damaged("packed data ends too early")));
    }
}
