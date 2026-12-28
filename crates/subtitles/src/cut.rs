//! Cuts texts into lines and fields.

/// Where a byte lies first.
pub(crate) fn find(own: &str, byte: u8) -> Option<usize> {
    (0..own.len()).zip(own.bytes()).find(|own| own.1 == byte).map(|own| own.0)
}

/// What is before the first of these and what after it, or all and nothing. (It has to be ASCII.)
pub(crate) fn cut(own: &str, byte: u8) -> (&str, Option<&str>) {
    let Some(at) = find(own, byte) else { return (own, None) };
    (own.get(..at).unwrap_or(own), own.get(at.saturating_add(1)..))
}

/// The lines of a text, whichever way they end.
pub(crate) fn lines(own: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(own);
    std::iter::from_fn(move || {
        let own = rest.filter(|own| !own.is_empty())?;
        let end = (0..own.len()).zip(own.bytes()).find(|own| matches!(own.1, b'\n' | b'\r'));
        let Some((at, byte)) = end else {
            rest = None;
            return Some(own);
        };
        let after = own.get(at.saturating_add(1)..).unwrap_or("");
        rest = Some(if byte == b'\r' { after.strip_prefix('\n').unwrap_or(after) } else { after });
        own.get(..at)
    })
}

/// `own` without `with` at its beginning, in whatever case that is.
pub(crate) fn after<'a>(own: &'a str, with: &str) -> Option<&'a str> {
    let begins = own.get(..with.len())?;
    begins.eq_ignore_ascii_case(with).then(|| own.get(with.len()..)).flatten()
}

/// A number at the beginning, of this many digits at the most, and what comes after it.
pub(crate) fn number(own: &str, digits: usize) -> Option<(u64, usize, &str)> {
    let mut all = 0u64;
    let mut count = 0usize;
    for own in own.bytes().take(digits).take_while(u8::is_ascii_digit) {
        all = all.saturating_mul(10).saturating_add(own.wrapping_sub(b'0').into());
        count = count.saturating_add(1);
    }
    (count > 0).then_some((all, count, own.get(count..)?))
}

/// A time in milliseconds: `1:02:03,456`, with hours or without, and a comma or a point.
pub(crate) fn time(own: &str) -> Option<(u64, &str)> {
    let own = own.trim_start();
    let (first, _, rest) = number(own, 6)?;
    let (second, _, rest) = number(rest.strip_prefix(':')?.trim_start(), 2)?;
    let (all, rest) = match rest.strip_prefix(':').and_then(|own| number(own.trim_start(), 2)) {
        Some((third, _, rest)) => (
            first
                .saturating_mul(3600)
                .saturating_add(second.saturating_mul(60))
                .saturating_add(third),
            rest,
        ),
        None => (first.saturating_mul(60).saturating_add(second), rest),
    };
    let all = all.saturating_mul(1000);
    let Some(after) = rest.strip_prefix([',', '.', ':']) else { return Some((all, rest)) };
    let Some((part, count, after)) = number(after.trim_start(), 3) else {
        return Some((all, after));
    };
    let part = part.saturating_mul(match count {
        1 => 100,
        2 => 10,
        _ => 1,
    });
    Some((all.saturating_add(part), after))
}

/// Two times with an arrow between them, and what comes after.
pub(crate) fn times(own: &str) -> Option<(u64, u64, &str)> {
    let (from, rest) = time(own)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("-->").or_else(|| rest.strip_prefix("->"))?;
    let (until, rest) = time(rest)?;
    Some((from, until, rest))
}
