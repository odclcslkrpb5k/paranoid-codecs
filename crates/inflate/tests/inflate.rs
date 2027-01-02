//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/ef1998bbcdab5b9c58c600640dc524f044f2bb8c/crates/flate/tests/inflate.rs>
//! (MIT, the same owner); the crate renamed (docs/provenance.md).
//!
//! Inflate and zlib: hand-made edge cases, and a differential property test against `miniz_oxide`
//! (test-only) over random data at every compression level.

use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
use paranoid_inflate::{
    BLOCK_WORK, DYNAMIC_BLOCK_WORK, Error, Options, Raw, adler32, crc32, inflate, inflate_metered,
    inflate_used, inflate64_used, zlib, zlib_metered, zlib_parts, zlib_with,
};
use proptest::prelude::*;

// An output limit (16 MiB) no test input comes near: the tests here are not about limits.
const BIG: usize = 1 << 24;

#[test]
fn a_stored_block_round_trips() {
    // BFINAL=1, BTYPE=00, then LEN=5, NLEN=!5, then the bytes.
    let stream = [0x01, 0x05, 0x00, 0xfa, 0xff, b'h', b'e', b'l', b'l', b'o'];
    let out = inflate(&stream, BIG);
    assert_eq!(out.problem, None);
    assert_eq!(out.data, b"hello");
}

#[test]
fn a_stored_block_with_a_bad_complement_is_refused() {
    let stream = [0x01, 0x05, 0x00, 0xfa, 0xfe, b'h', b'e', b'l', b'l', b'o'];
    assert_eq!(inflate(&stream, BIG).problem, Some(Error::StoredLengthMismatch));
}

#[test]
fn block_type_three_is_refused() {
    assert_eq!(inflate(&[0x07], BIG).problem, Some(Error::BadBlockType));
}

#[test]
fn empty_input_is_truncated() {
    let out = inflate(&[], BIG);
    assert_eq!(out.problem, Some(Error::Truncated));
    assert_eq!(out.data, b"");
}

#[test]
fn a_truncated_stream_keeps_what_decoded() {
    let text = b"The quick brown fox jumps over the lazy dog. ".repeat(200);
    let packed = compress_to_vec(&text, 6);
    let cut = &packed[..packed.len() / 2];
    let out = inflate(cut, BIG);
    assert_eq!(out.problem, Some(Error::Truncated));
    assert!(!out.data.is_empty(), "nothing kept from the first half");
    assert_eq!(&text[..out.data.len()], &out.data[..], "what was kept is a prefix");
}

#[test]
fn the_limit_stops_output_exactly_there() {
    let text = vec![b'a'; 100_000];
    let packed = compress_to_vec(&text, 9);
    let out = inflate(&packed, 1000);
    assert_eq!(out.problem, Some(Error::OutputLimit { limit: 1000 }));
    assert_eq!(out.data.len(), 1000);
    assert!(out.data.iter().all(|&b| b == b'a'));
}

#[test]
fn a_bomb_is_stopped_at_the_limit_without_allocating_its_size() {
    // 16 MiB of zeros in about 16 KiB of deflate.
    let zeros = vec![0u8; 1 << 24];
    let packed = compress_to_vec(&zeros, 9);
    assert!(packed.len() < 1 << 16);
    let out = inflate(&packed, 4096);
    assert_eq!(out.problem, Some(Error::OutputLimit { limit: 4096 }));
    assert!(out.data.capacity() <= 4096, "reserved {} bytes", out.data.capacity());
}

#[test]
fn a_reference_before_the_start_is_refused() {
    // Fixed Huffman block: length symbol 257 (3 bytes) at distance 1 with no output yet.
    // BFINAL=1, BTYPE=01: bits 1,1,0. Symbol 257 = 0000001 (7 bits). Distance code 0 = 00000.
    let mut bits: Vec<u8> = vec![1, 1, 0];
    bits.extend([0, 0, 0, 0, 0, 0, 1]);
    bits.extend([0, 0, 0, 0, 0]);
    let out = inflate(&pack_bits(&bits), BIG);
    assert_eq!(out.problem, Some(Error::DistanceTooFar { distance: 1, available: 0 }));
    // With input after it, the fast loop meets the reference first (it runs only with a whole
    // refill of input left): it must leave it to the checked step, which refuses it.
    let mut padded = pack_bits(&bits);
    padded.extend([0u8; 16]);
    let out = inflate(&padded, BIG);
    assert_eq!(out.problem, Some(Error::DistanceTooFar { distance: 1, available: 0 }));
}

/// Packs bits given in the order they are read (LSB-first per byte).
fn pack_bits(bits: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, &b) in bits.iter().enumerate() {
        if let Some(byte) = out.get_mut(i / 8) {
            *byte |= b << (i % 8);
        }
    }
    out
}

#[test]
fn zlib_checks_the_header_and_the_checksum() {
    let text = b"Mainsheet trims the sail.".repeat(50);
    let packed = compress_to_vec_zlib(&text, 6);
    let out = zlib(&packed, BIG);
    assert_eq!(out.problem, None);
    assert_eq!(out.data, text);

    let mut wrong = packed.clone();
    let n = wrong.len();
    wrong[n - 1] ^= 1;
    let out = zlib(&wrong, BIG);
    assert_eq!(out.data, text, "a checksum mismatch keeps the data");
    assert!(matches!(out.problem, Some(Error::ChecksumMismatch { .. })));

    let mut no_trailer = packed.clone();
    no_trailer.truncate(n - 4);
    assert_eq!(zlib(&no_trailer, BIG).problem, Some(Error::Truncated));
}

#[test]
fn zlib_with_a_preset_dictionary_is_refused() {
    // CMF=0x78, FLG with FDICT set and a valid check: 0x78 0xBB (0x78BB % 31 == 0).
    assert_eq!((0x78u32 * 256 + 0xbb) % 31, 0);
    assert_eq!(zlib(&[0x78, 0xbb, 0, 0, 0, 0], BIG).problem, Some(Error::PresetDictionary));
}

#[test]
fn raw_deflate_without_a_zlib_header_is_accepted() {
    let text = b"no header here".repeat(20);
    let raw = compress_to_vec(&text, 6);
    let out = zlib(&raw, BIG);
    assert_eq!(out.data, text);
    assert_eq!(out.problem, None);
}

#[test]
fn raw_deflate_is_refused_with_nothing_decoded_where_the_caller_says_so() {
    let text = b"no header here".repeat(20);
    let strict =
        Options { limit: BIG, max_work: u64::MAX, reserve: 0, verify: true, accept_raw: false };
    let mut work = 0;
    let raw = zlib_with(&compress_to_vec(&text, 6), strict, &mut work);
    assert_eq!((raw.data.len(), raw.problem, work), (0, Some(Error::BadZlibHeader), 0));
    let wrapped = zlib_with(&compress_to_vec_zlib(&text, 6), strict, &mut work);
    assert_eq!((wrapped.data, wrapped.problem), (text, None));
}

#[test]
fn garbage_is_refused_without_panicking() {
    let out = zlib(&[0x12, 0x34, 0x56, 0x78, 0x9a], BIG);
    assert_eq!(out.problem, Some(Error::BadZlibHeader));
}

#[test]
fn adler32_matches_known_values() {
    assert_eq!(adler32(b""), 1);
    assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    assert_eq!(adler32(&vec![0xff; 100_000]), miniz_oxide_adler(&vec![0xff; 100_000]));
}

fn miniz_oxide_adler(data: &[u8]) -> u32 {
    let packed = compress_to_vec_zlib(data, 1);
    packed.last_chunk::<4>().map_or(0, |b| u32::from_be_bytes(*b))
}

fn data() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..4096),
        // Compressible: few distinct bytes, so long matches and every length code appear.
        proptest::collection::vec(0u8..4, 0..20_000),
        // Runs, for long overlapping back-references.
        (any::<u8>(), 0usize..70_000).prop_map(|(b, n)| vec![b; n]),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Whatever miniz_oxide compresses, at any level, inflates back exactly.
    #[test]
    fn inflates_what_miniz_oxide_deflates(data in data(), level in 0u8..=10) {
        let raw = compress_to_vec(&data, level);
        let out = inflate(&raw, BIG);
        prop_assert_eq!(out.problem, None);
        prop_assert_eq!(&out.data, &data);
        let wrapped = compress_to_vec_zlib(&data, level);
        let out = zlib(&wrapped, BIG);
        prop_assert_eq!(out.problem, None);
        prop_assert_eq!(out.data, data);
    }

    /// A stream cut into parts (at any points: empty parts, single bytes, cuts inside stored
    /// blocks, the header and the checksum) inflates exactly as the whole does, with the same
    /// problem, also when it is cut short, its checksum is wrong, or the limit stops it.
    #[test]
    fn a_stream_in_parts_inflates_as_the_whole(
        data in data(),
        level in 0u8..=10,
        cuts in proptest::collection::vec(any::<prop::sample::Index>(), 0..12),
        keep in any::<prop::sample::Index>(),
        damage in any::<bool>(),
        limit in prop_oneof![Just(BIG), 0usize..30_000],
    ) {
        let mut whole = compress_to_vec_zlib(&data, level);
        // Cut short anywhere, or whole; with the checksum damaged, or not.
        let kept = keep.index(whole.len() + 1);
        if damage && let Some(last) = whole.last_mut() {
            *last ^= 1;
        }
        whole.truncate(kept);
        let mut points: Vec<usize> = cuts.iter().map(|c| c.index(whole.len() + 1)).collect();
        points.sort_unstable();
        let mut parts = Vec::new();
        let mut from = 0;
        for &to in &points {
            parts.push(&whole[from..to]);
            from = to;
        }
        parts.push(&whole[from..]);
        for verify in [true, false] {
            let options = Options { limit, max_work: u64::MAX, reserve: 0, verify, accept_raw: true };
            let joined = zlib_with(&whole, options, &mut 0);
            let split = zlib_parts(&parts, options, &mut 0);
            prop_assert_eq!(&split.data, &joined.data);
            prop_assert_eq!(split.problem, joined.problem);
        }
    }

    /// Arbitrary bytes never panic, never exceed the limit, and a clean result agrees with
    /// miniz_oxide's.
    #[test]
    fn arbitrary_input_is_safe(input in proptest::collection::vec(any::<u8>(), 0..512), limit in 0usize..10_000) {
        let out = inflate(&input, limit);
        prop_assert!(out.data.len() <= limit);
        if out.problem.is_none() {
            let theirs = miniz_oxide::inflate::decompress_to_vec(&input);
            if let Ok(theirs) = theirs {
                prop_assert_eq!(out.data, theirs);
            }
        }
    }
}

/// Replays the committed fuzz seeds (fuzz/seeds/inflate) as the fuzz target does.
#[test]
fn every_fuzz_seed_agrees_with_miniz_oxide() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/inflate");
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        #[expect(clippy::disallowed_methods, reason = "a test reads its committed seeds")]
        let data = std::fs::read(&path).unwrap();
        let ours = inflate(&data, BIG);
        let theirs = miniz_oxide::inflate::decompress_to_vec(&data).unwrap();
        assert_eq!(ours.problem, None, "{}", path.display());
        assert_eq!(ours.data, theirs, "{}", path.display());
        count += 1;
    }
    assert!(count >= 3, "only {count} seeds in {}", dir.display());
}

// --- edges found by mutation testing -------------------------------------------------------

#[test]
fn literals_stop_at_the_limit_too() {
    // Incompressible data is all literals, so the cap must hold for literals, not only for copies.
    let mut x = 7u32;
    let data: Vec<u8> = (0..20_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            // Sixteen symbols: Huffman-coded literals with few matches (random bytes would be
            // stored, and stored blocks have their own limit check).
            x.to_le_bytes()[0] >> 4
        })
        .collect();
    let packed = compress_to_vec(&data, 1);
    assert!(packed.len() < data.len(), "compressed, not stored");
    let out = inflate(&packed, 777);
    assert_eq!(out.problem, Some(Error::OutputLimit { limit: 777 }));
    assert_eq!(out.data, &data[..777]);
}

#[test]
fn stored_blocks_respect_the_limit_and_report_truncation() {
    let stream = [0x01, 0x05, 0x00, 0xfa, 0xff, b'h', b'e', b'l', b'l', b'o'];
    let out = inflate(&stream, 3);
    assert_eq!(out.problem, Some(Error::OutputLimit { limit: 3 }));
    assert_eq!(out.data, b"hel");
    let out = inflate(&stream[..8], BIG);
    assert_eq!(out.problem, Some(Error::Truncated));
    assert_eq!(out.data, b"hel");
}

#[test]
fn an_unused_code_is_a_bad_symbol_not_truncation() {
    // Fixed block: length symbol 257, then distance code 30, which the fixed code never assigns,
    // followed by enough input that the lookahead is complete.
    let mut bits: Vec<u8> = vec![1, 1, 0];
    bits.extend([0, 0, 0, 0, 0, 0, 1]);
    bits.extend([1, 1, 1, 1, 0]);
    bits.extend([0; 32]);
    assert_eq!(inflate(&pack_bits(&bits), BIG).problem, Some(Error::BadSymbol));
}

#[test]
fn dynamic_headers_with_too_many_codes_are_refused() {
    // BFINAL=1, BTYPE=10, then HLIT, HDIST, HCLEN (5, 5, 4 bits, LSB first).
    let header = |hlit: u8, hdist: u8| {
        let mut bits: Vec<u8> = vec![1, 0, 1];
        bits.extend((0..5).map(|i| (hlit >> i) & 1));
        bits.extend((0..5).map(|i| (hdist >> i) & 1));
        bits.extend([0; 4]);
        bits.extend([0; 64]);
        pack_bits(&bits)
    };
    assert_eq!(
        inflate(&header(30, 0), BIG).problem,
        Some(Error::BadCodeLengths),
        "287 literal codes"
    );
    assert_eq!(
        inflate(&header(0, 30), BIG).problem,
        Some(Error::BadCodeLengths),
        "31 distance codes"
    );
    assert_ne!(
        inflate(&header(29, 29), BIG).problem,
        Some(Error::BadCodeLengths),
        "286 and 30 are allowed"
    );
}

#[test]
fn zlib_headers_need_every_check_to_pass() {
    let body = compress_to_vec(b"payload payload payload", 6);
    let with = |cmf: u8, flg: u8| {
        let mut v = vec![cmf, flg];
        v.extend_from_slice(&body);
        v
    };
    // A valid header: method 8, window 7, check bits right.
    assert_eq!(
        zlib(&with(0x78, 0x9c), BIG).problem,
        Some(Error::Truncated),
        "no checksum, but zlib"
    );
    // Method 8 but the check bits wrong: not a zlib header, so the raw attempt fails.
    assert_eq!(zlib(&with(0x78, 0x9d), BIG).problem, Some(Error::BadZlibHeader));
    // Check bits right but window 8 (CINFO > 7): not zlib.
    let cmf = 0x88u8;
    let flg = (0..=255u8)
        .find(|f| (u16::from(cmf) * 256 + u16::from(*f)) % 31 == 0 && f & 0x20 == 0)
        .unwrap();
    assert_eq!(zlib(&with(cmf, flg), BIG).problem, Some(Error::BadZlibHeader));
}

#[test]
fn every_error_has_a_message() {
    let errors = [
        Error::Truncated,
        Error::BadBlockType,
        Error::StoredLengthMismatch,
        Error::BadCodeLengths,
        Error::BadSymbol,
        Error::DistanceTooFar { distance: 9, available: 2 },
        Error::OutputLimit { limit: 5 },
        Error::AllocationFailed,
        Error::BadZlibHeader,
        Error::PresetDictionary,
        Error::ChecksumMismatch { expected: 1, computed: 2 },
        Error::WorkLimit,
    ];
    let messages: std::collections::BTreeSet<String> =
        errors.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), errors.len(), "each error says something different");
    assert!(messages.iter().all(|m| !m.is_empty()));
    assert!(Error::DistanceTooFar { distance: 9, available: 2 }.to_string().contains('9'));
}

/// `blocks` empty dynamic-Huffman blocks (literal 0 and end-of-block with 1-bit codes, one
/// distance code), then an empty final fixed block: raw deflate, packed least significant bit
/// first.
fn empty_dynamic_blocks(blocks: usize) -> Vec<u8> {
    // The order code-length code lengths are sent in (RFC 1951 §3.2.7).
    const ORDER: [usize; 18] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1];
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |value: u32, count: u32| {
        for i in 0..count {
            bits.push((value >> i) & 1 == 1);
        }
    };
    for _ in 0..blocks {
        put(0, 1); // not final
        put(2, 2); // dynamic
        put(0, 5); // 257 literal/length codes
        put(0, 5); // 1 distance code
        put(14, 4); // 18 code-length code lengths
        for symbol in ORDER {
            // Code-length symbols 1 and 18 get 1-bit codes: 1 is "0", 18 is "1".
            put(u32::from(symbol == 1 || symbol == 18), 3);
        }
        put(0, 1); // literal 0: length 1
        put(1, 1); // 18: 138 zeros
        put(127, 7);
        put(1, 1); // 18: 117 zeros
        put(106, 7);
        put(0, 1); // end of block: length 1
        put(0, 1); // the distance code: length 1
        put(1, 1); // end of block
    }
    put(1, 1); // final
    put(1, 2); // fixed
    put(0, 7); // end of block
    bits.chunks(8)
        .map(|byte| byte.iter().rev().fold(0u8, |b, &bit| (b << 1) | u8::from(bit)))
        .collect()
}

#[test]
fn every_block_is_charged_before_it_is_read() {
    let stream = empty_dynamic_blocks(1000);
    let plain = inflate(&stream, BIG);
    assert_eq!(plain, paranoid_inflate::Decoded { data: Vec::new(), problem: None });
    let mut work = 0;
    assert_eq!(inflate_metered(&stream, BIG, u64::MAX, &mut work), plain);
    assert_eq!(work, 1000 * DYNAMIC_BLOCK_WORK + BLOCK_WORK);
    // One unit short: the last block is refused, and what was charged is reported.
    let mut work = 0;
    let short =
        inflate_metered(&stream, BIG, 1000 * DYNAMIC_BLOCK_WORK + BLOCK_WORK - 1, &mut work);
    assert_eq!(short.problem, Some(Error::WorkLimit));
    assert_eq!(work, 1000 * DYNAMIC_BLOCK_WORK + BLOCK_WORK);
    // Stopped part way, output kept: a stream of data then a flood.
    let data: Vec<u8> = (0..5000u32).map(|i| u8::try_from(i * 7 % 251).unwrap()).collect();
    let mut both = compress_to_vec_zlib(&data, 6);
    let decoded = zlib(&both, BIG);
    assert_eq!(decoded.data, data);
    let mut work = 0;
    assert_eq!(zlib_metered(&both, BIG, u64::MAX, &mut work), decoded);
    assert!(work >= BLOCK_WORK, "{work}");
    both.truncate(2);
    both.extend(empty_dynamic_blocks(10));
    let mut work = 0;
    let stopped = zlib_metered(&both, BIG, 5 * DYNAMIC_BLOCK_WORK, &mut work);
    assert_eq!(stopped.problem, Some(Error::WorkLimit));
    assert_eq!(work, 6 * DYNAMIC_BLOCK_WORK);
}

#[test]
fn literals_stop_at_the_limit_whatever_capacity_the_output_has() {
    // Random bytes of 64 values are mostly literals. At a limit of 5000 the output's capacity grows past
    // it (a Vec doubles to 8192): the limit, not the capacity, must stop the literals.
    let mut state = 0x1234_5678u32;
    let data: Vec<u8> = (0..20_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            // 64 symbols: Huffman-coded literals (fully random bytes would be stored blocks).
            state.to_le_bytes()[0] & 63
        })
        .collect();
    let packed = compress_to_vec_zlib(&data, 6);
    assert_eq!(packed[2] & 0b110, 0b100, "the first block is dynamic, its bytes literals");
    for limit in [5000, 4097, 1] {
        let out = zlib(&packed, limit);
        assert_eq!(out.data, data[..limit], "limit {limit}");
        assert_eq!(out.problem, Some(Error::OutputLimit { limit }), "limit {limit}");
    }
}

/// Adler-32 a byte at a time, as RFC 1950 writes it: the reference for the lane-parallel one.
fn adler32_plain(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

proptest! {
    #[test]
    fn adler32_equals_the_byte_at_a_time_sum(
        data in proptest::collection::vec(any::<u8>(), 0..20_000),
        fill in any::<bool>(),
    ) {
        // Random bytes, or all 0xFF (the largest sums: the overflow case).
        let data = if fill { vec![0xFF; data.len()] } else { data };
        prop_assert_eq!(adler32(&data), adler32_plain(&data));
    }
}

#[test]
fn adler32_holds_across_many_blocks() {
    for len in [0, 15, 16, 17, 5535, 5536, 5537, 5552, 11_072, 100_003, 1 << 20] {
        let data: Vec<u8> = (0..len).map(|i: usize| u8::try_from(i * 7 % 251).unwrap()).collect();
        assert_eq!(adler32(&data), adler32_plain(&data), "length {len}");
        let full = vec![0xFF; len];
        assert_eq!(adler32(&full), adler32_plain(&full), "0xFF, length {len}");
    }
}

#[test]
fn options_reserve_and_skip_the_checksum_when_asked() {
    use paranoid_inflate::{Options, zlib_with};
    let data: Vec<u8> = (0..10_000u32).map(|i| u8::try_from(i % 97).unwrap()).collect();
    let mut packed = compress_to_vec_zlib(&data, 6);
    let last = packed.len() - 1;
    packed[last] ^= 1;
    let verified =
        Options { limit: BIG, max_work: u64::MAX, reserve: 0, verify: true, accept_raw: true };
    let out = zlib_with(&packed, verified, &mut 0);
    assert!(matches!(out.problem, Some(Error::ChecksumMismatch { .. })));
    // Unverified: the same data, and no problem; the reservation changes nothing but capacity.
    let unverified = Options { reserve: data.len(), verify: false, ..verified };
    let out = zlib_with(&packed, unverified, &mut 0);
    assert_eq!((out.data.as_slice(), out.problem), (data.as_slice(), None));
    assert!(out.data.capacity() >= data.len());
    // A reservation past the limit reserves only the limit.
    let capped = Options { limit: 100, reserve: usize::MAX, ..unverified };
    let out = zlib_with(&packed, capped, &mut 0);
    assert_eq!(out.data, data[..100]);
}

#[test]
fn every_truncation_gives_a_prefix_of_the_output_and_says_so() {
    // Text-like data (literals, back-references with extra bits, dynamic blocks), cut at every
    // byte: what decodes must be the start of the true output, never bytes made up from the
    // padding past the end, and the cut must be reported.
    let data: Vec<u8> = (0..30_000u32)
        .map(|i| {
            b"the quick brown fox jumps over the lazy dog 0123456789"
                [usize::try_from(i * i % 53).unwrap()]
        })
        .collect();
    let packed = compress_to_vec(&data, 6);
    let full = inflate(&packed, BIG);
    assert_eq!((full.data.as_slice(), full.problem), (data.as_slice(), None));
    for cut in 0..packed.len() - 1 {
        let out = inflate(&packed[..cut], BIG);
        assert!(data.starts_with(&out.data), "cut at {cut}: output that is not the data's start");
        assert!(out.problem.is_some(), "cut at {cut}: no problem reported");
    }
}

proptest! {
    /// What a stream used is all of it, and nothing of what lies behind it, whatever is reserved.
    #[test]
    fn the_bytes_a_stream_used_are_its_own(
        data in data(), level in 0u8..=9, junk in proptest::collection::vec(any::<u8>(), 0..40), reserve in 0usize..5000,
    ) {
        let stream = compress_to_vec(&data, level);
        let mut input = stream.clone();
        input.extend_from_slice(&junk);
        let how = Raw { limit: BIG, reserve, max_work: u64::MAX };
        let (own, used) = inflate_used(&input, how, &mut 0);
        prop_assert_eq!((own.problem, own.data), (None, data));
        prop_assert_eq!(used, stream.len());
        // Cut off, it used no more than there is.
        let cut = &stream[..stream.len() / 2];
        let (own, used) = inflate_used(cut, how, &mut 0);
        prop_assert!(own.problem.is_some() && used <= cut.len());
    }

    /// Bit by bit, as the standard describes it, and wherever the bytes are cut.
    #[test]
    fn crc32_is_the_remainder(data in data(), at in 0usize..5000) {
        let mut plain = u32::MAX;
        for byte in &data {
            plain ^= u32::from(*byte);
            for _ in 0..8 {
                plain = plain >> 1 ^ if plain & 1 == 1 { 0xEDB8_8320 } else { 0 };
            }
        }
        let (one, two) = data.split_at(at.min(data.len()));
        prop_assert_eq!(crc32(&[one, two]), !plain);
    }
}

#[test]
fn crc32_matches_the_known_value() {
    assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
    assert_eq!(crc32(&[]), 0);
}

#[test]
#[expect(clippy::as_conversions, reason = "single bits and bytes")]
fn far_and_long_copies_of_deflate64() {
    // 65,535 bytes as they are (the two ends of the longest distances are of other bytes), then one copy of fixed codes, then the end.
    let begin: Vec<u8> =
        (0..65_535u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let stream = |is_last: u8, length: u32, code: u32, extra: u32| {
        let mut bits = vec![1, 1, 0];
        // Symbol 285, highest bit first; 16 more bits, lowest first; then the distance in the same way.
        bits.extend((0..8).rev().map(|i| (0b1100_0101u32 >> i & 1) as u8));
        bits.extend((0..16).map(|i| (length >> i & 1) as u8));
        bits.extend((0..5).rev().map(|i| (code >> i & 1) as u8));
        bits.extend((0..14).map(|i| (extra >> i & 1) as u8));
        bits.extend([0; 7]);
        [&[is_last, 0xFF, 0xFF, 0, 0][..], &begin, &pack_bits(&bits)].concat()
    };
    let how = Raw { limit: BIG, reserve: 0, max_work: u64::MAX };
    for (length, code, extra, distance) in [
        (0u32, 30, 0, 32_769usize),
        (65_535, 30, 16_383, 49_152),
        (70, 31, 0, 49_153),
        (40_000, 31, 16_382, 65_535),
    ] {
        let input = stream(0, length, code, extra);
        let (out, used) = inflate64_used(&input, how, &mut 0);
        assert_eq!((out.problem, used), (None, input.len()), "{distance}");
        let mut wanted = begin.clone();
        for _ in 0..length + 3 {
            wanted.push(wanted[wanted.len() - distance]);
        }
        assert!(out.data == wanted, "{distance}");
        // Deflate itself has no such codes.
        assert_ne!(inflate_used(&input, how, &mut 0).0.data.len(), wanted.len());
    }
    // One further back than there is.
    let (out, _) = inflate64_used(&stream(0, 0, 31, 16_383), how, &mut 0);
    let wanted = Error::DistanceTooFar { distance: 65_536, available: 65_535 };
    assert_eq!((out.problem, out.data.len()), (Some(wanted), 65_535));
}
