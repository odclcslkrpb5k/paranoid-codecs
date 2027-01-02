#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Names of things in archives: where they lead, as a path that is fit to unpack to, and when two are one.

use std::cmp::Ordering;

/// What is odd about a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four things that have nothing to do with each other"
)]
pub struct Look {
    /// It has a character that nobody sees (a control character).
    pub has_control: bool,
    /// It has `\\`, which parts folders for some systems and not for others.
    pub has_backslash: bool,
    /// It leads out of the folder that it is unpacked in: it begins at a root or a drive, or has a part `..`, whichever of the
    /// two slashes parts them.
    pub leads_outside: bool,
    /// It has a part that is empty or `.`, or that ends with a dot or a space, which some systems leave out.
    pub has_odd_part: bool,
}

/// What parts folders: a slash, and for Windows the other one.
fn is_slash(c: u8) -> bool {
    matches!(c, b'/' | b'\\')
}

/// The parts of a name that name something.
fn parts(name: &[u8]) -> impl Iterator<Item = &[u8]> {
    name.split(|&c| is_slash(c)).filter(|part| !matches!(part, [] | [b'.']))
}

/// Whether a part is a colon behind one letter, and perhaps more: a drive of Windows.
fn is_drive(name: &[u8]) -> bool {
    matches!(name, [letter, b':', ..] if letter.is_ascii_alphabetic())
}

/// Looks at a name in UTF-8, or in any encoding that has the characters of ASCII.
#[must_use]
pub fn look(name: &[u8]) -> Look {
    let has_control = match str::from_utf8(name) {
        Ok(text) => text.chars().any(char::is_control),
        Err(_) => name.iter().any(u8::is_ascii_control),
    };
    // A root, or a drive at the beginning; one behind parts that are left out would be at the beginning then.
    let begins_outside =
        name.first().is_some_and(|&c| is_slash(c)) || parts(name).next().is_some_and(is_drive);
    // (The last part is empty if it is a folder's.)
    let inner = name.strip_suffix(b"/").unwrap_or(name);
    let is_odd = |part: &[u8]| part.last().is_none_or(|c| matches!(c, b'.' | b' '));
    Look {
        has_control,
        has_backslash: name.contains(&b'\\'),
        leads_outside: begins_outside || parts(name).any(|part| part == b".."),
        has_odd_part: inner.split(|&c| is_slash(c)).any(is_odd),
    }
}

/// The parts of a name with one `/` between each two: none of them empty, `.` or `..`. With `by_both`, a `\\` parts them
/// too. Give it only names that [`look`] found nothing outside and no control character in: else None, as if nothing is left
/// of the name, or if there is no memory for it.
#[must_use]
pub fn clean(name: &str, by_both: bool) -> Option<String> {
    let seen = look(name.as_bytes());
    if seen.leads_outside || seen.has_control {
        return None;
    }
    let mut out = String::new();
    out.try_reserve_exact(name.len()).ok()?;
    let parts = name.split(|c| c == '/' || (by_both && c == '\\'));
    for part in parts.filter(|part| !matches!(*part, "" | ".")) {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(part);
    }
    Some(out).filter(|out| !out.is_empty())
}

/// The letters of a name as they count: small, and 0 between two parts.
fn letters(name: &[u8]) -> impl Iterator<Item = u8> {
    let mut is_first = true;
    parts(name).flat_map(move |part| {
        let between = if is_first { None } else { Some(0) };
        is_first = false;
        between.into_iter().chain(part.iter().map(u8::to_ascii_lowercase))
    })
}

/// The order in which what is in a folder stands right behind the folder. Capitals of ASCII are as small letters, and parts
/// that are empty or `.` do not count.
#[must_use]
pub fn order(a: &[u8], b: &[u8]) -> Ordering {
    letters(a).cmp(letters(b))
}

/// Whether two names, one behind the other in that order, are one; and whether the second is in the first.
#[must_use]
pub fn compare(a: &[u8], b: &[u8]) -> (bool, bool) {
    let mut rest = letters(b);
    let is_start = letters(a).all(|c| rest.next() == Some(c));
    match rest.next() {
        _ if !is_start => (false, false),
        None => (true, false),
        Some(next) => (false, next == 0),
    }
}

#[cfg(test)]
mod tests {
    use super::{Look, clean, compare, look, order};

    #[test]
    fn where_names_lead() {
        let none = Look::default();
        for (name, wanted, by_both, by_one) in [
            ("a/b.txt", none, Some("a/b.txt"), Some("a/b.txt")),
            ("a\\x2db", Look { has_backslash: true, ..none }, Some("a/x2db"), Some("a\\x2db")),
            ("./a//b/", Look { has_odd_part: true, ..none }, Some("a/b"), Some("a/b")),
            ("a/c:/b", none, Some("a/c:/b"), Some("a/c:/b")),
            ("a\u{85}", Look { has_control: true, ..none }, None, None),
            (".", Look { has_odd_part: true, ..none }, None, None),
            ("", Look { has_odd_part: true, ..none }, None, None),
        ] {
            assert_eq!(look(name.as_bytes()), wanted, "{name:?}");
            assert_eq!(clean(name, true).as_deref(), by_both, "{name:?}");
            assert_eq!(clean(name, false).as_deref(), by_one, "{name:?}");
        }
        // `./C:x` is `C:x` when what does not count is left out.
        for outside in
            ["/a", "\\a", "..", "a/..", "a\\..\\b", "..\\a", "C:", "c:x", "./C:x", ".//C:/x"]
        {
            assert!(look(outside.as_bytes()).leads_outside, "{outside}");
            assert_eq!((clean(outside, true), clean(outside, false)), (None, None), "{outside}");
        }
    }

    #[test]
    fn order_and_sameness() {
        let all: [&[u8]; 6] = [b"a", b"a/b", b"a/b/c", b"A!", b"ab", b"b"];
        for (a, b) in all.iter().zip(all.iter().skip(1)) {
            assert!(order(a, b).is_lt() && order(b, a).is_gt());
        }
        assert!(order(b"./A//b/", b"a\\B").is_eq());
        assert_eq!(compare(b"a", b"A/"), (true, false));
        assert_eq!(compare(b"a", b"a/b"), (false, true));
        assert_eq!(compare(b"a", b"ab"), (false, false));
        assert_eq!(compare(b"ab", b"b"), (false, false));
    }
}
