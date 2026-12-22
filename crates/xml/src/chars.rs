//! Which characters go where (XML 1.0, fifth edition, §2.2 and §2.3).

/// A table of the bytes a scan stops at.
pub(crate) type Stops = [bool; 256];

/// Control characters XML does not allow, and the first byte of U+FFFE and U+FFFF, which it does not
/// either (a byte that begins many others too).
const fn forbidden() -> Stops {
    let mut stops = [false; 256];
    let mut rest = stops.as_mut_slice();
    let mut byte = 0u8;
    while let Some((stop, after)) = rest.split_first_mut() {
        *stop = (byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r')) || byte == 0xEF;
        rest = after;
        byte = byte.wrapping_add(1);
    }
    stops
}

const fn with(mut stops: Stops, bytes: &[u8]) -> Stops {
    let mut bytes = bytes;
    while let Some((&wanted, after)) = bytes.split_first() {
        let mut rest = stops.as_mut_slice();
        let mut byte = 0u8;
        while let Some((stop, after)) = rest.split_first_mut() {
            if byte == wanted {
                *stop = true;
            }
            rest = after;
            byte = byte.wrapping_add(1);
        }
        bytes = after;
    }
    stops
}

/// In `CDATA`: its end, and line ends to be normalised.
pub(crate) static CDATA: Stops = with(forbidden(), b"]\r");
/// In an element's text.
pub(crate) static TEXT: Stops = with(forbidden(), b"<&]\r");
/// In an attribute's value, whichever its quotes: what ends it, and white space to be normalised.
pub(crate) static VALUE: Stops = with(forbidden(), b"<&\t\n\r\"'");
/// In a comment.
pub(crate) static COMMENT: Stops = with(forbidden(), b"-");

/// In an instruction.
pub(crate) static INSTRUCTION: Stops = with(forbidden(), b"?");
/// In a declaration of a document type's that is passed over.
pub(crate) static DECLARATION: Stops = with(forbidden(), b"<>\"'");

/// Whether a scan stops at `b`.
#[inline]
pub(crate) fn stops_at(b: u8, stops: &Stops) -> bool {
    stops.get(usize::from(b)).copied().unwrap_or(true)
}

/// Bytes before the first `stops` has, all of them if there is none.
#[inline]
pub(crate) fn run(bytes: &[u8], stops: &Stops) -> usize {
    let stop = |b: &u8| stops_at(*b, stops);
    // Eight at a time as long as none stops; then the one that does is found, among the next eight.
    let (chunks, _) = bytes.as_chunks::<8>();
    let mut clear = 0usize;
    for [a, b, c, d, e, f, g, h] in chunks {
        if stop(a) | stop(b) | stop(c) | stop(d) | stop(e) | stop(f) | stop(g) | stop(h) {
            break;
        }
        clear = clear.saturating_add(8);
    }
    let rest = bytes.get(clear..).unwrap_or_default();
    clear.saturating_add(rest.iter().position(stop).unwrap_or(rest.len()))
}

/// Whether XML allows `c` at all.
pub(crate) fn allowed(c: char) -> bool {
    !matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
}

pub(crate) fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// `NameStartChar`, the colon included.
pub(crate) fn starts_name(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | '_' | ':')
        || matches!(c, '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}'
            | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}' | '\u{200d}'
            | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
            | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

/// `NameChar`.
pub(crate) fn continues_name(c: char) -> bool {
    starts_name(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}'
            | '\u{203f}' | '\u{2040}')
}
