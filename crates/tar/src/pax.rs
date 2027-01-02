//! What pax archives say before an entry: lines with a length, a name and a value (POSIX.1-2001).

/// What is known of it here.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Pax<'a> {
    pub(crate) path: Option<&'a [u8]>,
    pub(crate) target: Option<&'a [u8]>,
    pub(crate) size: Option<u64>,
    pub(crate) user: Option<u64>,
    pub(crate) group: Option<u64>,
    /// Without what is less than a second.
    pub(crate) seconds: Option<i64>,
    /// It is a file without its holes.
    pub(crate) is_sparse: bool,
    /// It has a size that is no number: where its data ends is not known.
    pub(crate) has_bad_size: bool,
    /// Something is not written as it should be.
    pub(crate) is_odd: bool,
}

/// A number in digits of base 10, and nothing else.
fn decimal(digits: &[u8]) -> Option<u64> {
    let (_, _) = digits.split_first()?;
    digits.iter().try_fold(0u64, |sum, &b| {
        let digit = b.checked_sub(b'0').filter(|digit| *digit < 10)?;
        sum.checked_mul(10)?.checked_add(digit.into())
    })
}

/// Seconds with a sign perhaps, and perhaps a fraction, down to the second before.
fn seconds(value: &[u8]) -> Option<i64> {
    let (digits, is_before) = value.strip_prefix(b"-").map_or((value, false), |rest| (rest, true));
    let mut parts = digits.splitn(2, |&b| b == b'.');
    let whole = i64::try_from(decimal(parts.next()?)?).ok()?;
    let has_more = match parts.next() {
        None | Some([]) => false,
        Some(part) if part.iter().all(u8::is_ascii_digit) => part.iter().any(|&b| b != b'0'),
        Some(_) => return None,
    };
    if is_before { whole.checked_neg()?.checked_sub(i64::from(has_more)) } else { Some(whole) }
}

impl<'a> Pax<'a> {
    /// Reads all lines. Of two that say one thing the last counts, and one without a value takes back what was said.
    pub(crate) fn read(&mut self, mut rest: &'a [u8]) {
        while !rest.is_empty() {
            let Some((key, value, after)) = line(rest) else {
                self.is_odd = true;
                return;
            };
            rest = after;
            self.take(key, value);
        }
    }

    fn take(&mut self, key: &[u8], value: &'a [u8]) {
        let is_taken_back = value.is_empty();
        let text = (!is_taken_back).then_some(value);
        let is_right = match key {
            b"path" => {
                self.path = text;
                // (A zero would end the name for some programs.)
                !value.contains(&0)
            }
            b"linkpath" => {
                self.target = text;
                !value.contains(&0)
            }
            b"size" => {
                self.size = decimal(value);
                self.has_bad_size = self.size.is_none() && !is_taken_back;
                !self.has_bad_size
            }
            b"uid" => {
                self.user = decimal(value);
                self.user.is_some() || is_taken_back
            }
            b"gid" => {
                self.group = decimal(value);
                self.group.is_some() || is_taken_back
            }
            b"mtime" => {
                self.seconds = seconds(value);
                self.seconds.is_some() || is_taken_back
            }
            _ => {
                self.is_sparse |= key.starts_with(b"GNU.sparse.");
                true
            }
        };
        self.is_odd |= !is_right;
    }

    /// Takes out what can only be said of one entry; whether there was any.
    pub(crate) fn take_own(&mut self) -> bool {
        let was = self.path.is_some()
            || self.target.is_some()
            || self.size.is_some()
            || self.is_sparse
            || self.is_odd;
        (self.path, self.target, self.size) = (None, None, None);
        (self.is_sparse, self.is_odd) = (false, false);
        was
    }
}

/// The first line: its name, its value, and what comes after it.
fn line(rest: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    // A length that counts itself has 20 digits at most.
    let space =
        rest.iter().take(21).zip(0usize..21).find(|(b, _)| **b == b' ').map(|(_, at)| at)?;
    let len = usize::try_from(decimal(rest.get(..space)?)?).ok()?;
    let (line, after) = rest.split_at_checked(len)?;
    let line = line.get(space.checked_add(1)?..)?.strip_suffix(b"\n")?;
    let mut parts = line.splitn(2, |&b| b == b'=');
    Some((parts.next()?, parts.next()?, after))
}
