//! LZW: the PDF specification's example, a GIF tutorial's frame, round trips through an encoder
//! written here for every variant (with and without table resets), and hostile data.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: an encoder and its comparison, where a failure is a test failure"
)]

use paranoid_lzw::{Decoded, Error, Variant, decode};
use proptest::prelude::*;

/// An output limit no test input comes near.
const BIG: usize = 1 << 24;

/// An LZW encoder for `variant`, clearing the table when `reset` and it fills: the reference
/// for the round trips (codes widen when the decoder's next code reaches the threshold).
fn encode(data: &[u8], variant: Variant, reset: bool) -> Vec<u8> {
    use std::collections::BTreeMap;
    let literals = 1u16 << variant.literal_bits;
    let (clear, end) = (literals, literals + 1);
    let fresh = || -> BTreeMap<Vec<u8>, u16> {
        (0..literals).map(|b| (vec![u8::try_from(b).unwrap()], b)).collect()
    };
    let first_width = u32::from(variant.literal_bits) + 1;
    let early = u16::from(variant.early_change);
    let mut table = fresh();
    let mut next = literals + 2;
    let mut width = first_width;
    let (mut bits, mut nbits, mut out) = (0u64, 0u32, Vec::new());
    let mut emit = |code: u16, width: u32, out: &mut Vec<u8>| {
        if variant.msb_first {
            bits = (bits << width) | u64::from(code);
            nbits += width;
            while nbits >= 8 {
                nbits -= 8;
                out.push(u8::try_from((bits >> nbits) & 0xff).unwrap());
            }
        } else {
            bits |= u64::from(code) << nbits;
            nbits += width;
            while nbits >= 8 {
                out.push(u8::try_from(bits & 0xff).unwrap());
                bits >>= 8;
                nbits -= 8;
            }
        }
    };
    emit(clear, width, &mut out);
    let mut current: Vec<u8> = Vec::new();
    for &b in data {
        let mut candidate = current.clone();
        candidate.push(b);
        if table.contains_key(&candidate) {
            current = candidate;
            continue;
        }
        emit(table[&current], width, &mut out);
        if next < 4096 {
            table.insert(candidate, next);
            next += 1;
            // The encoder's table runs one entry ahead of the decoder's: it widens when the
            // decoder's next code (one less than ours) reaches the threshold.
            if u32::from(next - 1 + early) >= (1 << width) && width < 12 {
                width += 1;
            }
        }
        if reset && next >= 4094 {
            emit(clear, width, &mut out);
            table = fresh();
            next = literals + 2;
            width = first_width;
        }
        current = vec![b];
    }
    if !current.is_empty() {
        emit(table[&current], width, &mut out);
        // Reading this last code, the decoder catches up to our table and may widen for the end.
        if u32::from(next + early) >= (1 << width) && width < 12 {
            width += 1;
        }
    }
    emit(end, width, &mut out);
    emit(0, 7, &mut out);
    out
}

#[test]
fn pdf_decodes_the_specification_example() {
    // ISO 32000-2 §7.4.4.2, Example 2: 45 45 45 45 45 65 45 45 45 66 encodes to these bytes.
    let out =
        decode(&[0x80, 0x0b, 0x60, 0x50, 0x22, 0x0c, 0x0c, 0x85, 0x01], Variant::pdf(true), BIG);
    assert_eq!(out.data, [0x2d, 0x2d, 0x2d, 0x2d, 0x2d, 0x41, 0x2d, 0x2d, 0x2d, 0x42]);
    assert_eq!(out.problem, None);
}

#[test]
fn gif_decodes_a_tutorials_frame() {
    // The 10 × 10 sample of "What's in a GIF" (Matthew Flickinger): minimum code size 2.
    let data = [
        0x8C, 0x2D, 0x99, 0x87, 0x2A, 0x1C, 0xDC, 0x33, 0xA0, 0x02, 0x75, 0xEC, 0x95, 0xFA, 0xA8,
        0xDE, 0x60, 0x8C, 0x04, 0x91, 0x4C, 0x01,
    ];
    let rows: [[u8; 10]; 10] = [
        [1, 1, 1, 1, 1, 2, 2, 2, 2, 2],
        [1, 1, 1, 1, 1, 2, 2, 2, 2, 2],
        [1, 1, 1, 1, 1, 2, 2, 2, 2, 2],
        [1, 1, 1, 0, 0, 0, 0, 2, 2, 2],
        [1, 1, 1, 0, 0, 0, 0, 2, 2, 2],
        [2, 2, 2, 0, 0, 0, 0, 1, 1, 1],
        [2, 2, 2, 0, 0, 0, 0, 1, 1, 1],
        [2, 2, 2, 2, 2, 1, 1, 1, 1, 1],
        [2, 2, 2, 2, 2, 1, 1, 1, 1, 1],
        [2, 2, 2, 2, 2, 1, 1, 1, 1, 1],
    ];
    let out = decode(&data, Variant::gif(2).unwrap(), BIG);
    assert_eq!(out.data, rows.concat());
    assert_eq!(out.problem, None);
}

#[test]
fn gif_code_sizes_outside_two_to_eight_are_refused() {
    assert!(Variant::gif(1).is_none());
    assert!(Variant::gif(9).is_none());
    assert!(Variant::gif(2).is_some() && Variant::gif(8).is_some());
}

/// Every variant: PDF and TIFF with and without early change, GIF at every code size.
fn variants() -> impl Strategy<Value = Variant> {
    prop_oneof![
        any::<bool>().prop_map(Variant::pdf),
        (2u8..=8).prop_map(|n| Variant::gif(n).unwrap()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn round_trips(variant in variants(), raw in proptest::collection::vec(any::<u8>(), 0..20_000), reset in any::<bool>()) {
        let mask = u8::try_from((1u16 << variant.literal_bits) - 1).unwrap();
        let data: Vec<u8> = raw.iter().map(|b| b & mask).collect();
        let out = decode(&encode(&data, variant, reset), variant, BIG);
        prop_assert_eq!(out, Decoded { data, problem: None });
    }

    #[test]
    fn any_input_ends_cleanly_within_the_limit(variant in variants(), input in proptest::collection::vec(any::<u8>(), 0..4096), limit in 0usize..10_000) {
        let out = decode(&input, variant, limit);
        prop_assert!(out.data.len() <= limit);
    }
}

#[test]
fn the_limit_stops_output_exactly_there() {
    let data = vec![7u8; 5000];
    let out = decode(&encode(&data, Variant::pdf(true), false), Variant::pdf(true), 1234);
    assert_eq!(out.data.len(), 1234);
    assert_eq!(out.problem, Some(Error::OutputLimit { limit: 1234 }));
}

#[test]
fn a_code_past_the_table_is_refused_with_what_came_before() {
    // MSB first, 9 bits: clear (256), 'A' (65), then 300, beyond the next code (258).
    let codes = [256u16, 65, 300];
    let mut bits = 0u64;
    for c in codes {
        bits = (bits << 9) | u64::from(c);
    }
    let bits = bits << (32 - 27);
    let input = u32::try_from(bits).unwrap().to_be_bytes();
    let out = decode(&input, Variant::pdf(true), BIG);
    assert_eq!(out.data, b"A");
    assert_eq!(out.problem, Some(Error::BadCode { at: 18 }));
}

#[test]
fn data_without_an_end_keeps_what_decoded() {
    let mut stream = encode(b"hello hello hello", Variant::pdf(true), false);
    stream.truncate(stream.len() - 3);
    let out = decode(&stream, Variant::pdf(true), BIG);
    assert!(b"hello hello hello".starts_with(&out.data), "{:?}", out.data);
    assert_eq!(out.problem, Some(Error::MissingEnd));
}

#[test]
fn bit_order_matters() {
    // The same codes packed the other way round decode to something else (or nothing).
    let data = b"abracadabra abracadabra";
    let msb = encode(data, Variant::pdf(false), false);
    let lsb = encode(data, Variant { msb_first: false, ..Variant::pdf(false) }, false);
    assert_ne!(msb, lsb);
    assert_eq!(decode(&lsb, Variant { msb_first: false, ..Variant::pdf(false) }, BIG).data, data);
    assert_ne!(decode(&lsb, Variant::pdf(false), BIG).data, data);
}

#[test]
fn a_full_table_keeps_twelve_bits_until_cleared() {
    // Varied data fills the table without a reset; the decoder must keep reading 12-bit codes.
    let data: Vec<u8> =
        (0..60_000u32).map(|i| u8::try_from((i * 7919 / 13) % 251).unwrap()).collect();
    for variant in [Variant::pdf(true), Variant::pdf(false), Variant::gif(8).unwrap()] {
        let out = decode(&encode(&data, variant, false), variant, BIG);
        assert_eq!(out.data, data, "{variant:?}");
        assert_eq!(out.problem, None);
    }
}

#[test]
fn early_change_decides_when_codes_widen() {
    // Long enough for codes to widen several times: with early change the widths change one
    // code sooner, so decoding with the wrong setting goes astray. The encoder's variant is
    // spelled out here, not taken from `Variant::pdf`, so the constructor itself is tested.
    let data: Vec<u8> = (0..20_000u32).map(|i| u8::try_from((i * 31 / 7) % 256).unwrap()).collect();
    let early =
        encode(&data, Variant { msb_first: true, literal_bits: 8, early_change: true }, false);
    let late =
        encode(&data, Variant { msb_first: true, literal_bits: 8, early_change: false }, false);
    assert_eq!(decode(&early, Variant::pdf(true), BIG).data, data);
    assert_eq!(decode(&late, Variant::pdf(false), BIG).data, data);
    assert_ne!(decode(&early, Variant::pdf(false), BIG).data, data);
    assert_ne!(decode(&late, Variant::pdf(true), BIG).data, data);
}

#[test]
fn every_error_has_a_message() {
    let errors = [
        Error::MissingEnd,
        Error::BadCode { at: 77 },
        Error::OutputLimit { limit: 5 },
        Error::AllocationFailed,
    ];
    let messages: std::collections::BTreeSet<String> =
        errors.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), errors.len(), "each error says something different");
    assert!(Error::BadCode { at: 77 }.to_string().contains("77"));
    assert!(Error::OutputLimit { limit: 5 }.to_string().contains('5'));
}
