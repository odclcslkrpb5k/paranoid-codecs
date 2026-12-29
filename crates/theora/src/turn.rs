//! The transform (7.9.3): to the last bit as it is written, or frames would drift from what the encoder saw.

/// 65536 times the cosines of a sixteenth to seven sixteenths of a half turn (table 7.65), less 65536 where that is needed to have them in 16 bits.
const C1: i16 = -1259;
const C2: i16 = -4989;
const C3: i16 = -11045;
const C4: i16 = -19195;
const C5: i16 = -29126;
const C6: i16 = 25080;
const C7: i16 = 12785;

/// The upper half of a product.
#[inline]
fn high(own: i16, by: i16) -> i16 {
    crate::low(i32::from(own).wrapping_mul(by.into()).wrapping_shr(16))
}

/// The same with one of the first five, which are 65536 more than they say.
#[inline]
fn higher(own: i16, by: i16) -> i16 {
    high(own, by).wrapping_add(own)
}

/// The same number of eight blocks or rows.
type Lane = [i16; 8];

#[inline]
fn with(mut own: Lane, other: Lane, by: impl Fn(i16, i16) -> i16) -> Lane {
    own.iter_mut().zip(other).for_each(|(to, other)| *to = by(*to, other));
    own
}

#[inline]
fn add(own: Lane, other: Lane) -> Lane {
    with(own, other, i16::wrapping_add)
}

#[inline]
fn less(own: Lane, other: Lane) -> Lane {
    with(own, other, i16::wrapping_sub)
}

/// Eight transforms at once: the first number of all, the second of all, and so on.
#[inline]
fn pass(own: [Lane; 8]) -> [Lane; 8] {
    let times = |own: Lane, by: i16| with(own, [by; 8], high);
    let more = |own: Lane, by: i16| with(own, [by; 8], higher);
    let [y0, y1, y2, y3, y4, y5, y6, y7] = own;
    let (zero, one) = (more(add(y0, y4), C4), more(less(y0, y4), C4));
    let two = less(times(y2, C6), more(y6, C2));
    let three = add(more(y2, C2), times(y6, C6));
    let four = less(times(y1, C7), more(y7, C1));
    let five = less(more(y5, C3), more(y3, C5));
    let six = add(more(y5, C5), more(y3, C3));
    let seven = add(more(y1, C1), times(y7, C7));
    let (four, five) = (add(four, five), more(less(four, five), C4));
    let (seven, six) = (add(seven, six), more(less(seven, six), C4));
    let (zero, three) = (add(zero, three), less(zero, three));
    let (one, two) = (add(one, two), less(one, two));
    let (six, five) = (add(six, five), less(six, five));
    [
        add(zero, seven),
        add(one, six),
        add(two, five),
        add(three, four),
        less(three, four),
        less(two, five),
        less(one, six),
        less(zero, seven),
    ]
}

/// What is added to the samples of a block, row by row: from its numbers times what each is multiplied by, both column by column.
#[inline]
pub(crate) fn turned(levels: &[i16; 64], table: &[i16; 64]) -> [[i16; 8]; 8] {
    let mut own = [[0i16; 8]; 8];
    let all = own.as_flattened_mut().iter_mut().zip(levels).zip(table);
    all.for_each(|((to, level), by)| *to = level.wrapping_mul(*by));
    // (Each is a transform of a row; and then the columns.)
    let half = pass(own);
    for (from, column) in half.iter().zip(0usize..) {
        for (to, from) in own.iter_mut().zip(from) {
            if let Some(to) = to.get_mut(column) {
                *to = *from;
            }
        }
    }
    let mut own = pass(own);
    for to in own.as_flattened_mut() {
        // (What is near the most there can be is far too much for a sample, rounded or not.)
        *to = to.saturating_add(8).wrapping_shr(4);
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps of 7.9.3.1 one by one, with numbers of 32 bits that are cut where it says so.
    #[expect(
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "as the text has it"
    )]
    fn as_written(y: [i16; 8]) -> [i16; 8] {
        let c = [65536i64, 64277, 60547, 54491, 46341, 36410, 25080, 12785];
        let y = y.map(i64::from);
        let cut = |own: i64| i64::from(own as i16);
        let by = |own: i64, by: i64| (own * by) >> 16;
        let mut t = [0i64; 8];
        t[0] = by(cut(y[0] + y[4]), c[4]);
        t[1] = by(cut(y[0] - y[4]), c[4]);
        t[2] = by(y[2], c[6]) - by(y[6], c[2]);
        t[3] = by(y[2], c[2]) + by(y[6], c[6]);
        t[4] = by(y[1], c[7]) - by(y[7], c[1]);
        t[5] = by(y[5], c[3]) - by(y[3], c[5]);
        t[6] = by(y[5], c[5]) + by(y[3], c[3]);
        t[7] = by(y[1], c[1]) + by(y[7], c[7]);
        let r = t[4] + t[5];
        t[5] = by(cut(t[4] - t[5]), c[4]);
        t[4] = r;
        let r = t[7] + t[6];
        t[6] = by(cut(t[7] - t[6]), c[4]);
        t[7] = r;
        (t[0], t[3]) = (t[0] + t[3], t[0] - t[3]);
        (t[1], t[2]) = (t[1] + t[2], t[1] - t[2]);
        (t[6], t[5]) = (t[6] + t[5], t[6] - t[5]);
        [t[0] + t[7], t[1] + t[6], t[2] + t[5], t[3] + t[4]]
            .into_iter()
            .chain([t[3] - t[4], t[2] - t[5], t[1] - t[6], t[0] - t[7]])
            .map(|own| own as i16)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }

    /// Any numbers there can be, large ones too.
    #[test]
    fn it_is_as_written() {
        let mut lot = 1u32;
        for turn in 0..2000 {
            let own: [[i16; 8]; 8] = std::array::from_fn(|_| {
                std::array::from_fn(|_| {
                    lot = lot.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let [high, low, ..] = lot.to_be_bytes();
                    i16::from_be_bytes([high, low]) >> (turn % 12)
                })
            });
            let made = pass(own);
            for lane in 0..8 {
                assert_eq!(made.map(|own| own[lane]), as_written(own.map(|own| own[lane])));
            }
        }
    }
}
