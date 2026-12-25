//! Boxes, as files of this family are made of, and numbers in them.

/// The boxes of some data, one after the other: what kind each is and what is in it. One that says it is longer
/// than there is data has what there is.
#[derive(Clone, Debug)]
pub struct Boxes<'a>(pub &'a [u8]);

impl<'a> Iterator for Boxes<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let all = self.0;
        let mut from = Bytes(all);
        let short = from.number(4)?;
        let kind = *from.take(4)?.first_chunk()?;
        let len = match short {
            0 => all.len(),
            1 => usize::try_from(from.number(8)?).unwrap_or(usize::MAX),
            _ => usize::try_from(short).unwrap_or(usize::MAX),
        };
        let head = all.len().saturating_sub(from.0.len());
        if len < head {
            self.0 = &[];
            return None;
        }
        self.0 = all.get(len..).unwrap_or_default();
        Some((kind, all.get(head..len).unwrap_or(from.0)))
    }
}

/// The first box of a kind.
pub(crate) fn first(data: &[u8], kind: [u8; 4]) -> Option<&[u8]> {
    Boxes(data).find(|(own, _)| *own == kind).map(|(_, data)| data)
}

/// Bytes that are taken from the front.
#[derive(Clone, Copy, Debug)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(own)
    }

    /// A number of so many bytes, 8 at most; of none it is 0.
    pub fn number(&mut self, len: usize) -> Option<u64> {
        Some(self.take(len)?.iter().fold(0, |v, &byte| v.wrapping_shl(8) | u64::from(byte)))
    }

    pub fn small(&mut self, len: usize) -> Option<u32> {
        u32::try_from(self.number(len)?).ok()
    }

    /// The version and the flags many boxes begin with.
    pub fn version(&mut self) -> Option<(u8, u32)> {
        let all = self.small(4)?;
        Some((u8::try_from(all.wrapping_shr(24)).ok()?, all & 0x00FF_FFFF))
    }
}

#[cfg(test)]
mod tests {
    use super::Boxes;

    #[test]
    fn a_box_of_nothing_is_one_too() {
        let data = b"\0\0\0\x08one \0\0\0\x01two \0\0\0\0\0\0\0\x10\0\0\0\x09thr3!\0\0\0\x07four";
        let all: Vec<_> = Boxes(data).collect();
        // (The last says it is shorter than what it says that with.)
        assert_eq!(all, [(*b"one ", &b""[..]), (*b"two ", b""), (*b"thr3", b"!")]);
        // One of length 0 goes on to the end.
        let all: Vec<_> = Boxes(b"\0\0\0\x08one \0\0\0\0last\0\0\0\x08in it").collect();
        assert_eq!(all, [(*b"one ", &b""[..]), (*b"last", b"\0\0\0\x08in it")]);
    }
}
