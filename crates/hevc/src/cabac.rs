//! Values that take less than a bit when they are likely (§9.3).

/// How much of the range the less likely value has, by how unlikely it is and how large the range is (Table 9-52).
pub(crate) const LESS: [[u8; 4]; 64] = [
    [128, 176, 208, 240],
    [128, 167, 197, 227],
    [128, 158, 187, 216],
    [123, 150, 178, 205],
    [116, 142, 169, 195],
    [111, 135, 160, 185],
    [105, 128, 152, 175],
    [100, 122, 144, 166],
    [95, 116, 137, 158],
    [90, 110, 130, 150],
    [85, 104, 123, 142],
    [81, 99, 117, 135],
    [77, 94, 111, 128],
    [73, 89, 105, 122],
    [69, 85, 100, 116],
    [66, 80, 95, 110],
    [62, 76, 90, 104],
    [59, 72, 86, 99],
    [56, 69, 81, 94],
    [53, 65, 77, 89],
    [51, 62, 73, 85],
    [48, 59, 69, 80],
    [46, 56, 66, 76],
    [43, 53, 63, 72],
    [41, 50, 59, 69],
    [39, 48, 56, 65],
    [37, 45, 54, 62],
    [35, 43, 51, 59],
    [33, 41, 48, 56],
    [32, 39, 46, 53],
    [30, 37, 43, 50],
    [29, 35, 41, 48],
    [27, 33, 39, 45],
    [26, 31, 37, 43],
    [24, 30, 35, 41],
    [23, 28, 33, 39],
    [22, 27, 32, 37],
    [21, 26, 30, 35],
    [20, 24, 29, 33],
    [19, 23, 27, 31],
    [18, 22, 26, 30],
    [17, 21, 25, 28],
    [16, 20, 23, 27],
    [15, 19, 22, 25],
    [14, 18, 21, 24],
    [14, 17, 20, 23],
    [13, 16, 19, 22],
    [12, 15, 18, 21],
    [12, 14, 17, 20],
    [11, 14, 16, 19],
    [11, 13, 15, 18],
    [10, 12, 15, 17],
    [10, 12, 14, 16],
    [9, 11, 13, 15],
    [9, 11, 12, 14],
    [8, 10, 12, 14],
    [8, 9, 11, 13],
    [7, 9, 11, 12],
    [7, 9, 10, 12],
    [7, 8, 10, 11],
    [6, 8, 9, 11],
    [6, 7, 9, 10],
    [6, 7, 8, 9],
    [2, 2, 2, 2],
];

/// How unlikely a value is after it came (`transIdxLps`, Table 9-53).
pub(crate) const AFTER: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21,
    21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, 33, 33, 34,
    34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// The states a slice begins with (`initValue`, Tables 9-5 to 9-37), in the order of [`Codes`]: of one that is made of no other picture, and of those
/// that are (`initType` 1 and 2). What comes from [`SKIPPED`] on is not used in the first.
const START: [[u8; COUNT]; 3] = [
    [
        153, 200, 139, 141, 157, 154, 184, 184, 63, 153, 138, 138, 111, 141, 94, 138, 182, 154,
        154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 139, 139, 110,
        110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63, 110,
        110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63, 91, 171,
        134, 141, 111, 111, 125, 110, 110, 94, 124, 108, 124, 107, 125, 141, 179, 153, 125, 107,
        125, 141, 179, 153, 125, 107, 125, 141, 179, 153, 125, 140, 139, 182, 182, 152, 136, 152,
        136, 153, 136, 139, 111, 136, 139, 111, 141, 111, 140, 92, 137, 138, 140, 152, 138, 139,
        153, 74, 149, 92, 139, 107, 122, 152, 140, 179, 166, 182, 140, 227, 122, 197, 138, 153,
        136, 167, 152, 152, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154,
        154, 154, 154, 154, 154, 154, 154, 154, 154, 154,
    ],
    [
        153, 185, 107, 139, 126, 154, 154, 154, 152, 124, 138, 94, 153, 111, 149, 107, 167, 154,
        154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 139, 139, 125,
        110, 94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95, 94, 108, 123, 108, 125, 110,
        94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95, 94, 108, 123, 108, 121, 140, 61,
        154, 155, 154, 139, 153, 139, 123, 123, 63, 153, 166, 183, 140, 136, 153, 154, 166, 183,
        140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 123, 123, 107, 121, 107, 121,
        167, 151, 183, 140, 151, 183, 140, 140, 140, 154, 196, 196, 167, 154, 152, 167, 182, 182,
        134, 149, 136, 153, 121, 136, 137, 169, 194, 166, 167, 154, 167, 137, 182, 107, 167, 91,
        122, 107, 167, 197, 185, 201, 149, 139, 154, 154, 79, 110, 122, 95, 79, 63, 31, 31, 153,
        153, 168, 140, 198, 139, 139, 139, 139,
    ],
    [
        153, 160, 107, 139, 126, 154, 154, 183, 152, 224, 167, 122, 153, 111, 149, 92, 167, 154,
        154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 139, 139, 125,
        110, 124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111, 79, 108, 123, 93, 125, 110,
        124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111, 79, 108, 123, 93, 121, 140, 61,
        154, 170, 154, 139, 153, 139, 123, 123, 63, 124, 166, 183, 140, 136, 153, 154, 166, 183,
        140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 138, 138, 122, 121, 122, 121,
        167, 151, 183, 140, 151, 183, 140, 140, 140, 154, 196, 167, 167, 154, 152, 167, 182, 182,
        134, 149, 136, 153, 121, 136, 122, 169, 208, 166, 167, 154, 152, 167, 182, 107, 167, 91,
        107, 107, 167, 197, 185, 201, 134, 139, 154, 154, 79, 154, 137, 95, 79, 63, 31, 31, 153,
        153, 168, 169, 198, 139, 139, 139, 139,
    ],
];

/// How many states there are, and where those of each value begin among them.
pub(crate) const COUNT: usize = 173;
/// `sao_merge_left_flag` and `sao_merge_up_flag`.
pub(crate) const SAO_MERGE: usize = 0;
/// `sao_type_idx_luma` and `sao_type_idx_chroma`.
pub(crate) const SAO_TYPE: usize = 1;
/// `split_cu_flag`, three.
pub(crate) const SPLIT: usize = 2;
/// `cu_transquant_bypass_flag`.
pub(crate) const BYPASS: usize = 5;
/// `part_mode`.
pub(crate) const PART: usize = 6;
/// `prev_intra_luma_pred_flag`.
pub(crate) const LIKELY_MODE: usize = 7;
/// `intra_chroma_pred_mode`.
pub(crate) const COLOUR_MODE: usize = 8;
/// `split_transform_flag`, three.
pub(crate) const SPLIT_TRANSFORM: usize = 9;
/// `cbf_luma`, two.
pub(crate) const LIGHT_THERE: usize = 12;
/// `cbf_cb` and `cbf_cr`, five.
pub(crate) const COLOUR_THERE: usize = 14;
/// `cu_qp_delta_abs`, two.
pub(crate) const STEP: usize = 19;
/// `cu_chroma_qp_offset_flag` and `cu_chroma_qp_offset_idx`.
pub(crate) const COLOUR_STEP: usize = 21;
/// `cu_chroma_qp_offset_idx`.
pub(crate) const COLOUR_STEP_WHICH: usize = 22;
/// `log2_res_scale_abs_plus1`, four for each colour.
pub(crate) const FROM_LIGHT: usize = 23;
/// `res_scale_sign_flag`, one for each colour.
pub(crate) const FROM_LIGHT_SIGN: usize = 31;
/// `transform_skip_flag`: light, colours.
pub(crate) const SKIP: usize = 33;
/// `last_sig_coeff_x_prefix`, eighteen.
pub(crate) const LAST_X: usize = 35;
/// `last_sig_coeff_y_prefix`, eighteen.
pub(crate) const LAST_Y: usize = 53;
/// `coded_sub_block_flag`, four.
pub(crate) const PART_THERE: usize = 71;
/// `sig_coeff_flag`, forty-four.
pub(crate) const THERE: usize = 75;
/// `coeff_abs_level_greater1_flag`, twenty-four.
pub(crate) const ABOVE_ONE: usize = 119;
/// `coeff_abs_level_greater2_flag`, six.
pub(crate) const ABOVE_TWO: usize = 143;
/// From here on: what only blocks have that are made of other pictures.
#[cfg(test)]
pub(crate) const OF_OTHERS: usize = 149;
/// `cu_skip_flag`, three.
pub(crate) const SKIPPED: usize = 149;
/// `pred_mode_flag`.
pub(crate) const OWN: usize = 152;
/// `part_mode` after its first bit, three.
pub(crate) const PART_MORE: usize = 153;
/// `rqt_root_cbf`.
pub(crate) const SOME_THERE: usize = 156;
/// `merge_flag`.
pub(crate) const MERGED: usize = 157;
/// `merge_idx`.
pub(crate) const MERGED_WHICH: usize = 158;
/// `inter_pred_idc`, five.
pub(crate) const LISTS: usize = 159;
/// `ref_idx_l0` and `ref_idx_l1`, two.
pub(crate) const WHICH: usize = 164;
/// `mvp_l0_flag` and `mvp_l1_flag`.
pub(crate) const SECOND_GUESS: usize = 166;
/// `abs_mvd_greater0_flag` and `abs_mvd_greater1_flag`.
pub(crate) const FAR: usize = 167;
/// `explicit_rdpcm_flag`: light, colours.
pub(crate) const SAID_DIFFERENCES: usize = 169;
/// `explicit_rdpcm_dir_flag`: light, colours.
pub(crate) const SAID_DOWN: usize = 171;

/// How likely each value is (twice how unlikely the less likely one is, and which is likelier), and how large numbers were
/// (`StatCoeff`).
#[derive(Clone, Copy)]
pub(crate) struct Codes {
    states: [u8; COUNT],
    pub(crate) sizes: [u8; 4],
}

impl Codes {
    /// §9.3.2.2: `kind` is `initType`.
    pub(crate) fn new(kind: usize, step: i32) -> Self {
        let step = step.clamp(0, 51);
        let start = START.get(kind).unwrap_or(&START[0]);
        let states = start.map(|start| {
            let slope = i32::from(start.wrapping_shr(4)).wrapping_mul(5).wrapping_sub(45);
            let base = i32::from(start & 15).wrapping_mul(8).wrapping_sub(16);
            let v = slope.wrapping_mul(step).wrapping_shr(4).wrapping_add(base).clamp(1, 126);
            let (state, likelier) =
                if v <= 63 { (63i32.wrapping_sub(v), 0) } else { (v.wrapping_sub(64), 1) };
            u8::try_from(state.wrapping_mul(2) | likelier).unwrap_or(0)
        });
        Self { states, sizes: [0; 4] }
    }
}

pub(crate) struct Cabac<'a> {
    data: &'a [u8],
    /// How many bytes were taken.
    at: usize,
    /// `ivlOffset`, with [`Self::have`] bits more below it.
    value: u64,
    have: u32,
    range: u32,
    pub(crate) codes: Codes,
    /// In tests: what answers in the place of the data, and writes that down.
    #[cfg(test)]
    pub(crate) pen: Option<Pen>,
}

/// A [`Cabac`] without what it reads.
#[derive(Clone)]
pub(crate) struct Kept {
    at: usize,
    value: u64,
    have: u32,
    range: u32,
    codes: Codes,
    #[cfg(test)]
    pen: Option<Pen>,
}

/// See [`crate::made`].
#[cfg(test)]
pub(crate) type Pen = std::sync::Arc<std::sync::Mutex<crate::made::Pen>>;

/// A range has so many bits.
const RANGE_BITS: u32 = 9;

impl<'a> Cabac<'a> {
    /// Reads this from its first byte on.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let mut own = Self {
            data,
            at: 0,
            value: 0,
            have: 0,
            range: 0,
            codes: Codes::new(0, 0),
            #[cfg(test)]
            pen: None,
        };
        own.begin(0);
        own
    }

    /// Where it is: with the same data [`Self::again`] goes on from there.
    pub(crate) fn kept(self) -> Kept {
        Kept {
            at: self.at,
            value: self.value,
            have: self.have,
            range: self.range,
            codes: self.codes,
            #[cfg(test)]
            pen: self.pen,
        }
    }

    pub(crate) fn again(data: &'a [u8], own: &Kept) -> Self {
        Self {
            data,
            at: own.at,
            value: own.value,
            have: own.have,
            range: own.range,
            codes: own.codes,
            #[cfg(test)]
            pen: own.pen.clone(),
        }
    }

    /// What is read, from a byte on.
    pub(crate) fn rest(&self, from: usize) -> &'a [u8] {
        self.data.get(from..).unwrap_or_default()
    }

    /// Begins anew at a byte (§9.3.2.6).
    pub(crate) fn begin(&mut self, at: usize) {
        #[cfg(test)]
        if let Some(pen) = &self.pen {
            return pen.lock().unwrap().begin(at);
        }
        (self.at, self.value, self.have, self.range) = (at, 0, 0, 510);
        for _ in 0..4 {
            self.byte();
        }
        self.have = self.have.wrapping_sub(RANGE_BITS);
    }

    fn byte(&mut self) {
        // (After the last there are zeros.)
        let byte = self.data.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        self.value = self.value.wrapping_shl(8) | u64::from(byte);
        self.have = self.have.wrapping_add(8);
    }

    /// There are bits for some values more: for each at most 8, or as many as [`Self::bits`] is asked for.
    #[inline]
    fn fill(&mut self) {
        if self.have >= 24 {
            return;
        }
        if let Some(&next) = self.data.get(self.at..).and_then(|rest| rest.first_chunk::<4>()) {
            self.value = self.value.wrapping_shl(32) | u64::from(u32::from_be_bytes(next));
            self.at = self.at.wrapping_add(4);
            self.have = self.have.wrapping_add(32);
            return;
        }
        while self.have < 24 {
            self.byte();
        }
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        #[cfg(test)]
        if self.pen.is_some() {
            return false;
        }
        self.next_byte() > self.data.len()
    }

    /// The byte after the last bit that was used (§9.3.4.3.5: that bit is the end of what is told so).
    pub(crate) fn next_byte(&self) -> usize {
        #[cfg(test)]
        if let Some(pen) = &self.pen {
            return pen.lock().unwrap().next_byte();
        }
        let have = usize::try_from(self.have / 8).unwrap_or(0);
        self.at.saturating_sub(have)
    }

    /// The next value, by the state that is `which` (§9.3.4.3.2).
    #[inline]
    pub(crate) fn yes(&mut self, which: usize) -> bool {
        let Some(slot) = self.codes.states.get_mut(which) else { return false };
        #[cfg(test)]
        if let Some(pen) = &self.pen {
            return pen.lock().unwrap().yes(slot, which);
        }
        let state = *slot;
        let (unlikely, likelier) = (state.wrapping_shr(1), state & 1);
        let part = usize::try_from(self.range.wrapping_shr(6) & 3).unwrap_or(0);
        let row = LESS.get(usize::from(unlikely)).copied().unwrap_or_default();
        let less = u32::from(row.get(part).copied().unwrap_or(2));
        let more = self.range.wrapping_sub(less);
        let bound = u64::from(more).wrapping_shl(self.have);
        let value = if self.value < bound {
            self.range = more;
            *slot = if unlikely < 62 { state.wrapping_add(2) } else { state };
            likelier
        } else {
            self.value = self.value.wrapping_sub(bound);
            self.range = less;
            let after = AFTER.get(usize::from(unlikely)).copied().unwrap_or(0);
            let other = if unlikely == 0 { likelier ^ 1 } else { likelier };
            *slot = after.wrapping_shl(1) | other;
            likelier ^ 1
        };
        self.grow();
        value == 1
    }

    /// §9.3.4.3.3.
    #[inline]
    fn grow(&mut self) {
        let bits = self.range.leading_zeros().wrapping_sub(32u32.wrapping_sub(RANGE_BITS));
        self.range = self.range.wrapping_shl(bits);
        self.have = self.have.wrapping_sub(bits);
        self.fill();
    }

    /// A value that is as likely as not (§9.3.4.3.4).
    #[inline]
    pub(crate) fn bit(&mut self) -> bool {
        #[cfg(test)]
        if let Some(pen) = &self.pen {
            return pen.lock().unwrap().bit();
        }
        self.have = self.have.wrapping_sub(1);
        let bound = u64::from(self.range).wrapping_shl(self.have);
        let yes = self.value >= bound;
        // (Not by a branch, which could not be foretold.)
        self.value = self.value.wrapping_sub(bound & u64::from(yes).wrapping_neg());
        self.fill();
        yes
    }

    /// Up to 32 of [`Self::bit`].
    pub(crate) fn bits(&mut self, count: u32) -> u32 {
        (0..count).fold(0u32, |v, _| v.wrapping_mul(2) | u32::from(self.bit()))
    }

    /// Whether something ends here (§9.3.4.3.5).
    pub(crate) fn ends(&mut self) -> bool {
        #[cfg(test)]
        if let Some(pen) = &self.pen {
            return pen.lock().unwrap().ends();
        }
        self.range = self.range.wrapping_sub(2);
        if self.value >= u64::from(self.range).wrapping_shl(self.have) {
            return true;
        }
        self.grow();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::Cabac;

    #[test]
    fn it_is_known_when_more_is_read_than_there_is() {
        for len in [2, 3, 9, 40] {
            let data = vec![0x55; len];
            let mut cabac = Cabac::new(&data);
            // (9 bits are taken at first, and one for each of these.)
            for i in 9..=len * 8 {
                assert!(!cabac.is_over(), "{i} of {len} bytes");
                cabac.bit();
            }
            assert!(cabac.is_over(), "{len} bytes");
        }
    }
}
