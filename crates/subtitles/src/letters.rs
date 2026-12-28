//! Which letters the bytes of a file are.

use crate::Error;
use crate::tables::WINDOWS;

/// How letters are written as bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Letters {
    Utf8,
    /// UTF-16, with the lower byte of each number first.
    Utf16Low,
    Utf16High,
    /// Central Europe.
    Windows1250,
    /// Cyrillic.
    Windows1251,
    /// Western Europe. It is what is guessed.
    Windows1252,
    /// Greek.
    Windows1253,
    /// Turkish.
    Windows1254,
    /// Hebrew.
    Windows1255,
    /// Arabic.
    Windows1256,
    /// Baltic.
    Windows1257,
    /// Vietnamese.
    Windows1258,
}

impl Letters {
    /// The set of Windows that it is, from 1250 on.
    const fn windows(self) -> Option<usize> {
        Some(match self {
            Self::Utf8 | Self::Utf16Low | Self::Utf16High => return None,
            Self::Windows1250 => 0,
            Self::Windows1251 => 1,
            Self::Windows1252 => 2,
            Self::Windows1253 => 3,
            Self::Windows1254 => 4,
            Self::Windows1255 => 5,
            Self::Windows1256 => 6,
            Self::Windows1257 => 7,
            Self::Windows1258 => 8,
        })
    }
}

/// Whether bytes that are not all UTF-8 were meant to be: more of its longer letters are whole than not.
fn is_nearly(bytes: &[u8]) -> bool {
    let (mut whole, mut broken) = (0usize, 0usize);
    for own in bytes.utf8_chunks() {
        let long = own.valid().bytes().filter(|own| *own >= 0xC0);
        whole = long.fold(whole, |all, _| all.saturating_add(1));
        broken = broken.saturating_add(usize::from(!own.invalid().is_empty()));
    }
    whole > broken
}

/// The text of these bytes, how they were read, and whether that was guessed. What they begin with goes before what is named.
pub(crate) fn read(bytes: &[u8], named: Option<Letters>) -> Result<(String, Letters, bool), Error> {
    let (own, marked) = if let Some(own) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        (own, Some(Letters::Utf8))
    } else if let Some(own) = bytes.strip_prefix(b"\xFF\xFE") {
        (own, Some(Letters::Utf16Low))
    } else if let Some(own) = bytes.strip_prefix(b"\xFE\xFF") {
        (own, Some(Letters::Utf16High))
    } else {
        (bytes, None)
    };
    let (letters, is_guess) = match marked.or(named) {
        Some(own) => (own, false),
        None if std::str::from_utf8(own).is_ok() => (Letters::Utf8, false),
        None if is_nearly(own) => (Letters::Utf8, true),
        None => (Letters::Windows1252, true),
    };
    let mut to = String::new();
    // (No byte becomes more than three, nor do two.)
    let is_whole = letters == Letters::Utf8 && std::str::from_utf8(own).is_ok();
    let most = own.len().checked_mul(if is_whole { 1 } else { 3 }).ok_or(Error::TooLarge)?;
    to.try_reserve_exact(most).map_err(|_unavailable| Error::OutOfMemory)?;
    if let Some(table) = letters.windows().and_then(|own| WINDOWS.get(own)) {
        for own in own {
            let high = own.checked_sub(128).map(usize::from);
            let letter =
                high.map_or(u32::from(*own), |own| table.get(own).copied().unwrap_or(0).into());
            to.push(
                char::from_u32(letter)
                    .filter(|_| letter > 0)
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
            );
        }
    } else if letters == Letters::Utf8 {
        for own in own.utf8_chunks() {
            to.push_str(own.valid());
            if !own.invalid().is_empty() {
                to.push(char::REPLACEMENT_CHARACTER);
            }
        }
    } else {
        let two = own.as_chunks::<2>().0.iter().map(|own| {
            let own = *own;
            if letters == Letters::Utf16Low {
                u16::from_le_bytes(own)
            } else {
                u16::from_be_bytes(own)
            }
        });
        for own in char::decode_utf16(two) {
            to.push(own.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
    }
    Ok((to, letters, is_guess))
}
