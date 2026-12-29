//! Copied from <https://github.com/ffmpeg/ffmpeg/blob/894da5ca7d742e4429ffb2af534fcda0103ef593/libavcodec/nellymoser.c>: the numbers of the format, as those
//! who first took it apart wrote them down.
//
// Copyright (c) 2007 a840bda5870ba11f19698ff6eb9581dfb0f95fa5,
//                    539459aeb7d425140b62a3ec7dbf6dc8e408a306, and
//                    520e17cd55896441042b14df2566a6eb610ed444
// Copyright (c) 2007 Loic Minier <lool at dooz.org>
//                    Benjamin Larsson
//
// Permission is hereby granted, free of charge, to any person obtaining a
// copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
// THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
// FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.

/// What a line stands for, times how loud its band is: one number for none of its bits, then two for one bit, and so on up to 64 for six.
pub(crate) const LINES: [f32; 127] = [
    0.0, -0.847_256, 0.722_471, -1.524_748, -0.453_148, 0.375_361, 1.471_79, -1.982_258,
    -1.192_938, -0.582_937, -0.069_378, 0.390_957, 0.906_92, 1.486_274, 2.221_541, -2.388_787,
    -1.806_754, -1.410_542, -1.077_361, -0.799_501, -0.555_811, -0.333_402, -0.132_449, 0.056_802,
    0.254_877, 0.477_355, 0.738_685, 1.044_306, 1.395_446, 1.809_875, 2.391_876, -2.389_383,
    -1.988_468, -1.751_404, -1.564_312, -1.392_213, -1.216_465, -1.046_95, -0.890_51, -0.764_558,
    -0.645_458, -0.525_928, -0.405_955, -0.302_972, -0.209_69, -0.123_987, -0.047_923, 0.025_773,
    0.100_134, 0.173_718, 0.258_554, 0.352_29, 0.456_988, 0.576_775, 0.700_316, 0.842_552,
    1.009_388, 1.182_135, 1.353_456, 1.532_082, 1.733_262, 1.972_235, 2.397_814, -2.575_631,
    -2.057_332, -1.898_492, -1.772_781, -1.666_26, -1.574_218, -1.499_332, -1.431_664, -1.365_228,
    -1.300_099, -1.228_093, -1.158_858, -1.092_125, -1.013_574, -0.920_285, -0.828_705, -0.737_489,
    -0.644_776, -0.559_094, -0.485_714, -0.411_032, -0.345_97, -0.285_116, -0.234_162, -0.187_058,
    -0.144_25, -0.110_717, -0.073_968, -0.036_561, -0.007_329, 0.020_361, 0.047_904, 0.075_197,
    0.098_1, 0.122_039, 0.145_9, 0.169_435, 0.197_046, 0.225_243, 0.255_687, 0.287_01, 0.319_71,
    0.352_583, 0.388_907, 0.433_492, 0.476_946, 0.520_482, 0.564_453, 0.612_204, 0.668_593,
    0.734_165, 0.803_216, 0.878_404, 0.956_621, 1.039_707, 1.129_377, 1.221_116, 1.308_028,
    1.402_48, 1.505_682, 1.622_773, 1.772_496, 1.943_088, 2.290_393,
];
/// How many lines each band has.
pub(crate) const BANDS: [usize; 23] =
    [2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 7, 8, 9, 10, 12, 14, 15];
/// How loud the first band is, 2048 for twice as loud.
pub(crate) const FIRST: [i32; 64] = [
    3134, 5342, 6870, 7792, 8569, 9185, 9744, 10191, 10631, 11061, 11434, 11770, 12116, 12513,
    12925, 13300, 13674, 14027, 14352, 14716, 15117, 15477, 15824, 16157, 16513, 16804, 17090,
    17401, 17679, 17948, 18238, 18520, 18764, 19078, 19381, 19640, 19921, 20205, 20500, 20813,
    21162, 21465, 21794, 22137, 22453, 22756, 23067, 23350, 23636, 23926, 24227, 24521, 24819,
    25107, 25414, 25730, 26120, 26497, 26895, 27344, 27877, 28463, 29426, 31355,
];
/// How much louder or softer each band is than the one before.
pub(crate) const NEXT: [i32; 32] = [
    -11725, -9420, -7910, -6801, -5948, -5233, -4599, -4039, -3507, -3030, -2596, -2170, -1774,
    -1383, -1016, -660, -329, -1, 337, 696, 1085, 1512, 1962, 2433, 2968, 3569, 4314, 5279, 6622,
    8154, 10076, 12975,
];
