#!/usr/bin/env python3
"""crates/av1/src/tables/: the constant tables of the AV1 specification, from its text (pdftotext -layout).

  gen.py SPEC.txt OUTDIR
Not run by the gate: the specification does not change. Names are the specification's, in Rust's way.
"""
import re, sys
text = open(sys.argv[1], errors='replace').read().split('\n')
text = '\n'.join(l for l in text if not re.search(r'AV1 Bitstream & Decoding Process|^\f?\s*Section: ', l))
names = {}
def order(prefix, words, start=0):
    for i, w in enumerate(words.split(), start): names[prefix + w] = i
order('BLOCK_', '4X4 4X8 8X4 8X8 8X16 16X8 16X16 16X32 32X16 32X32 32X64 64X32 64X64 64X128 128X64 128X128 4X16 16X4 8X32 32X8 16X64 64X16 INVALID')
order('TX_', '4X4 8X8 16X16 32X32 64X64 4X8 8X4 8X16 16X8 16X32 32X16 32X64 64X32 4X16 16X4 8X32 32X8 16X64 64X16')
order('', 'DCT_DCT ADST_DCT DCT_ADST ADST_ADST FLIPADST_DCT DCT_FLIPADST FLIPADST_FLIPADST ADST_FLIPADST FLIPADST_ADST IDTX V_DCT H_DCT V_ADST H_ADST V_FLIPADST H_FLIPADST')
order('', 'DC_PRED V_PRED H_PRED D45_PRED D135_PRED D113_PRED D157_PRED D203_PRED D67_PRED SMOOTH_PRED SMOOTH_V_PRED SMOOTH_H_PRED PAETH_PRED UV_CFL_PRED')
names['SIG_COEF_CONTEXTS_2D'] = 26
names['MAX_FRAME_DISTANCE'] = 31
order('WEDGE_', 'HORIZONTAL VERTICAL OBLIQUE27 OBLIQUE63 OBLIQUE117 OBLIQUE153')
def table(name):
    m = re.search(r'^\s*' + name + r'((?:\s*\[[^\]]*\])+)\s*=\s*\{', text, re.M)
    i = m.end() - 1; d = 0; j = i
    while True:
        d += (text[j] == '{') - (text[j] == '}')
        if d == 0: break
        j += 1
    s = re.sub(r'/\*.*?\*/|//[^\n]*', '', text[i:j + 1], flags=re.S)
    # (Some lines lack the comma at their end.)
    s = re.sub(r'([\w}])[ \t]*\n\s*([\w{-])', r'\1,\n\2', s)
    s = re.sub(r'[A-Za-z_]\w*', lambda m: str(names[m[0]]), s).replace('{', '[').replace('}', ']')
    return eval(s)
def dims(v):
    d = []
    while isinstance(v, list): d.append(len(v)); v = v[0]
    return d
def flat(v): return [x for y in v for x in flat(y)] if isinstance(v, list) else [v]
def kind(v, t):
    for d in reversed(dims(v)): t = f'[{t}; {d}]'
    return t
def put(v): return '[' + ', '.join(put(x) for x in v) + ']' if isinstance(v, list) else str(v)
def const(name, v, t, why):
    assert all(len(flat(x)) == len(flat(v[0])) for x in v), name
    return f'/// {why}\npub(crate) const {name}: {kind(v, t)} = {put(v)};\n'
def static(name, v, t, why): return const(name, v, t, why).replace('pub(crate) const', 'pub(crate) static')

codes = '''//! How likely each value is at first (§9.4), made from the specification by tools/reference/av1-tables.py.
//!
//! Of each: that it is this value or one before it, of 32768; and at last how often it was read.

'''
fields = [  # field, table, what it is
 ('y_mode', 'Intra_Frame_Y_Mode', 'How light is predicted, by how it is above and before'),
 ('uv_mode_plain', 'Uv_Mode_Cfl_Not_Allowed', 'How colours are predicted, by how light is'),
 ('uv_mode', 'Uv_Mode_Cfl_Allowed', 'The same where they may be from light'),
 ('angle', 'Angle_Delta', 'How far a direction is from its mode'),
 ('copied', 'Intrabc', 'Whether a block is copied from the frame itself'),
 ('split8', 'Partition_W8', 'How a square of 8 is split'), ('split16', 'Partition_W16', 'Of 16'), ('split32', 'Partition_W32', 'Of 32'),
 ('split64', 'Partition_W64', 'Of 64'), ('split128', 'Partition_W128', 'Of 128'),
 ('depth8', 'Tx_8x8', 'How often a transform is split, of 8'), ('depth16', 'Tx_16x16', 'Of 16'), ('depth32', 'Tx_32x32', 'Of 32'), ('depth64', 'Tx_64x64', 'Of 64'),
 ('transform_split', 'Txfm_Split', 'Whether a transform of a copied block is split'),
 ('filter_mode', 'Filter_Intra_Mode', 'Which filter predicts'), ('filtered', 'Filter_Intra', 'Whether one does, by size'),
 ('segment', 'Segment_Id', 'Which segment a block is of'), ('skip', 'Skip', 'Whether nothing is left after prediction'),
 ('palette_y_size', 'Palette_Y_Size', 'How many colours a palette has'), ('palette_uv_size', 'Palette_Uv_Size', 'The same of the two colours'),
 ('palette_y_mode', 'Palette_Y_Mode', 'Whether there is a palette'), ('palette_uv_mode', 'Palette_Uv_Mode', 'The same of the two colours'),
 ('delta_q', 'Delta_Q', 'How much the step changes'), ('delta_lf', 'Delta_Lf', 'How much a level of the filter does'),
 ('kind_set1', 'Intra_Tx_Type_Set1', 'Kinds of transform, of seven'), ('kind_set2', 'Intra_Tx_Type_Set2', 'Of five'),
 ('copied_set1', 'Inter_Tx_Type_Set1', 'Of a copied block, of sixteen'), ('copied_set2', 'Inter_Tx_Type_Set2', 'Of twelve'), ('copied_set3', 'Inter_Tx_Type_Set3', 'Of two'),
 ('cfl_sign', 'Cfl_Sign', 'Signs of how much of light is in the two colours'), ('cfl_alpha', 'Cfl_Alpha', 'How much'),
 ('wiener', 'Use_Wiener', 'Whether a square is mended so'), ('guided', 'Use_Sgrproj', 'And so'), ('mending', 'Restoration_Type', 'How it is'),
 ('y_mode_between', 'Y_Mode', 'How light is predicted in a frame that uses others, by how large the block is'),
 ('segment_kept', 'Segment_Id_Predicted', 'Whether a block is of the segment that was there before'),
 ('skip_mode', 'Skip_Mode', 'Whether a block is just the mean of the two nearest frames'),
 ('inter', 'Is_Inter', 'Whether a block is from other frames'),
 ('two', 'Comp_Mode', 'Whether it is from two'), ('two_ways', 'Comp_Ref_Type', 'Whether those are one before and one after'),
 ('one_way', 'Uni_Comp_Ref', 'Which two on one side'), ('first_of_two', 'Comp_Ref', 'Which is the first of two'),
 ('second_of_two', 'Comp_Bwd_Ref', 'Which is the second'), ('one', 'Single_Ref', 'Which is the only one'),
 ('new_mv', 'New_Mv', 'Whether a vector is not one of those near'), ('zero_mv', 'Zero_Mv', 'Whether it is not that of the frame'),
 ('ref_mv', 'Ref_Mv', 'Whether it is not the nearest'), ('further', 'Drl_Mode', 'Whether it is one further on'),
 ('two_mode', 'Compound_Mode', 'How both vectors are said'), ('interp', 'Interp_Filter', 'Which filter makes samples between samples'),
 ('motion_mode', 'Motion_Mode', 'Whether neighbours\' vectors or a warp count too'), ('obmc', 'Use_Obmc', 'Whether neighbours\' vectors do'),
 ('with_intra', 'Inter_Intra', 'Whether a block is mixed with one predicted from its own frame'), ('with_intra_mode', 'Inter_Intra_Mode', 'How that is predicted'),
 ('with_intra_wedge', 'Wedge_Inter_Intra', 'Whether a wedge parts them'), ('wedge', 'Wedge_Index', 'Which wedge'),
 ('masked', 'Comp_Group_Idx', 'Whether two are mixed by a mask'), ('plain_mean', 'Compound_Idx', 'Whether they are mixed evenly'),
 ('mask', 'Compound_Type', 'Whether the mask is not a wedge'),
 ('mv_joint', 'Mv_Joint', 'Which parts of a vector are not 0'), ('mv_class', 'Mv_Class', 'How long a part is'),
 ('mv_sign', 'Mv_Sign', 'Which way it goes'), ('mv_class0', 'Mv_Class0_Bit', 'Its bit when it is short'), ('mv_bits', 'Mv_Bit', 'Its bits'),
 ('mv_class0_part', 'Mv_Class0_Fr', 'Quarters of a sample when it is short'), ('mv_part', 'Mv_Fr', 'The same when it is not'),
 ('mv_class0_fine', 'Mv_Class0_Hp', 'An eighth when it is short'), ('mv_fine', 'Mv_Hp', 'The same when it is not'),
]
coefs = [('all_zero', 'Txb_Skip', 'Whether a transform has nothing'), ('end16', 'Eob_Pt_16', 'About where the last number is, of 16'), ('end32', 'Eob_Pt_32', 'Of 32'),
 ('end64', 'Eob_Pt_64', 'Of 64'), ('end128', 'Eob_Pt_128', 'Of 128'), ('end256', 'Eob_Pt_256', 'Of 256'), ('end512', 'Eob_Pt_512', 'Of 512'),
 ('end1024', 'Eob_Pt_1024', 'Of 1024'), ('end_more', 'Eob_Extra', 'Whether it is in the second half of those'), ('first_sign', 'Dc_Sign', 'The sign of the first'),
 ('base_end', 'Coeff_Base_Eob', 'The last number, up to 3'), ('base', 'Coeff_Base', 'Any other, up to 3'), ('more', 'Coeff_Br', 'How much more it is, up to 3')]
struct = ''; init = ''; vstruct = ''; vinit = ''; vall = ''; every = ''
for f, t, why in fields:
    v = table(f'Default_{t}_Cdf')
    if f in ('mv_sign', 'mv_class0', 'mv_bits', 'mv_class0_fine', 'mv_fine'): v = [v, v]  # down and across, each by itself
    if f.startswith('mv_'):
        codes += static(f.upper(), v, 'u16', why + '.'); vstruct += f'    pub(crate) {f[3:]}: {kind(v, "u16")},\n'; vinit += f'            {f[3:]}: {f.upper()},\n'; vall += f'        self.{f[3:]}.restart();\n'; continue
    codes += static(f.upper(), v, 'u16', why + '.'); struct +=  f'    pub(crate) {f}: {kind(v, "u16")},\n'; init += f'            {f}: {f.upper()},\n'; every += f'        self.{f}.restart();\n'
for f, t, why in coefs:
    v = table(f'Default_{t}_Cdf')
    codes += static(f.upper(), v, 'u16', why + '; by how fine the steps are.'); struct += f'    pub(crate) {f}: {kind(v[0], "u16")},\n'; init += f'            {f}: {f.upper()}[which],\n'; every += f'        self.{f}.restart();\n'
for n in range(2, 9):
    pass
pal = [[table(f'Default_Palette_Size_{n}_{p}_Color_Cdf') for n in range(2, 9)] for p in ('Y', 'Uv')]
pal = [[[row[:-1] + [row[-1]] + [0] * (9 - len(row)) for row in t] for t in p] for p in pal]
codes += static('PALETTE_INDEX', pal, 'u16', 'Which colour of a palette of 2 to 8: of light, and of the two colours. (Each is filled up with 0.)')
struct += f'    pub(crate) palette_index: {kind(pal, "u16")},\n'; init += '            palette_index: PALETTE_INDEX,\n'
codes += f'''/// Those of vectors.
#[derive(Clone)]
pub(crate) struct VectorCodes {{
{vstruct}}}

impl VectorCodes {{
    fn new() -> Self {{
        Self {{
{vinit}        }}
    }}

    fn restart(&mut self) {{
{vall}    }}
}}

/// Codes whose values are to be counted anew.
trait Counted {{
    fn restart(&mut self);
}}

impl<const N: usize> Counted for [u16; N] {{
    fn restart(&mut self) {{
        if let Some(last) = self.last_mut() {{
            *last = 0;
        }}
    }}
}}

impl<T: Counted, const N: usize> Counted for [T; N] {{
    fn restart(&mut self) {{
        self.iter_mut().for_each(T::restart);
    }}
}}

/// All of them, as a tile has them while it is read.
#[derive(Clone)]
pub(crate) struct Codes {{
{struct}    /// Of vectors to other frames, and of those within the frame.
    pub(crate) vectors: VectorCodes,
    pub(crate) copies: VectorCodes,
    /// Of each of four levels by itself.
    pub(crate) delta_lf_each: [[u16; 5]; 4],
}}

impl Codes {{
    /// As they are at first; `which` is of four, by how fine the steps are.
    #[expect(clippy::indexing_slicing, reason = "less than 4")]
    pub(crate) fn new(step: u8) -> Self {{
        let which = match step {{
            0..=20 => 0,
            21..=60 => 1,
            61..=120 => 2,
            _ => 3,
        }};
        Self {{
{init}            vectors: VectorCodes::new(),
            copies: VectorCodes::new(),
            delta_lf_each: [DELTA_LF; 4],
        }}
    }}

    /// As another frame begins with them (`load_cdfs`): how often each was read is forgotten.
    pub(crate) fn restart(&mut self) {{
{every}        self.vectors.restart();
        self.copies.restart();
        self.delta_lf_each.restart();
        // (Those of palettes are filled up: how often one of `n` colours was read is after the `n`th.)
        for sizes in &mut self.palette_index {{
            for (codes, count) in sizes.iter_mut().zip(2usize..) {{
                for own in codes {{
                    if let Some(slot) = own.get_mut(count) {{
                        *slot = 0;
                    }}
                }}
            }}
        }}
    }}
}}
'''
open(sys.argv[2] + '/codes.rs', 'w').write(codes)

rest = '''//! Tables of the specification (§9 and others), made from it by tools/reference/av1-tables.py.

'''
for name, t, why in [
 ('Subpel_Filters', 'i16', 'Six filters between two samples, for each sixteenth.'), ('Warped_Filters', 'i8', 'Filters for warps, for each 64th from one before to one after.'),
 ('Div_Lut', 'u16', '2^14 by 1 and so many 256ths.'), ('Obmc_Mask_2', 'u8', 'How much a block counts near its edge, of 64.'), ('Obmc_Mask_4', 'u8', 'The same.'), ('Obmc_Mask_8', 'u8', 'The same.'),
 ('Obmc_Mask_16', 'u8', 'The same.'), ('Obmc_Mask_32', 'u8', 'The same.'), ('Ii_Weights_1d', 'u8', 'How much what is predicted from the frame itself counts, of 64, by how far it is.'),
 ('Wedge_Master_Oblique_Odd', 'u8', 'Across a steep wedge, in odd rows.'), ('Wedge_Master_Oblique_Even', 'u8', 'In even rows.'), ('Wedge_Master_Vertical', 'u8', 'Across one straight down.'),
 ('Wedge_Codebook', 'u8', 'Of high, wide and square blocks each wedge: its direction, and where its middle is, in eighths.'),
 ('Quant_Dist_Weight', 'u8', 'How far two frames are, against each other.'), ('Quant_Dist_Lookup', 'u8', 'How much they count then, of 16.'),
 ('Size_Group', 'u8', 'Blocks of about the same size.'), ('Wedge_Bits', 'u8', 'How many bits say which wedge: 0 where there are none.'),
 ('Compound_Mode_Ctx_Map', 'u8', 'Which code says how two vectors are said.'), ('Div_Mult', 'u16', 'A share of 2^14.'),
 ('Partition_Subsize', 'u8', 'How large blocks are, by how a square is split and how large it is. (22: there are none.)'),
 ('Subsampled_Size', 'u8', 'How large a block is in colours that have half the columns, half the rows, or both.'),
 ('Max_Tx_Size_Rect', 'u8', 'The largest transform a block may have.'), ('Max_Tx_Depth', 'u8', 'How often that may be split to be 4 by 4.'),
 ('Split_Tx_Size', 'u8', 'A transform that is split.'), ('Mode_To_Txfm', 'u8', 'The kind of transform that goes with a prediction.'),
 ('Tx_Type_In_Set_Intra', 'u8', 'Whether a kind of transform is in a set.'), ('Tx_Type_In_Set_Inter', 'u8', 'The same for copied blocks.'),
 ('Tx_Type_Intra_Inv_Set1', 'u8', 'The kinds of the first set.'), ('Tx_Type_Intra_Inv_Set2', 'u8', 'Of the second.'),
 ('Tx_Type_Inter_Inv_Set1', 'u8', 'The kinds of the first set of copied blocks.'), ('Tx_Type_Inter_Inv_Set2', 'u8', 'Of the second.'), ('Tx_Type_Inter_Inv_Set3', 'u8', 'Of the third.'),
 ('Tx_Size_Sqr', 'u8', 'The square within a transform.'), ('Tx_Size_Sqr_Up', 'u8', 'The square around it.'), ('Adjusted_Tx_Size', 'u8', 'What of a transform is stored: 32 by 32 at most.'),
 ('Intra_Mode_Context', 'u8', 'Predictions that go together, for how likely the next one is.'),
 ('Coeff_Base_Ctx_Offset', 'u8', 'How likely a number is by where it is, for each transform.'), ('Coeff_Base_Pos_Ctx_Offset', 'u8', 'The same where one goes only one way.'),

 ('Palette_Color_Context', 'i8', 'How likely a colour is by those around it. (-1: that cannot be.)'), ('Filter_Intra_Mode_To_Intra_Dir', 'u8', 'The prediction a filter is like.'),
 ('Wiener_Taps_Min', 'i8', 'The least each of three numbers of a filter is.'), ('Wiener_Taps_Max', 'i8', 'The most.'), ('Wiener_Taps_K', 'u8', 'In how many bits the least steps from one to the next are.'),
 ('Mode_To_Angle', 'u8', 'The direction of each prediction, in degrees.'), ('Dr_Intra_Derivative', 'u16', 'How far a direction goes for each sample, in 64ths, by its angle.'),
 ('Intra_Filter_Taps', 'i8', 'What each of eight samples has of seven around them, by filter.'), ('Intra_Edge_Kernel', 'u8', 'How samples along an edge are made smoother, in three strengths.'),
 ('Sm_Weights_Tx_4x4', 'u8', 'How much of the near edge there is at each place, of 256, in 4.'), ('Sm_Weights_Tx_8x8', 'u8', 'In 8.'), ('Sm_Weights_Tx_16x16', 'u8', 'In 16.'),
 ('Sm_Weights_Tx_32x32', 'u8', 'In 32.'), ('Sm_Weights_Tx_64x64', 'u8', 'In 64.'),
 ('Dc_Qlookup', 'u16', 'How large a step is of the first number of a transform, for 8, 10 and 12 bits.'), ('Ac_Qlookup', 'u16', 'And of all others.'),
 ('Cos128_Lookup', 'i32', 'Cosines of a half turn in 128 parts, of 4096.'), ('Transform_Row_Shift', 'u8', 'By how many bits rows of a transform are made less.'),
 ('Gaussian_Sequence', 'i16', 'Numbers as chance has them, of which grain is made.'),
 ('Upscale_Filter', 'i16', 'What each of eight samples counts for one between them, by where that is in 64 steps.'),
 ('Cdef_Uv_Dir', 'u8', 'The direction of a line in colours that have half the columns, half the rows, or both.'), ('Cdef_Directions', 'i8', 'The two samples next on a line (rows and columns), by its direction.'),
 ('Qm_Offset', 'u16', 'Where in the tables of steps that of each transform is.'),
 ('Sgr_Params', 'u16', 'For each guided filter: how far it looks, twice, and how strong it is then.'),
]:
    rest += static(name.upper(), table(name), t, why)
for way in ('Default', 'Mrow', 'Mcol'):
    for s in '4x4 4x8 8x4 8x8 8x16 16x8 16x16 4x16 16x4 16x32 32x16 32x32 8x32 32x8'.split():
        if way != 'Default' and '32' in s: continue
        rest += static(f'{way}_Scan_{s}'.upper(), table(f'{way}_Scan_{s}'), 'u16', f'In what order the numbers of {s.replace("x", " by ")} are stored' + {'Default': '', 'Mrow': ', a row after the other', 'Mcol': ', a column after the other'}[way] + '.')
open(sys.argv[2] + '/tables.rs', 'w').write(rest)
# How fine each step is, for 15 levels, light and colours: 3344 each, which would be 100 000 numbers of source.
m = re.search(r'^\s*Quantizer_Matrix\s*\[ 15 \]', text, re.M); s = text[m.end():]; s = s[s.index('{'):]
s = re.sub(r'/\*.*?\*/', '', s[:s.index('\n10.')] if '\n10.' in s else s, flags=re.S); d = 0
for j, c in enumerate(s):
    d += (c == '{') - (c == '}')
    if d == 0: break
v = [int(x) for x in re.findall(r'\d+', s[:j])]
assert len(v) == 15 * 2 * 3344 and max(v) < 256, len(v)
open(sys.argv[2] + '/matrices.bin', 'wb').write(b'\0' + bytes(v))  # (The 0: no text.)
