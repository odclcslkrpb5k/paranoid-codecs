# paranoid-dct

The inverse transform of blocks of 8 by 8 that MPEG-1, MPEG-2 and MPEG-4 part 2 share: numbers in, samples out, or added to what is there. And a finer
one, `fine`, for samples of up to 12 bits. For `paranoid-mpeg2`, `paranoid-mpeg4`, `paranoid-prores` and `paranoid-dv`; not for use by itself.

## Decisions

- **One copy for both.** The formats have the same transform, and what is wrong or slow in it should be so in one place only.
- **`FFmpeg`'s plain one, number for number.** The standards only say how near one has to come. What most encoders of today saw is this, and it is what
  makes comparing to the last bit possible.
- **The finer one is for ProRes and DV.** They multiply their numbers by fractions, which the first would lose, and ProRes has samples of 10 and 12 bits.
  Annex A of SMPTE RDD 36 says how near it has to come, and a test holds it to that.
- **Not JPEG's.** `paranoid-jpeg` has libjpeg-turbo's, for the same reason: other rounding, and another judge.
