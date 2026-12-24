//! Numbers from one kind to another, and places in tables.

/// One of a table, or nothing after its end.
#[inline]
pub(crate) fn at<T: Copy + Default>(all: &[T], which: impl Into<usize>) -> T {
    all.get(which.into()).copied().unwrap_or_default()
}

#[inline]
pub(crate) fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

pub(crate) fn long(v: usize) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// How many `part`s it takes to cover `whole`.
pub(crate) fn parts(whole: usize, part: usize) -> usize {
    whole.div_ceil(part.max(1))
}

/// Where `whole` begins again after going past its end.
#[inline]
pub(crate) fn rem(v: usize, whole: usize) -> usize {
    v.checked_rem(whole).unwrap_or(0)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the low half is meant"
)]
#[inline]
pub(crate) fn low(v: u64) -> u32 {
    v as u32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the low byte is meant"
)]
#[inline]
pub(crate) fn byte(v: u32) -> u8 {
    v as u8
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "what is too large goes round"
)]
#[inline]
pub(crate) fn wrapped(v: i64) -> i32 {
    v as i32
}

#[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "the nearest there is")]
#[inline]
pub(crate) fn real(v: i32) -> f32 {
    v as f32
}

#[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "the nearest there is")]
pub(crate) fn real_size(v: usize) -> f32 {
    v as f32
}

/// 0 and up are even, what is below 0 odd: 0, -1, 1, -2, 2...
#[inline]
pub(crate) fn signed(v: u32) -> i32 {
    v.wrapping_shr(1).cast_signed() ^ (v & 1).cast_signed().wrapping_neg()
}

/// How many bits it takes to tell so many apart.
pub(crate) fn bits_for(count: u32) -> u32 {
    count.checked_next_power_of_two().map_or(32, u32::trailing_zeros)
}

/// Puts one in a table, if there is such a place.
#[inline]
pub(crate) fn set<T>(all: &mut [T], which: usize, v: T) {
    if let Some(slot) = all.get_mut(which) {
        *slot = v;
    }
}

/// Each with its number, from 0 on.
pub(crate) fn numbered<I: IntoIterator>(all: I) -> impl Iterator<Item = (usize, I::Item)> {
    (0..usize::MAX).zip(all)
}

/// How many there are.
pub(crate) fn tally(all: impl Iterator) -> usize {
    all.fold(0, |count, _| count.wrapping_add(1))
}

/// Copies as many as there are in both.
pub(crate) fn copy<T: Copy>(from: &[T], to: &mut [T]) {
    to.iter_mut().zip(from).for_each(|(slot, v)| *slot = *v);
}

/// How many whole ones there are in a number, from 0 on.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "`as` stops at both ends"
)]
pub(crate) fn whole(v: f32) -> usize {
    v as usize
}
