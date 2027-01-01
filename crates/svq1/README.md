# paranoid-svq1

Sorenson Video 1 (`SVQ1`), which films of `QuickTime` had from 1998 until version 3 came: for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic
sites of its own. It charges all work before doing it. It depends on `paranoid-reel` from this workspace only.

```rust
use paranoid_svq1::{Limits, Run};

let mut run = Run::new(Limits::default());
let said = run.push(&sample)?;                               // for each: headers only
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

Pictures are 4:1:0: one sample of each colour for each square of 16 pixels.

## Decisions

- **Where the numbers come from.** The wiki of multimedia.cx describes the format, but leaves its tables to `FFmpeg`'s source, which has another licence and was not read. They were measured: films of
  one block were made, whose bits were chosen, and read by `FFmpeg` 8.0.1 as a closed box. A code was taken as found if the same was seen whatever came after it, with other blocks after it
  that came out as they should. All codes together fill what there is exactly, and each value has one (`codes.rs` refuses to compile otherwise): so none is missing and none is wrong. Of the 23,040 numbers of the vectors each
  was seen several times with others added and never as anything else, and 3,000 blocks drawn by lot came out to the last bit. The two vectors that the description gives as examples are in the place that it says.
- **Checked against** `FFmpeg` to the last bit: on films drawn by lot of every kind of picture and block (`src/tests.rs`), and on all 6,783 pictures of six real films.
- **`FFmpeg` is not followed where the height is no multiple of 4.** It leaves out the last, partial row of colours. That matters where the rows of blocks are fewer then: it reads what
  follows from the wrong place. Of a seventh film (600 by 450) the samples show who is right: read with the row, each has as few bits left as those of all other films (28 to 55), and without it up to 1,100.
  Its brightness is the same in all 284 pictures.
- **A block never comes from outside of the picture.** A motion that leads out of it is cut so that all of the block is inside: of the picture as it is stored, in whole blocks of 16. (Measured. What is
  expected of the blocks after it is the motion before that.)
- **All is added first, and then cut to 0 to 255.** The description cuts after each vector. `FFmpeg` does not (measured), and is followed.
- **Heads with more in them** (a first number other than 0x20, which may come with text or sums) are refused as unsupported: no film at hand has one, and the description does not say enough of them.
- **A picture that ends early** is shown, with the rest as in the one before, or grey; and `complete` is false, as is that of what is made of it.
- **A picture in any order,** and what is kept, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too. Every sample is shown in the order they are stored in.
- **No threads:** the largest film at hand takes about a millisecond a picture.
- **Patents:** the one that the description names is US 5,844,612. As with all video of that time, that is for the owner to judge before it is distributed.
