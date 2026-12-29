# paranoid-mpeg4

MPEG-4 video, part 2 of the standard (ISO/IEC 14496-2): the films of DivX and Xvid, of cameras and telephones around the year 2000, and
the simple H.263 of telephones and of Flash, and its kin `RealVideo` 1 and 2, for untrusted files, held to the Paranoid standard. (H.264 is part 10, and a crate of its own.) The crate
has no `unsafe` code and no panic sites of its own. It charges all work before doing it. It depends on `paranoid-dct` and
`paranoid-reel` from this workspace.

```rust
use paranoid_mpeg4::{Limits, Run};

let mut run = Run::new(Limits::default());
run.setup(&headers)?;                                    // if the container has some apart from all samples
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
let place = run.place(which);                            // as which of all samples it is seen, if the file has no times (AVI)
```

It has all that films use: pictures between others, four motions to a macroblock, quarters of samples, fields, weights, pictures that are turned
or stretched as a whole ("global motion"), packets, and those told in pieces, with codes that can be read from both ends. Not read, and said by name:
objects with shapes, backgrounds told once, layers, motions that overlap, other than 8 bits. Microsoft's own kinds (DivX 3, `MP43`) are other
formats, of which nothing is published.

## Decisions

- **Flash's H.263 (`FLV1`, Sorenson Spark) is asked for by `Run::flash`.** *Why:* its first bytes can be those of a telephone's picture, and only the container
  knows. It is what telephones have, with a head of its own, any size, no groups of rows, and pictures that nothing is made of. That a picture had better be
  smoothed when it is shown is a hint, and not followed; `FFmpeg` does not either.
- **`RealVideo` 1 and 2 (`RV10`, `RV20`) are asked for by `Run::real`,** with what the container says of its pictures (`setup(*b"priv")` of `paranoid-film`),
  and that says which. They are H.263 with some of its annexes: blocks told as differences to those beside them (I), smoothed edges (J), pictures between
  others (O) and finer scales (T), all written after ITU-T's text. What is `RealNetworks`' own was never published: the heads of pictures are as `FFmpeg` reads
  them, and the codes of first numbers were measured, by giving `FFmpeg` each there is. Not there, and said by name: the version with motions that overlap.
- **Where `FFmpeg` 8.0.1 reads these otherwise, the text is followed.** It foretells a block's numbers from the levels of its neighbour and not from what these
  stand for (§I.3), which is the same unless the scale changes in between: in none of 14 films it did. And at the start of a piece it can forget one
  motion of the macroblock before, for the pictures between others: in 5 of one film's 520 pictures a block then stood still, with seams that ours has not.
- **A film of `RealVideo` can change its size at any picture.** All are to be seen as large as the first, and `Info` has the shape of a sample for that. As in
  `FFmpeg`, nothing is made of a picture of another size, though H.263 would stretch it (annex P): films change at a key.
- **Pieces of a picture are read twice at most.** A sample may name 256 that begin at one place; a macroblock more than twice as many as there are ends it.
- **A picture in any order,** and what is lost, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too.
- **Two pictures in one sample.** AVI cannot store a picture before the one it is seen after, so DivX and Xvid put two into one sample, and later a
  sample that is as good as empty. The second waits here for the next sample: every sample shows a picture, as the file means it.
- **A sample without a picture shows the last one again:** encoders say so of pictures in which nothing moves. `Said::shows` is false then.
- **The standard, and not its mistaken encoders.** Some of the first versions of DivX and Xvid took other samples at the edges or for colour, and
  their films were seen rightly only by their own decoders. Players know them by name and make the same mistakes. This does not: such a
  film shows small faults that add up until the next key. It can be added when somebody has such a film.
- **Xvid's own transform is not used.** The standard only says how near one has to come. This has `FFmpeg`'s plain one, as MPEG-2 does.
- **What arrives is read to its end.** A packet that breaks off is left, and the next one that begins later in the picture is read;
  what is missing is as in the picture before, and `complete` is false. The codes that can be read from both ends are read from the front only.
- **Checked against** `FFmpeg` 8.0.1 to the last bit, on films by its own encoder and by Xvid with every tool they have, and on films that are drawn by
  lot with tools that no encoder at hand uses (`tests/conformance.rs`), and 26 cut pieces of `RealVideo` films from its collection of samples. Where they differ the standard's text is followed. `FFmpeg` 8.0.1
  loses the motions of fields when it makes a macroblock out of those of the later picture (§7.6.2.2), foretells the second motion of fields
  wrong if there are quarters of samples, and makes nonsense of some turned pictures with a machine's special instructions: in the first two
  the result is farther from what was encoded than ours, which a test holds. It keeps motions of four to a macroblock, and those in quarters of
  samples, near the part of a picture that is shown, and not near its whole macroblocks (§7.5.4). Its encoder does the same, so that some of its
  films differ by a little at the lower and the right edge if their size is not a multiple of 16. And it does not cut off numbers past 2047.
- **A time of another length than the header says is found.** Programs that change a film's rate have changed only the header. If the bit after
  the time is not what it must be, the length is looked for with which it is.
