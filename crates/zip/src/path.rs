//! Names of ordinary archives as text.

use crate::Error;

/// The characters 128 to 255 of the first IBM PC (code page 437), in which names are that are not UTF-8 (APPNOTE D.1);
/// measured with Python's codec of that name, which follows Unicode's table of it.
#[rustfmt::skip]
const IBM: [&str; 4] = [
    "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒ",
    "áíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐",
    "└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀",
    "αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{A0}",
];

/// The character that a byte stands for there.
fn of_ibm(byte: u8) -> char {
    let Some(at) = byte.checked_sub(128) else { return char::from(byte) };
    let row = IBM.get(usize::from(at / 32)).copied().unwrap_or_default();
    row.chars().nth(usize::from(at % 32)).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// A name as text.
pub(crate) fn text(name: &[u8]) -> Result<String, Error> {
    let mut out = String::new();
    // A character of the IBM PC takes three bytes of UTF-8 at most.
    if let Ok(name) = str::from_utf8(name) {
        out.try_reserve_exact(name.len()).map_err(|_e| Error::OutOfMemory)?;
        out.push_str(name);
    } else {
        out.try_reserve_exact(name.len().saturating_mul(3)).map_err(|_e| Error::OutOfMemory)?;
        out.extend(name.iter().map(|&byte| of_ibm(byte)));
    }
    Ok(out)
}
