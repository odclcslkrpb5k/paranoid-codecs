//! Against Unicode's own test of the bidirectional algorithm, and against Perl's tables and its
//! normalization, which are Unicode's too.
#![expect(
    clippy::disallowed_methods,
    reason = "a test: files of cases, where a failure is a test failure"
)]

use paranoid_unicode::{
    Break, Levels, REMOVED, combining_class, compose, decompose, fold, is_ignorable, is_mark,
    is_upright, line_breaks, mirrored, script, sort,
};
use proptest::prelude::*;
use std::process::Command;

fn root(name: &str) -> String {
    format!("{}/../../{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn every_case_of_unicodes_bidirectional_test_is_right() {
    let cases = std::fs::read_to_string("/opt/unicode/BidiCharacterTest.txt").unwrap();
    let mut count = 0;
    for line in cases.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let fields: Vec<&str> = line.split(';').collect();
        let hex = |v: &str| char::from_u32(u32::from_str_radix(v, 16).unwrap()).unwrap();
        let text: Vec<char> = fields[0].split(' ').map(hex).collect();
        let base = match fields[1] {
            "0" => Some(0),
            "1" => Some(1),
            _ => None,
        };
        let levels = Levels::new(&text, base).unwrap();
        assert_eq!(levels.base.to_string(), fields[2], "{line}");
        let known = |v: &str| if v == "x" { REMOVED } else { v.parse().unwrap() };
        let expected: Vec<u8> = fields[3].split(' ').map(known).collect();
        assert_eq!(levels.of, expected, "{line}");
        let order = fields[4].split(' ').filter(|v| !v.is_empty());
        let order: Vec<usize> = order.map(|v| v.parse().unwrap()).collect();
        assert_eq!(levels.order().unwrap(), order, "{line}");
        count += 1;
    }
    assert!(count > 90_000, "{count}");
}

#[test]
fn every_case_of_unicodes_line_breaking_test_is_right() {
    let cases = std::fs::read_to_string("/opt/unicode/LineBreakTest.txt").unwrap();
    let mut count = 0;
    for line in cases.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        // `× 0023 ÷ 0023 ÷`: a sign before each character, and one behind the last.
        let (case, _) = line.split_once('#').unwrap();
        let words: Vec<&str> = case.split_whitespace().collect();
        let hex = |v: &&str| char::from_u32(u32::from_str_radix(v, 16).unwrap()).unwrap();
        let text: Vec<char> = words.iter().skip(1).step_by(2).map(hex).collect();
        let expected: Vec<bool> = words.iter().step_by(2).map(|sign| *sign == "÷").collect();
        let found: Vec<bool> =
            line_breaks(&text).unwrap().iter().map(|found| *found != Break::No).collect();
        assert_eq!(found, expected[..text.len()], "{line}");
        count += 1;
    }
    assert!(count > 7_500, "{count}");
}

#[test]
fn lines_end_where_they_should() {
    let lines = |text: &str| {
        let text: Vec<char> = text.chars().collect();
        let mut out = String::new();
        for (c, found) in text.iter().zip(line_breaks(&text).unwrap()) {
            out.push_str(match found {
                Break::No => "",
                Break::May => "|",
                Break::Must => "!",
            });
            out.push(*c);
        }
        out
    };
    for whole in [
        "(don't)",
        "“so”",
        "$(12.35)",
        "3,5\u{A0}%",
        "-1",
        "e.g.",
        "a\u{2060}b",
        "«ça»",
        "person(s)",
        "🇫🇷",
        "👩\u{200D}🚀",
    ] {
        assert_eq!(lines(whole), whole);
    }
    assert_eq!(lines("one two  three"), "one |two  |three");
    assert_eq!(lines("well-known – or—so"), "well-|known |– |or|—|so");
    assert_eq!(lines("a\nb\r\nc\u{2028} d"), "a\n!b\r\n!c\u{2028}! |d");
    assert_eq!(lines("日本「語」。"), "日|本|「語」。");
    assert_eq!(lines("🇫🇷🇩🇪"), "🇫🇷|🇩🇪");
    assert_eq!(lines("in\u{AD}to\u{200B}you"), "in\u{AD}|to\u{200B}|you");
    assert_eq!(lines("$ (12) (3)%"), "$ |(12) |(3)%");
    assert_eq!(lines(""), "");
}

#[test]
fn small_and_large_letters_are_one() {
    let folded = |text: &str| text.chars().flat_map(fold).collect::<String>();
    assert_eq!(folded("Straße ΣΑΣ İ ﬃ Ꮳ\0"), "strasse σασ i\u{307} ffi Ꮳ\0");
    // Folded once is folded.
    for c in char::MIN..=char::MAX {
        assert!(fold(c).all(|c| fold(c).eq([c])), "{c}");
    }
}

#[test]
fn the_tables_are_what_the_tool_makes() {
    let made = Command::new("perl").arg(root("tools/unicode-tables")).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let kept = std::fs::read_to_string(root("crates/unicode/src/tables.rs")).unwrap();
    assert!(String::from_utf8(made.stdout).unwrap() == kept, "run tools/unicode-tables again");
}

/// Every step, down to what cannot be taken apart; marks in their order.
fn apart(c: char, out: &mut Vec<char>) {
    match decompose(c) {
        Some((first, last)) => {
            apart(first, out);
            out.extend(last);
        }
        None => out.push(c),
    }
}

#[test]
fn characters_come_apart_and_together_as_perl_has_it() {
    let program = r#"use Unicode::Normalize; binmode STDOUT, ":utf8";
        for (0xA0 .. 0x2FA1F) { next if $_ >= 0xD800 && $_ <= 0xDFFF; my $c = chr; my $d = NFD($c);
        printf "%X %s %s\n", $_, join("+", map { sprintf "%X", ord } split //, $d),
        join("+", map { sprintf "%X", ord } split //, NFC($d)) if $d ne $c }"#;
    let output = Command::new("perl").args(["-e", program]).output().unwrap();
    let mut count = 0;
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let fields: Vec<Vec<char>> = line
            .split(' ')
            .map(|f| {
                f.split('+')
                    .map(|v| char::from_u32(u32::from_str_radix(v, 16).unwrap()).unwrap())
                    .collect()
            })
            .collect();
        let mut all = Vec::new();
        apart(fields[0][0], &mut all);
        assert_eq!(all, fields[1], "{line}");
        // Put together again, one after the other: only what stands next to a letter, or after it past
        // marks of a lower class.
        let mut whole = vec![all[0]];
        let mut last = 0;
        for &c in &all[1..] {
            let class = combining_class(c);
            let joined = if last == 0 || class > last { compose(whole[0], c) } else { None };
            if let Some(one) = joined.filter(|_| whole.len() == 1 || last > 0) {
                whole[0] = one;
            } else {
                whole.push(c);
                last = class;
            }
        }
        assert_eq!(whole, fields[2], "{line}");
        count += 1;
    }
    assert!(count > 13_000, "{count}");
}

#[test]
fn small_facts_hold() {
    assert_eq!((mirrored('('), mirrored('»'), mirrored('a')), (')', '«', 'a'));
    assert!(is_mark('\u{301}') && is_mark('\u{64B}') && !is_mark('a') && !is_mark('ا'));
    let scripts = ['a', 'ا', 'ひ', 'ລ', ' ', '\u{301}'].map(script);
    assert_eq!(scripts, [*b"latn", *b"arab", *b"kana", *b"lao ", *b"zyyy", *b"zinh"]);
    assert!(is_ignorable('\u{200D}') && is_ignorable('\u{FE0F}') && !is_ignorable('a'));
    assert!(is_upright('本') && is_upright('。') && !is_upright('a') && !is_upright('ا'));
    let empty = Levels::new(&[], None).unwrap();
    assert!(empty.base == 0 && empty.order().unwrap().is_empty());
}

/// The order as the standard tells it (L2): from the deepest level on, every stretch that is as deep or deeper is turned.
fn turned(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<(usize, u8)> =
        (0..).zip(levels.iter().copied()).filter(|own| own.1 != REMOVED).collect();
    for least in (1..REMOVED).rev() {
        for part in order.chunk_by_mut(|a, b| (a.1 >= least) == (b.1 >= least)) {
            if part.iter().any(|own| own.1 >= least) {
                part.reverse();
            }
        }
    }
    order.into_iter().map(|own| own.0).collect()
}

/// Characters of every class, those that nest and pair most of all.
fn any_text() -> impl Strategy<Value = Vec<char>> {
    let some = "aאا1٠+$,\u{300}\u{AD}\n\t !()[]\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}";
    let some: Vec<char> = some.chars().collect();
    prop::collection::vec(prop_oneof![9 => prop::sample::select(some), 1 => any::<char>()], 0..200)
}

proptest! {
    #[test]
    fn sorting_is_as_the_librarys(mut all in prop::collection::vec(0u8..50, 0..300)) {
        let mut expected = all.clone();
        expected.sort_unstable();
        sort(&mut all, |a, b| a <= b);
        prop_assert_eq!(all, expected);
    }

    #[test]
    fn any_text_has_levels_and_every_character_its_place(text in any_text(), base in prop::option::of(0u8..4)) {
        let levels = Levels::new(&text, base).unwrap();
        prop_assert!(levels.of.len() == text.len() && levels.of.iter().all(|&l| l <= 126 || l == REMOVED));
        prop_assert_eq!(levels.order().unwrap(), turned(&levels.of));
    }

    #[test]
    fn any_levels_are_ordered_as_the_standard_tells_it(
        of in prop::collection::vec(prop_oneof![8 => 0u8..6, 1 => 0u8..=REMOVED, 1 => Just(REMOVED)], 0..60),
    ) {
        let order = turned(&of);
        prop_assert_eq!(Levels { base: 0, of }.order().unwrap(), order);
    }
}

#[test]
fn deep_and_long_texts_take_no_longer_than_their_length() {
    // Each would take minutes if any rule went back over the whole for every character.
    let n = 200_000;
    for part in [
        "\u{2068}",
        "\u{2068},",
        "\u{2067}a\u{2069}",
        "(",
        "()",
        "(א",
        "\u{202B}a\u{202C}",
        "\u{202E}",
        "$",
        "1,",
        "\u{AD}",
    ] {
        let text: Vec<char> = part.chars().cycle().take(n).collect();
        assert_eq!(
            Levels::new(&text, None).unwrap().order().unwrap().len(),
            Levels::new(&text, None).unwrap().of.iter().filter(|&&l| l != REMOVED).count()
        );
    }
    let nested: Vec<char> = std::iter::repeat_n('\u{2068}', n)
        .chain(['א'])
        .chain(std::iter::repeat_n('\u{2069}', n))
        .collect();
    assert_eq!(Levels::new(&nested, None).unwrap().base, 0);
}

#[test]
fn lines_of_long_texts_are_found_in_one_go() {
    let n = 200_000;
    for part in [
        "(",
        "\u{201C} ",
        "$(1",
        "1,",
        "a\u{301}",
        "\u{200D}",
        "\u{1F1E6}",
        " ",
        "\u{200B} ",
        "—  ",
        ")  ",
    ] {
        let text: Vec<char> = part.chars().cycle().take(n).collect();
        assert_eq!(line_breaks(&text).unwrap().len(), n, "{part}");
    }
}
