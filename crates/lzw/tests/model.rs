//! The decoder against a model of it too simple to be wrong in the same way: a table of whole
//! strings, bits read one at a time. Codes are chosen from those the table has, so that long
//! strings, codes being defined and full tables come up, and some that it has not.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: a model and its comparison, where a failure is a test failure"
)]

use paranoid_lzw::{Decoded, Error, Variant, decode};
use proptest::prelude::*;

/// The state both the model and the maker of its input step through.
struct Table {
    strings: Vec<Vec<u8>>,
    previous: Option<Vec<u8>>,
    width: usize,
    variant: Variant,
}

impl Table {
    fn new(variant: Variant) -> Self {
        let mut this = Self { strings: Vec::new(), previous: None, width: 0, variant };
        this.clear();
        this
    }

    fn clear_code(&self) -> usize {
        1 << self.variant.literal_bits
    }

    fn clear(&mut self) {
        // The clear and end codes have no string.
        self.strings = (0..self.clear_code()).map(|b| vec![u8::try_from(b).unwrap()]).collect();
        self.strings.extend([Vec::new(), Vec::new()]);
        self.previous = None;
        self.width = usize::from(self.variant.literal_bits) + 1;
    }

    /// The string of `code`, once it has defined the next one; `None` if there is no such code.
    fn string(&mut self, code: usize) -> Option<Vec<u8>> {
        let known = self.strings.get(code).cloned();
        let string = match (known, &self.previous) {
            (Some(string), _) => string,
            (None, Some(previous)) if code == self.strings.len() => {
                [previous.as_slice(), &previous[..1]].concat()
            }
            _ => return None,
        };
        if let Some(previous) = &self.previous {
            if self.strings.len() < 4096 {
                self.strings.push([previous.as_slice(), &string[..1]].concat());
            }
            let next = self.strings.len() + usize::from(self.variant.early_change);
            if next >= 1 << self.width && self.width < 12 {
                self.width += 1;
            }
        }
        self.previous = Some(string.clone());
        Some(string)
    }
}

fn model(input: &[u8], variant: Variant, limit: usize) -> Decoded {
    let bit = |i: usize| {
        let byte = usize::from(input[i / 8]);
        if variant.msb_first { byte >> (7 - i % 8) & 1 } else { byte >> (i % 8) & 1 }
    };
    let mut table = Table::new(variant);
    let (mut at, mut data) = (0, Vec::new());
    let problem = loop {
        let bits = at..at + table.width;
        if bits.end > input.len() * 8 {
            break Some(Error::MissingEnd);
        }
        let code = if variant.msb_first {
            bits.fold(0, |code, i| code << 1 | bit(i))
        } else {
            bits.rev().fold(0, |code, i| code << 1 | bit(i))
        };
        let begun = at;
        at += table.width;
        if code == table.clear_code() {
            table.clear();
        } else if code == table.clear_code() + 1 {
            break None;
        } else if let Some(string) = table.string(code) {
            let fits = string.len().min(limit - data.len());
            data.extend_from_slice(&string[..fits]);
            if fits < string.len() {
                break Some(Error::OutputLimit { limit });
            }
        } else {
            break Some(Error::BadCode { at: begun });
        }
    };
    Decoded { data, problem }
}

/// Codes packed as `variant` has them, one for each of `picks`: mostly one of the table's own,
/// mostly a late one, whose string is long.
fn input(variant: Variant, picks: &[(u8, u16)]) -> Vec<u8> {
    let mut table = Table::new(variant);
    let mut bits = Vec::new();
    for &(how, pick) in picks {
        let (pick, len, clear) = (usize::from(pick), table.strings.len(), table.clear_code());
        let code = match how {
            0 => pick,
            1 => clear,
            2 if pick % 16 == 0 => clear + 1,
            3..=30 => pick % clear,
            31..=90 => len,
            91..=170 => len - 1 - pick % 8.min(len),
            _ => pick % len,
        } % (1 << table.width);
        for i in 0..table.width {
            let i = if variant.msb_first { table.width - 1 - i } else { i };
            bits.push(code >> i & 1);
        }
        if code == clear {
            table.clear();
        } else if code == clear + 1 {
            break;
        } else {
            table.string(code);
        }
    }
    let byte = |bits: &[usize]| {
        let place = |i: usize| if variant.msb_first { 7 - i } else { i };
        let byte = bits.iter().enumerate().fold(0, |byte, (i, bit)| byte | bit << place(i));
        u8::try_from(byte).unwrap()
    };
    bits.chunks(8).map(byte).collect()
}

fn variants() -> impl Strategy<Value = Variant> {
    (any::<bool>(), 2u8..=8, any::<bool>()).prop_map(|(msb_first, literal_bits, early_change)| {
        Variant { msb_first, literal_bits, early_change }
    })
}

/// Compares the two, without a limit and with one at every kind of place near the end.
fn same(input: &[u8], variant: Variant, cut: usize) {
    let full = model(input, variant, 1 << 26);
    assert!(decode(input, variant, 1 << 26) == full, "{variant:?}: without a limit");
    for limit in [full.data.len(), full.data.len().saturating_sub(cut), cut] {
        assert!(decode(input, variant, limit) == model(input, variant, limit), "limit {limit}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn chosen_codes_decode_as_the_model_has_them(
        variant in variants(),
        picks in proptest::collection::vec(any::<(u8, u16)>(), 0..600),
        cut in 0usize..80,
    ) {
        same(&input(variant, &picks), variant, cut);
    }

    #[test]
    fn any_bytes_decode_as_the_model_has_them(
        variant in variants(),
        bytes in proptest::collection::vec(any::<u8>(), 0..300),
        cut in 0usize..80,
    ) {
        same(&bytes, variant, cut);
    }
}

/// The longest strings there are, and a table that stays full.
#[test]
fn a_run_that_fills_the_table_decodes_as_the_model_has_it() {
    for (msb_first, literal_bits, early_change) in [(true, 8, true), (false, 2, false)] {
        let variant = Variant { msb_first, literal_bits, early_change };
        // A literal, then every code as it is being defined; then the last ones again.
        let mut picks = vec![(3, 0)];
        picks.extend([(31, 0)].repeat(4096));
        picks.extend((0..40).map(|i| (91, i)));
        same(&input(variant, &picks), variant, 5000);
    }
}
