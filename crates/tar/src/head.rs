//! The head of an entry: a block of fixed fields (POSIX.1-1988, and what GNU made of it).

use crate::Kind;

/// Bytes of a head, and what all data is filled up to.
pub(crate) const BLOCK: usize = 512;
/// Where the sum of a head stands, and where it ends.
const SUM: std::ops::Range<usize> = 148..156;

/// What a head is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// Something in the archive.
    Entry(Kind),
    /// What is said of the next entry (pax).
    Next,
    /// What is said of all that follow (pax).
    All,
    /// The name of the next entry (GNU).
    LongName,
    /// What the next entry leads to (GNU).
    LongTarget,
}

impl Form {
    /// Whether it says something of the entry that comes after it, and is none itself.
    pub(crate) fn is_before(self) -> bool {
        !matches!(self, Self::Entry(_))
    }

    /// Whether as much data follows as its size says.
    pub(crate) fn has_data(self) -> bool {
        !matches!(self, Self::Entry(Kind::Folder | Kind::Link | Kind::HardLink | Kind::Special))
    }
}

/// A head whose sum is right. A number that is none is None.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head<'a> {
    pub(crate) form: Form,
    pub(crate) name: &'a [u8],
    /// What stands before the name, with a slash between them.
    pub(crate) prefix: &'a [u8],
    pub(crate) target: &'a [u8],
    pub(crate) size: Option<u64>,
    pub(crate) mode: Option<u64>,
    pub(crate) user: Option<u64>,
    pub(crate) group: Option<u64>,
    pub(crate) seconds: Option<i64>,
    /// Of GNU's kinds for a file without its holes, and for the rest of a file of another archive.
    pub(crate) is_sparse: bool,
    /// Whether a block follows that has more of where its holes are.
    pub(crate) has_more_holes: bool,
}

/// What stands before the first zero.
pub(crate) fn until_zero(field: &[u8]) -> &[u8] {
    field.split(|&b| b == 0).next().unwrap_or_default()
}

/// A number: in digits of base 8 between spaces or zeros, nothing being zero; or if the highest bit is set, as GNU has it, in
/// base 256 and with a sign.
fn signed(field: &[u8]) -> Option<i64> {
    let (&first, rest) = field.split_first()?;
    if first & 0x80 != 0 {
        // The bit below the mark is the sign.
        let begin = if first & 0x40 == 0 {
            i64::from(first & 0x3F)
        } else {
            i64::from(first.cast_signed())
        };
        return rest
            .iter()
            .try_fold(begin, |sum, &b| sum.checked_mul(256)?.checked_add(i64::from(b)));
    }
    let digits = until_zero(field).trim_ascii();
    digits.iter().try_fold(0i64, |sum, &b| {
        let digit = b.checked_sub(b'0').filter(|digit| *digit < 8)?;
        sum.checked_mul(8)?.checked_add(i64::from(digit))
    })
}

fn number(field: &[u8]) -> Option<u64> {
    signed(field).and_then(|value| u64::try_from(value).ok())
}

/// The sum of all bytes, those of the sum itself taken as spaces; and the same with signs, as some programs of old had it.
fn sums(block: &[u8; BLOCK]) -> [i64; 2] {
    let mut out = [0i64; 2];
    for (&byte, at) in block.iter().zip(0..BLOCK) {
        let byte = if SUM.contains(&at) { b' ' } else { byte };
        let [plain, with_sign] = &mut out;
        *plain = plain.wrapping_add(byte.into());
        *with_sign = with_sign.wrapping_add(byte.cast_signed().into());
    }
    out
}

impl<'a> Head<'a> {
    /// None if the sum is wrong.
    pub(crate) fn read(block: &'a [u8; BLOCK]) -> Option<Self> {
        let sum = signed(block.get(SUM)?)?;
        if !sums(block).contains(&sum) {
            return None;
        }
        let field = |from: usize, to: usize| block.get(from..to).unwrap_or_default();
        let mark = field(156, 157).first().copied().unwrap_or(0);
        let form = match mark {
            0 | b'0' | b'7' | b'S' | b'M' => Form::Entry(Kind::File),
            b'1' => Form::Entry(Kind::HardLink),
            b'2' => Form::Entry(Kind::Link),
            b'3' | b'4' | b'6' => Form::Entry(Kind::Special),
            b'5' => Form::Entry(Kind::Folder),
            // (`X` is that of Solaris.)
            b'x' | b'X' => Form::Next,
            b'g' => Form::All,
            b'L' => Form::LongName,
            b'K' => Form::LongTarget,
            _ => Form::Entry(Kind::Other),
        };
        // Only POSIX has something before the name; GNU has times there.
        let has_prefix = field(257, 263) == b"ustar\0";
        Some(Self {
            form,
            name: until_zero(field(0, 100)),
            prefix: if has_prefix { until_zero(field(345, 500)) } else { &[] },
            target: until_zero(field(157, 257)),
            size: number(field(124, 136)),
            mode: number(field(100, 108)),
            user: number(field(108, 116)),
            group: number(field(116, 124)),
            seconds: signed(field(136, 148)),
            is_sparse: matches!(mark, b'S' | b'M'),
            has_more_holes: mark == b'S' && field(482, 483) != [0],
        })
    }
}
