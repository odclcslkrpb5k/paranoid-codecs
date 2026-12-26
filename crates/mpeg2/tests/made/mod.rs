//! Films out of nothing, with every tool there is: whatever is allowed is drawn by lot, macroblock by macroblock. The codes are
//! those of the decoder's own tables, the other way round: a mistake in them is one that another decoder does not make.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "a test: small numbers, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test takes some of it")]

#[path = "../../src/tables.rs"]
mod tables;

use std::collections::BTreeMap;
use std::sync::OnceLock;
use tables::{
    ADDRESSES, BACKWARD, Code, END, ESCAPE, FAR, FORWARD, INTRA, INTRA_WEIGHTS, KINDS, MOTIONS,
    OTHER_WEIGHTS, PATTERN, PATTERN_CODES, QUANT, SCALES, SIZES_CHROMA, SIZES_LUMA, STEPS_ONE,
    STEPS_ZERO, Steps,
};

/// Numbers drawn by lot, always the same for a seed.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, end: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) % u64::from(end.max(1))) as u32
    }

    pub(crate) fn once_in(&mut self, times: u32) -> bool {
        self.below(times) == 0
    }

    fn within(&mut self, from: i32, to: i32) -> i32 {
        from + self.below((to - from + 1) as u32) as i32
    }
}

#[derive(Default)]
struct Out {
    data: Vec<u8>,
    last: u64,
    bits: u32,
}

impl Out {
    fn put(&mut self, value: u32, bits: u32) {
        self.last = self.last << bits | u64::from(value) & ((1 << bits) - 1);
        self.bits += bits;
        while self.bits >= 8 {
            self.bits -= 8;
            self.data.push((self.last >> self.bits) as u8);
        }
    }

    fn code(&mut self, (value, bits): (u32, u32)) {
        self.put(value, bits);
    }

    fn start(&mut self, kind: u32) {
        if self.bits > 0 {
            self.put(0, 8 - self.bits);
        }
        self.put(1, 24);
        self.put(kind, 8);
    }

    fn weights(&mut self, own: Option<[u8; 64]>) {
        self.put(own.is_some().into(), 1);
        for v in own.into_iter().flatten() {
            self.put(v.into(), 8);
        }
    }
}

struct Codes {
    steps: [BTreeMap<(u8, u8), (u32, u32)>; 2],
}

fn codes() -> &'static Codes {
    static CODES: OnceLock<Codes> = OnceLock::new();
    CODES.get_or_init(|| {
        let turn = |steps: &Steps| {
            let mut all = BTreeMap::new();
            for next in 0..1u32 << 16 {
                let own = steps.get(next << 16);
                if own.run <= ESCAPE {
                    // (Without the sign, where there is one.)
                    let long = u32::from(own.long) - u32::from(own.level > 0);
                    all.insert((own.run, own.level), (next >> (16 - long), long));
                }
            }
            assert_eq!(all.len(), 113);
            all
        };
        Codes { steps: [turn(&STEPS_ZERO), turn(&STEPS_ONE)] }
    })
}

fn code(table: &[Code], value: u8) -> (u32, u32) {
    let at = table.iter().position(|own| own.long > 0 && own.value == value).unwrap();
    let long = u32::from(table[at].long);
    ((at >> (table.len().ilog2() - long)) as u32, long)
}

/// What a film is to be like. What is not said is drawn by lot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    pub(crate) is_two: bool,
    pub(crate) size: (u32, u32),
    /// 1 for 4:2:0, 2 for 4:2:2, 3 for 4:4:4.
    pub(crate) chroma: u32,
    pub(crate) is_progressive: bool,
    /// Of so many frames one is of two pictures, one of each field; 0 for none.
    pub(crate) fields: u32,
    /// The frames as they are stored: I, P, B and D.
    pub(crate) kinds: &'static str,
    /// Of so many macroblocks about one is left out.
    pub(crate) skips: u32,
    /// How large its numbers may become: more than 2047 are cut off, which not every decoder does.
    pub(crate) most: i32,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            seed: 1,
            is_two: true,
            size: (96, 64),
            chroma: 1,
            is_progressive: false,
            fields: 3,
            kinds: "IPBBPBBIBBPB",
            skips: 5,
            most: 2047,
        }
    }
}

/// Where each frame of a film is shown, by its place in what is stored.
pub(crate) fn turns(kinds: &str) -> Vec<usize> {
    let mut order = Vec::new();
    let mut late = None;
    for (at, kind) in kinds.chars().enumerate() {
        if kind == 'B' {
            order.push(at);
        } else {
            order.extend(late.replace(at));
        }
    }
    order.extend(late);
    let mut turns = vec![0; order.len()];
    for (turn, at) in order.into_iter().enumerate() {
        turns[at] = turn;
    }
    turns
}

/// What is said of a picture before its slices.
struct Head {
    kind: char,
    /// 1 for the upper field, 2 for the lower, 3 for both.
    lines: u32,
    reach: [[u32; 2]; 2],
    whole: [bool; 2],
    coarse: u32,
    no_fields: bool,
    spare: bool,
    scales: usize,
    codes: usize,
    weights: [[u8; 64]; 4],
}

struct Slice<'a> {
    asked: Asked,
    head: &'a Head,
    lot: &'a mut Lot,
    out: &'a mut Out,
    /// Macroblocks in a row, and rows.
    across: i32,
    down: i32,
    scale: i32,
    firsts: [i32; 3],
    last: [[[i32; 2]; 2]; 2],
    had: [bool; 2],
}

/// Its samples, one after the other: each a frame or two fields.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut lot = Lot::new(asked.seed);
    let turns = turns(asked.kinds);
    let mut weights = [INTRA_WEIGHTS, OTHER_WEIGHTS, INTRA_WEIGHTS, OTHER_WEIGHTS];
    let mut all = Vec::new();
    for (at, kind) in asked.kinds.chars().enumerate() {
        let mut out = Out::default();
        if at == 0 || kind == 'I' && lot.once_in(2) {
            sequence(&mut out, asked, &mut lot, &mut weights);
            if at == 0 {
                out.start(0xB8);
                out.put(1 << 12, 25);
                out.put(0, 2);
            }
        }
        let is_pair = asked.fields > 0 && lot.once_in(asked.fields);
        let first = 1 + lot.below(2);
        for lines in if is_pair { vec![first, 3 - first] } else { vec![3] } {
            // (The second field of one that is made of nothing else can be made of the first.)
            let is_second = is_pair && lines != first;
            let kind =
                if kind == 'I' && is_second && at > 0 && lot.once_in(2) { 'P' } else { kind };
            let head = picture(&mut out, asked, &mut lot, (kind, lines, turns[at]), &mut weights);
            slices(&mut out, asked, &mut lot, &head);
        }
        out.start(0xB2);
        out.data.truncate(out.data.len() - 4);
        all.push(out.data);
    }
    all
}

fn drawn(lot: &mut Lot) -> [u8; 64] {
    let most = 17 + lot.below(160);
    std::array::from_fn(|i| if i == 0 { 8 } else { 8 + lot.below(most) as u8 })
}

fn sequence(out: &mut Out, asked: Asked, lot: &mut Lot, weights: &mut [[u8; 64]; 4]) {
    let (width, height) = asked.size;
    out.start(0xB3);
    out.put(width & 0xFFF, 12);
    out.put(height & 0xFFF, 12);
    out.put(1, 4);
    out.put(3, 4);
    out.put(0x3FFFF, 18);
    out.put(1, 1);
    out.put(20, 10);
    out.put(0, 1);
    *weights = [INTRA_WEIGHTS, OTHER_WEIGHTS, INTRA_WEIGHTS, OTHER_WEIGHTS];
    for which in 0..2 {
        let own = lot.once_in(3).then(|| drawn(lot));
        out.weights(own);
        if let Some(own) = own {
            (weights[which], weights[which + 2]) = (own, own);
        }
    }
    if asked.is_two {
        out.start(0xB5);
        out.put(1, 4);
        out.put(0x48, 8);
        out.put(asked.is_progressive.into(), 1);
        out.put(asked.chroma, 2);
        out.put(width >> 12, 2);
        out.put(height >> 12, 2);
        out.put(0, 12);
        out.put(1, 1);
        out.put(0, 8 + 1 + 2 + 5);
    }
}

fn picture(
    out: &mut Out,
    asked: Asked,
    lot: &mut Lot,
    (kind, lines, turn): (char, u32, usize),
    weights: &mut [[u8; 64]; 4],
) -> Head {
    let ways = match kind {
        'P' => 1,
        'B' => 2,
        _ => 0,
    };
    let mut head = Head {
        kind,
        lines,
        reach: [[0; 2]; 2],
        whole: [false; 2],
        coarse: 3,
        no_fields: true,
        spare: false,
        scales: 0,
        codes: 0,
        weights: *weights,
    };
    out.start(0);
    out.put(turn as u32, 10);
    out.put("IPBD".find(kind).unwrap() as u32 + 1, 3);
    out.put(0xFFFF, 16);
    for way in 0..ways {
        if asked.is_two {
            out.put(7, 4);
        } else {
            head.whole[way] = lot.once_in(3);
            head.reach[way] = [1 + lot.below(5); 2];
            out.put(head.whole[way].into(), 1);
            out.put(head.reach[way][0], 3);
        }
    }
    if lot.once_in(3) {
        // (Something for later standards.)
        out.put(0x1FF, 9);
    }
    out.put(0, 1);
    if !asked.is_two {
        return head;
    }
    head.spare = lot.once_in(3);
    let is_still = asked.is_progressive || lines == 3 && lot.once_in(3);
    head.no_fields = lines == 3 && (is_still || lot.once_in(4));
    head.coarse = lot.below(4);
    (head.scales, head.codes) = (lot.below(2) as usize, lot.below(2) as usize);
    out.start(0xB5);
    out.put(8, 4);
    for way in 0..2 {
        let is_used = way < ways || way == 0 && head.spare;
        head.reach[way] = if is_used { [1 + lot.below(6), 1 + lot.below(5)] } else { [15; 2] };
        out.put(head.reach[way][0], 4);
        out.put(head.reach[way][1], 4);
    }
    out.put(3 - head.coarse, 2);
    out.put(lines, 2);
    // (Of two fields neither is said to be the first.)
    out.put((lines == 3 && !asked.is_progressive && lot.once_in(2)).into(), 1);
    out.put(head.no_fields.into(), 1);
    out.put(head.spare.into(), 1);
    out.put(head.scales as u32, 1);
    out.put(head.codes as u32, 1);
    out.put(lot.below(2), 1);
    out.put(0, 1);
    out.put(is_still.into(), 1);
    out.put(is_still.into(), 1);
    out.put(0, 1);
    if lot.once_in(3) {
        out.start(0xB5);
        out.put(3, 4);
        for which in 0..4 {
            // (Those of colour only where it is not of a quarter.)
            let own = (which < 2 || asked.chroma > 1) && lot.once_in(2);
            let own = own.then(|| drawn(lot));
            out.weights(own);
            if let Some(own) = own {
                weights[which] = own;
                if which < 2 {
                    weights[which + 2] = own;
                }
            }
        }
        head.weights = *weights;
    }
    head
}

fn slices(out: &mut Out, asked: Asked, lot: &mut Lot, head: &Head) {
    let across = asked.size.0.div_ceil(16) as i32;
    let mut down = asked.size.1.div_ceil(16) as i32;
    if asked.is_two && !asked.is_progressive {
        down += down % 2;
    }
    if head.lines != 3 {
        down /= 2;
    }
    let mut at = 0;
    while at < across * down {
        // (In MPEG-1 one can go on in the next row.)
        let rest = if asked.is_two { across - at % across } else { across * down - at };
        let count = if lot.once_in(2) { rest } else { lot.within(1, rest) };
        let row = at / across;
        out.start((row as u32 & 127) + 1);
        if asked.is_two && asked.size.1 > 2800 {
            out.put(row as u32 >> 7, 3);
        }
        let mut own = Slice {
            asked,
            head,
            lot,
            out,
            across,
            down,
            scale: 0,
            firsts: [0; 3],
            last: [[[0; 2]; 2]; 2],
            had: [false; 2],
        };
        own.scale();
        if own.lot.once_in(4) {
            own.out.put(0x1FF, 9);
        }
        own.out.put(0, 1);
        own.firsts = [128 << (3 - head.coarse); 3];
        let mut far = at % across;
        for i in 0..count {
            let is_edge = i == 0 || i == count - 1;
            if !is_edge && own.skips(at + i) {
                far += 1;
                continue;
            }
            if !asked.is_two && own.lot.once_in(9) {
                own.out.put(0b1111, 11);
            }
            while far >= 33 {
                own.out.code(code(&ADDRESSES, FAR));
                far -= 33;
            }
            own.out.code(code(&ADDRESSES, far as u8 + 1));
            far = 0;
            own.macroblock(at + i);
        }
        at += count;
    }
}

impl Slice<'_> {
    fn scale(&mut self) {
        // (Small ones mostly, as they leave more to see.)
        let most = if self.lot.once_in(3) { 31 } else { 8 };
        let own = 1 + self.lot.below(most);
        self.out.put(own, 5);
        self.scale = SCALES[self.head.scales][own as usize].into();
    }

    /// Leaves a macroblock out, if it can be and the lot says so.
    fn skips(&mut self, at: i32) -> bool {
        let kind = self.head.kind;
        if !matches!(kind, 'P' | 'B') || !self.lot.once_in(self.asked.skips) {
            return false;
        }
        if kind == 'P' {
            self.last = [[[0; 2]; 2]; 2];
        } else {
            let fits =
                |dir: usize| !self.had[dir] || self.fits(at, 0, false, dir, self.last[0][dir]);
            // (Those of whole samples `FFmpeg` takes for half as large where they are repeated, which is not what is meant.)
            let is_whole = (0..2).any(|dir| self.had[dir] && self.head.whole[dir]);
            if self.had == [false; 2] || is_whole || !fits(0) || !fits(1) {
                return false;
            }
        }
        self.firsts = [128 << (3 - self.head.coarse); 3];
        true
    }

    /// Whether a motion stays in the picture it is of. (`is_half`: of eight lines, of one field or half of one.)
    fn fits(&self, at: i32, half: i32, is_half: bool, dir: usize, [x, y]: [i32; 2]) -> bool {
        let (col, row) = (at % self.across, at / self.across);
        let by = if self.head.whole[dir] { 2 } else { 1 };
        let (mut top, mut lines, mut down) = (row * 32, 32, self.down * 32);
        if is_half {
            lines = 16;
            if self.head.lines == 3 {
                (top, down) = (top / 2, down / 2);
            } else {
                top += half * 16;
            }
        }
        let (left, top) = (col * 32 + x * by, top + y * by);
        left >= 0 && left + 32 <= self.across * 32 && top >= 0 && top + lines <= down
    }

    fn macroblock(&mut self, at: i32) {
        let head = self.head;
        let table = match head.kind {
            'P' => 1,
            'B' => 2,
            _ => 0,
        };
        let is_frame = head.lines == 3;
        let mut kinds: Vec<u8> =
            KINDS[table].iter().filter(|own| own.long > 0).map(|own| own.value).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let kind = kinds[self.lot.below(kinds.len() as u32) as usize];
        self.out.code(code(&KINDS[table], kind));
        let is = |what: u8| kind & what != 0;
        let has = [is(FORWARD), is(BACKWARD)];
        // 1 for all, 2 for halves, 3 for one made of the other.
        let mut way = 1;
        if has != [false; 2] && !(is_frame && head.no_fields) {
            way = 1 + self.lot.below(if head.kind == 'P' { 3 } else { 2 });
            // (Where the other motion would lead out of the picture.)
            if way == 3 && self.dual(at, [0; 2]).is_none() {
                way = 1;
            }
            let own = if way == 3 || is_frame { [2, 1, 3][way as usize - 1] } else { way };
            self.out.put(own, 2);
        }
        if is_frame && !head.no_fields && is(INTRA | PATTERN) {
            let by_field = self.lot.below(2);
            self.out.put(by_field, 1);
        }
        if is(QUANT) {
            self.scale();
        }
        if is(INTRA) {
            if head.spare {
                self.moves(at, 1, [true, false]);
                self.out.put(1, 1);
            } else {
                self.last = [[[0; 2]; 2]; 2];
            }
            self.had = [false; 2];
        } else {
            self.firsts = [128 << (3 - head.coarse); 3];
            if has == [false; 2] {
                self.last = [[[0; 2]; 2]; 2];
            } else {
                self.moves(at, way, has);
                self.had = has;
            }
        }
        let count = [6, 8, 12][self.asked.chroma as usize - 1];
        let mut which = 0xFFF;
        if is(PATTERN) {
            let least = u32::from(self.asked.chroma == 1);
            let own = least + self.lot.below(64 - least);
            self.out.code(code(&PATTERN_CODES, own as u8));
            let more = count - 6;
            let rest = self.lot.below(1 << more).max(u32::from(own == 0));
            self.out.put(rest, more);
            which = own << 6 | rest << (6 - more);
        } else if !is(INTRA) {
            which = 0;
        }
        for i in 0..count {
            if which >> (11 - i) & 1 == 1 {
                self.block(if i < 4 { 0 } else { 1 + (i as usize & 1) }, is(INTRA));
            }
        }
        if head.kind == 'D' {
            self.out.put(1, 1);
        }
    }

    fn moves(&mut self, at: i32, way: u32, has: [bool; 2]) {
        let is_frame = self.head.lines == 3;
        let halves = if way == 2 { 2 } else { 1 };
        for dir in (0..2).filter(|dir| has[*dir]) {
            for half in 0..halves {
                if way == 2 || way == 1 && !is_frame {
                    let own = self.lot.below(2);
                    self.out.put(own, 1);
                }
                let own = self.wanted(at, half, way, dir);
                for (axis, own) in own.into_iter().enumerate() {
                    self.vector((half as usize, dir, axis), way, own);
                }
            }
            if halves == 1 {
                self.last[1][dir] = self.last[0][dir];
            }
        }
    }

    /// Some motion that is allowed.
    fn wanted(&mut self, at: i32, half: i32, way: u32, dir: usize) -> [i32; 2] {
        let is_half = way == 2 || way == 3 && self.head.lines == 3;
        for _ in 0..30 {
            let own = self.head.reach[dir].map(|reach| {
                let most = (16 << (reach - 1)).min(if self.lot.once_in(2) { 12 } else { 200 });
                self.lot.within(-most, most - 1)
            });
            // (Those of fields in frames have half the reach: §7.6.3.2.)
            let most = 8 << (self.head.reach[dir][1] - 1);
            let is_far = self.head.lines == 3 && way != 1 && !(-most..most).contains(&own[1]);
            let fits = !is_far && self.fits(at, half, is_half, dir, own);
            if fits && (way != 3 || self.dual(at, own).is_some()) {
                return own;
            }
        }
        [0; 2]
    }

    /// A motion of which another can be made: up to half as large again, and a little more.
    fn dual(&self, at: i32, own: [i32; 2]) -> Option<[i32; 2]> {
        let is_half = self.head.lines == 3;
        let ends = own.map(|v| [v.min(v * 3 / 2) - 3, v.max(v * 3 / 2) + 3]);
        let ends = [[ends[0][0], ends[1][0]], [ends[0][1], ends[1][1]]];
        ends.into_iter().all(|own| self.fits(at, 0, is_half, 0, own)).then_some(own)
    }

    fn vector(&mut self, (half, dir, axis): (usize, usize, usize), way: u32, wanted: i32) {
        let halve = i32::from(self.head.lines == 3 && way != 1 && axis == 1);
        let bits = self.head.reach[dir][axis] - 1;
        let last = &mut self.last[half][dir][axis];
        let most = 16 << bits;
        let change = (wanted - (*last >> halve) + most).rem_euclid(2 * most) - most;
        *last = wanted << halve;
        if change == 0 {
            self.out.code(code(&MOTIONS, 0));
        } else {
            let size = change.unsigned_abs() - 1;
            self.out.code(code(&MOTIONS, (size >> bits) as u8 + 1));
            self.out.put((change < 0).into(), 1);
            self.out.put(size, bits);
        }
        if way == 3 {
            let own = [(0, 1), (2, 2), (3, 2)][self.lot.below(3) as usize];
            self.out.code(own);
        }
    }

    fn block(&mut self, plane: usize, is_alone: bool) {
        let head = self.head;
        let weights = head.weights[usize::from(!is_alone) + if plane > 0 { 2 } else { 0 }];
        let mut n = 0;
        if is_alone {
            let most = (256 << (3 - head.coarse)) - 1;
            let own = if self.lot.once_in(4) { self.lot.within(0, most) } else { most / 2 };
            let change = own - self.firsts[plane];
            self.firsts[plane] = own;
            let bits = 32 - change.unsigned_abs().leading_zeros();
            let table: &[Code] = if plane == 0 { &SIZES_LUMA } else { &SIZES_CHROMA };
            self.out.code(code(table, bits as u8));
            let own = if change < 0 { change - 1 } else { change };
            self.out.put(own as u32, bits);
            n = 1;
            if head.kind == 'D' {
                return;
            }
        }
        let steps = &codes().steps[if is_alone { head.codes } else { 0 }];
        let mut count = 0;
        let many = 1 + self.lot.below(if self.lot.0 >> 60 == 0 { 64 } else { 6 });
        while count < many {
            let run = if self.lot.once_in(3) { self.lot.below(20) } else { self.lot.below(3) };
            if n + run > 63 {
                break;
            }
            // How large it can be: as weights are in another order than numbers, for the largest of them.
            let heavy = i32::from(*weights.iter().max().unwrap());
            let own = (self.asked.most * 16 / (heavy * self.scale) - 1).max(1);
            let own = own.min(if self.asked.is_two { 2047 } else { 255 });
            let own = own.min(if self.lot.once_in(4) { 2047 } else { 6 });
            let level = 1 + self.lot.below(own as u32);
            let is_less = self.lot.once_in(2);
            let short = steps.get(&(run as u8, level.min(255) as u8)).filter(|_| level < 256);
            if n == 0 && !is_alone && run == 0 && level == 1 {
                self.out.put(1, 1);
                self.out.put(is_less.into(), 1);
            } else if let Some(short) = short.filter(|_| !self.lot.once_in(8)) {
                self.out.code(*short);
                self.out.put(is_less.into(), 1);
            } else {
                self.out.code(steps[&(ESCAPE, 0)]);
                self.out.put(run, 6);
                let own = if is_less { -(level as i32) } else { level as i32 };
                if self.asked.is_two {
                    self.out.put(own as u32, 12);
                } else if level < 128 {
                    self.out.put(own as u32, 8);
                } else {
                    self.out.put(if is_less { 0x80 } else { 0 }, 8);
                    self.out.put(own as u32, 8);
                }
            }
            n += run + 1;
            count += 1;
        }
        if n == 0 {
            self.out.put(0b10, 2);
        }
        self.out.code(steps[&(END, 0)]);
    }
}

/// A film of frames, cut into its samples.
pub(crate) fn cut(data: &[u8]) -> Vec<Vec<u8>> {
    let mut cuts = Vec::new();
    let mut had = true;
    for (at, own) in data.windows(4).enumerate().filter(|own| own.1[..3] == [0, 0, 1]) {
        let is_slice = (1..=0xAF).contains(&own[3]);
        if had && !is_slice {
            cuts.push(at);
        }
        had = is_slice;
    }
    cuts.push(data.len());
    let all = cuts.windows(2).map(|own| data[own[0]..own[1]].to_vec());
    all.filter(|own| own.windows(4).any(|own| own == [0, 0, 1, 0])).collect()
}

/// What a sample's picture is made of: I, P, B or D.
pub(crate) fn kind(sample: &[u8]) -> char {
    let at = sample.windows(4).position(|own| own == [0, 0, 1, 0]).unwrap();
    char::from(b" IPBD"[usize::from(sample[at + 5] >> 3 & 7)])
}
