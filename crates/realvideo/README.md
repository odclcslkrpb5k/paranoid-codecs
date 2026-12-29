# paranoid-realvideo

`RealVideo` 3 and 4 (`RV30`, `RV40`; the program called them 8, 9 and 10): the films of `.rm` and `.rmvb` files since the year 2001, for untrusted files, held to the Paranoid
standard. (Versions 1 and 2 are kin of H.263, and in `paranoid-mpeg4`.) The crate has no `unsafe` code and no panic sites of its own. It charges all work before
doing it. It depends on `paranoid-reel` from this workspace.

```rust
use paranoid_realvideo::{Limits, Run};

let mut run = Run::new(Limits::default(), &setup)?;          // what the file says of its pictures: `setup(*b"priv")` of `paranoid-film`
let said = run.push(&sample)?;                               // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
let place = run.place(which);                                // as which of all samples it is seen, if the file has no times
```

## Decisions

- **All numbers of the format were measured, none copied.** *Why:* nobody published anything of these formats, and the only open decoder, `FFmpeg`'s, has another
  licence. Its source was read for how the format goes, not for its tables. Those were found by giving `FFmpeg` 8.0.1 made pictures whose samples show what a code means, or, where
  one number hides behind another, by trying all it can be until random pictures came out the same. A code with all its words has to fill the whole tree, which
  showed what was still missing.
- **Checked against** `FFmpeg` 8.0.1 to the last bit: on films drawn by lot, of every kind of picture and macroblock, at all 32 scales (`tests/conformance.rs`), and on 31
  cut pieces of real films from its collection, some 40,600 pictures. No encoder is at hand, so the films of the tests are bits drawn by lot, of which those are kept that this decoder can read
  to their end. Of the real ones all are the same but 100 pictures in 13 films. There a run of unchanged macroblocks is as long as the picture, which `FFmpeg` refuses, and makes something up
  (most of them); or the piece of the film was cut within a picture or its packets are damaged.
- **`FFmpeg` is run without the machine's special instructions for this** (`-cpuflags 0`). With them its transform loses the highest bits of large numbers, which only made films have.
- **Where nothing but `FFmpeg` says how it is, it is followed,** even where it looks like a slip: at some edges in films of the third version the second colour is smoothed by
  what is told of the first.
- **Pieces that go on.** Some films have a piece cut within a macroblock. What comes next has no head then, and belongs to the piece before, however many there are of these.
- **A macroblock is read once.** A sample may name 256 pieces that begin at one place: those after the first end there.
- **What is lost** is as in the picture before, or as the line above it in one that needs no other, and `complete` is false. What is made of it says so too.
- **A picture in any order,** and what is kept, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too.
- **A film can change its size at any picture.** All are to be seen as large as the file says, and `Info` has the shape of a sample for that. Nothing is made of a picture of another size.
- **One code is not known:** that of a macroblock with a scale of its own, in version 4. No film at hand has it, and `FFmpeg` does not know it either. The piece ends there.
- **No threads yet.** Pieces of a picture could be read at once, but all are smoothed together after.
- **Patents:** the films are from 2001 to about 2010. As with all video of that time, that is for the owner to judge before it is distributed.
