# paranoid-apv

APV, Advanced Professional Video (RFC 9924; `apv1` in films), in which phones and cameras record films that are to be edited, for files that nobody vouches for. Held to the
Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let decoder = Decoder::new(Limits::default()).on_threads(threads);  // (with the feature `threads`)
let info = decoder.info(sample)?;                                   // from the header of its picture
let picture = decoder.picture(sample, &stop)?;                      // planes of 10 to 16 bits, as they are stored
for unit in units(sample)? {                                        // and what else is there
    if unit.what == What::Alpha {
        let alpha = decoder.frame(&unit, &stop, &mut room)?;
    }
    for (what, bytes) in unit.notes() { /* HDR10+, how bright it gets, … */ }
}
```

It has all there is in the standard: 4:0:0, 4:2:2, 4:4:4 and four planes; tiles; matrices of its own for each plane; and frames beside the picture, which are another view, a
preview, how far things are, and how opaque they are.

## Decisions

- **Written after RFC 9924.** `FFmpeg`'s source was not read; the reference decoder (`openapv`, BSD-3-Clause) was run to see who is right where the two differ.
- **No `Run`, unlike other codecs of films here.** *Why:* every picture stands for itself, so that any can be had at once.
- **A sample may have its length before it or not.** *Why:* films of `FFmpeg` and raw files have it, and the standard's own unit begins after it.
- **A tile is trusted for its length only.** Its number has to be the one it stands at, and the length of tiles that the header may have too is passed over. *Why:* of two that say
  the same, one is enough, and it is the one without which the next tile cannot be found.
- **What is damaged is grey** from where a tile's plane breaks to the tile's end, and `Picture::complete` is false; all other tiles are as they should be.
- **Each plane of each row of tiles is a job** of its own, which writes only its own lines; threads take the next that nobody has. Threads only when the caller asks. *Why not
  each tile:* tiles beside each other share lines, which safe code does not give to two threads.
- **Depth 8 and 9 are refused,** as the standard has none below 10.
- **Two codes are read at once where both are short,** how many noughts come and the number after them, by a table of 11 bits; longer ones by tables of 9 bits, and the longest
  are worked out. Bits are filled up once for four such pairs, and all waves of a block are scaled side by side when it is read. *Why:* reading codes is three quarters of all
  the time of a film with many bits.
- **`Room` keeps the memory** of a picture that is wanted no more for the next one. Keep one for a whole film: new memory for each picture can cost more than to decode it.

## How it was tested

- **All 13 streams that come with the reference decoder,** to the last bit: 12 against `FFmpeg` 8.0.1, and the one that `FFmpeg` refuses (`tile_D`, with bytes that mean nothing)
  against the reference decoder. They are not in this repository.
- **Frames of waves by lot** against `FFmpeg`, by a small encoder among the tests (`src/made.rs`): every kind, 10 and 12 bits, sizes that are no multiple of 16, many tiles, and
  matrices. Where waves become too large for 16 bits, `FFmpeg` has other samples than the reference decoder, and we have those of the latter.
- **The transform** against the standard's matrix, for 10 to 16 bits. Above 12 bits no other program at hand was compared.
- On threads the picture is the same, also of damaged samples.

Of 3840 by 2160, 4:2:2 and 10 bits, on an i7-6700T of four cores (2015), in milliseconds a picture (2027-01-02):

| MB a picture | one thread | four threads | eight threads |
|---|---|---|---|
| 8.0 (1.5 Gbit/s at 24 pictures a second) | 124 | 48 | 46 |
