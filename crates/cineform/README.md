# paranoid-cineform

CineForm (`CFHD` in films), the video of GoPro's programs and of many who edit, for files that nobody vouches for. It is what SMPTE made its VC-5 (ST 2073)
of. Held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let decoder = Decoder::new(Limits::default()).on_threads(threads);  // (with the feature `threads`)
let info = decoder.info(sample)?;                                   // from its tags
let picture = decoder.picture(sample, 0, &stop)?;                   // planes of 10 or 12 bits, as they are stored
if info.pictures == 2 {
    let next = decoder.picture(sample, 1, &stop)?;                  // and what the sample after it is for
}
```

It has 4:2:2 of 8 and 10 bits; red, green and blue of 12, with and without alpha; what a camera's sensor saw; whole pictures and fields; and pictures alone and in
pairs, as older programs wrote them.

## Decisions

- **Written after the standard and GoPro's own `cineform-sdk`** (Apache-2.0 or MIT), for films are older than the standard: their tags are others, their
  lines are filled up to a multiple of 8 numbers, and older ones have codes that it lacks. `FFmpeg`'s source was not read.
- **No `Run`, unlike other codecs of films here.** *Why:* a sample stands for itself. Of a pair, the first sample has both pictures and the second none
  (`Error::Second`): which sample to go back to is for who reads the film.
- **A picture that does not say how large it is has the size of its bands.** *Why:* samples of pairs do not say it. The film does, and a caller may have to
  cut off lines that only fill up.
- **Films of 8 bits come with 10.** *Why:* the transform back gives two bits more, and a caller who wants 8 can round them better than we could cut them off.
- **What a sensor saw comes as four planes, on the camera's own curve.** *Why:* which pixel is red, and what the curve is, stands in notes of the camera,
  not in the picture.
- **Alpha is widened** to all of its 12 bits, as the SDK does it: what is stored has less, so that what is wholly clear stays so.
- **All bands are read first, each a job of its own, and then the levels are made,** of which threads take some lines at a time. *Why:* a sample says where its
  bands begin, and a level needs only the one before it. Threads only when the caller asks.
- **What is damaged is as good as it can be:** of a band up to where it breaks, and without the rest of it, which makes a picture less sharp there;
  `Picture::complete` is false.
- **Up to four numbers are read at once** by a table of 32 KiB for each set of codes, and singly where one could be too large for its code. *Why:* most are 0, 1 or 2, of 1 to 5 bits.
- **Threads take the longest bands first.** *Why:* a band cannot be cut, and one that is begun last has all others wait.
- **`Room` keeps the memory** of bands and levels, and of a picture that is wanted no more, for the next one. Keep one for a whole film: a player with a new one for each
  picture of 2160p spent 42 to 60 ms on it instead of 17, most of it on memory.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), to the last bit: films of 8, 10 and 12 bits, 4:2:2, RGB, a sensor's, and pairs, by GoPro's and others' programs; and what
  `FFmpeg` encodes, with alpha (`tests/conformance.rs`). Of a sensor's, only what is wholly white differs, which it makes 65535 of 65520.
- **Fields** against `FFmpeg` with films whose mark of whole pictures was taken away: both make the same of it. No real film of fields was at hand.
- **What no program at hand encodes** (pairs, fields, a sensor's) by a small encoder among the tests (`src/made.rs`).
- On threads the picture is the same (`tests/threads.rs`, and the fuzz target).

Of 3840 by 2160, on an i7-6700T of four cores (2015), in milliseconds a picture (the median of 20):

| | MB a picture | one thread | eight threads |
|---|---|---|---|
| 4:2:2, 10 bits, with much noise | 10.8 | 80 | 25 |
| RGB, 12 bits | 3.6 | 63 | 18 |
