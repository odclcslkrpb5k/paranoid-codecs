# paranoid-dct

The inverse transform of blocks of 8 by 8 that MPEG-1, MPEG-2 and MPEG-4 part 2 share: numbers in, samples out, or added to what is there. For
`paranoid-mpeg2` and `paranoid-mpeg4`; not for use by itself.

## Decisions

- **One copy for both.** The formats have the same transform, and what is wrong or slow in it should be so in one place only.
- **`FFmpeg`'s plain one, number for number.** The standards only say how near one has to come. What most encoders of today saw is this, and it is what
  makes comparing to the last bit possible.
- **Not JPEG's.** `paranoid-jpeg` has libjpeg-turbo's, for the same reason: other rounding, and another judge.
