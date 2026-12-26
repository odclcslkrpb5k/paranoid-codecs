//! Boxes, which MP4 and MOV are made of, and the numbers in them, whose highest byte comes first.

/// The boxes of some data, one after the other: the kind of each, and where in the data its content lies. One that says
/// it is longer than the data has what there is.
#[derive(Clone, Debug)]
pub(crate) struct Boxes<'a> {
    data: &'a [u8],
    at: usize,
    end: usize,
}

/// Where something lies in what was read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) from: usize,
    pub(crate) to: usize,
}

impl Span {
    pub(crate) fn of(self, data: &[u8]) -> &[u8] {
        data.get(self.from..self.to).unwrap_or_default()
    }

    /// Without its first `n` bytes; `None` if it has not so many.
    pub(crate) fn past(self, n: usize) -> Option<Self> {
        let from = self.from.checked_add(n).filter(|from| *from <= self.to)?;
        Some(Self { from, ..self })
    }
}

/// The boxes that lie in a part of `data`.
pub(crate) fn boxes(data: &[u8], span: Span) -> Boxes<'_> {
    Boxes { data, at: span.from, end: span.to.min(data.len()) }
}

/// The first box of a kind in a part of `data`.
pub(crate) fn first(data: &[u8], span: Span, kind: [u8; 4]) -> Option<Span> {
    boxes(data, span).find(|own| own.0 == kind).map(|own| own.1)
}

/// What a box says it is: how long its header is, its kind, and its whole length, which is `None` for "to the end".
pub(crate) type Header = (usize, [u8; 4], Option<u64>);

/// The longest header.
pub(crate) const HEADER: usize = 16;
/// The shortest.
pub(crate) const SHORT_HEADER: usize = 8;

/// The header that `data` begins with: `None` if it is cut off.
pub(crate) fn header(data: &[u8]) -> Option<Header> {
    let kind = *data.get(4..)?.first_chunk()?;
    Some(match four(data, 0)? {
        0 => (SHORT_HEADER, kind, None),
        1 => (HEADER, kind, Some(eight(data, SHORT_HEADER)?)),
        own => (SHORT_HEADER, kind, Some(own.into())),
    })
}

impl Iterator for Boxes<'_> {
    type Item = ([u8; 4], Span);

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.data.get(self.at..self.end)?;
        let (head, kind, length) = header(rest)?;
        let length = length.and_then(|own| usize::try_from(own).ok()).unwrap_or(usize::MAX);
        if length < head {
            self.at = self.end;
            return None;
        }
        let from = self.at.saturating_add(head);
        let to = self.at.saturating_add(length).min(self.end);
        self.at = to;
        Some((kind, Span { from, to }))
    }
}

pub(crate) fn two(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..)?.first_chunk().map(|own| u16::from_be_bytes(*own))
}

pub(crate) fn four(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk().map(|own| u32::from_be_bytes(*own))
}

pub(crate) fn eight(data: &[u8], at: usize) -> Option<u64> {
    data.get(at..)?.first_chunk().map(|own| u64::from_be_bytes(*own))
}
