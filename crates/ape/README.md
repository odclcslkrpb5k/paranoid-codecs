# paranoid-ape

Monkey's Audio (`.ape`), for bytes that nobody vouches for, held to the Paranoid standard: no dependencies, no `unsafe` code, no panics, and every sample as
it was.

```rust
let mut decoder = Decoder::new(head)?;    // what the file begins with; paranoid-film gives it as a track's setup
decoder.begin(long);                      // for each frame, how many samples it has
while let Some(piece) = decoder.next(&frame)? {
    play(piece.places, decoder.info().rate, piece.samples);
}
```

Files of versions 3.93 (2001) up to today's: 8, 16, 24 and 32 bits, and with fractions; all levels, from "fast" to "insane"; up to 32 channels.

## Decisions

- **A frame is decoded in pieces** of up to 4,096 samples. *Why:* it has 7 to 27 seconds of sound. A player begins with the first piece, and can stop after any.
- **Only the end of a frame tells that it is right.** *Why:* its one sum is of all samples. What is damaged is told as soon as a number makes no sense, or a
  sample is larger than there is room for; from there on the frame is silent. Who has to be sure first decodes a frame to its end before playing any of it.
- **A frame's bytes are given in the order in which they are read.** In a file each group of four lies with its last byte first, and frames begin within groups:
  `paranoid-film` puts that right (`Film::unpack`).
- **Files of 24 bits are of two kinds, and which one is found out.** Versions 5.01 to 8.50 of the program counted some sums in 64 bits, all others in 32, and no
  file says so. It matters only once a sum does not fit in 32. From there the frame is decoded to its end in both ways, and the one whose sum is right is
  taken for the whole file. That call takes as long as up to three frames. Where neither is right, as the frame is damaged or cut off, the one that goes
  further is taken for it.
- **Versions before 3.93 are refused** (`Error::Old`). *Why:* they are of 2000 and 2001, and each has filters of its own.
- **A frame has no more than 1,179,648 samples of each channel:** the most that any version of the program writes. *Why:* a frame that says that it is silent
  has no more than twelve bytes, however long it is.

## How it was tested

- **On what the format's own program (13.74) writes:** all levels, depths, and one to eight channels, of waves, noise as loud as there can be, next to nothing, and
  nothing: what comes out is what went in. Short ones are seeds that the tests run on.
- **On older versions, and the other kind of 24 bits,** as an encoder of our own writes them (143 files): the program decodes them to the same.
- **On `FFmpeg`'s samples** of real files, of versions 3.94 to 13.26: the same as the program, and as `FFmpeg` 8.0.1 but for 24 bits, where it is the program that is
  right.
- **With every bit of frames changed,** and cut off anywhere: always told, or nothing was changed by it.
