# paranoid-indeo3

Indeo 3 (`IV31`, `IV32`), which films of Windows and `QuickTime` had from 1992 on: for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic
sites of its own. It charges all work before doing it. It depends on `paranoid-reel` from this workspace only.

```rust
use paranoid_indeo3::{Limits, Run};

let mut run = Run::new(Limits::default());
let said = run.push(&sample)?;                               // for each: headers only
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

Pictures are 4:1:0: one sample of each colour for each square of 16 pixels.

## Decisions

- **Where it comes from.** Intel's patent US 5,386,232 tells of the heads, the cells and the ways in which they are read, and the wiki of multimedia.cx of the codes. Neither has the tables of what codes
  add, and `FFmpeg`'s source, which has them, has another licence and was not read. They were measured: pictures were made whose bytes were chosen, and read by `FFmpeg` 8.0.1 as a closed box.
  Each of the 2,601 pairs was seen from five different samples, and one value fits all five. Whether the right one of two goes up, or down past 0 to the same place, shows only where samples are doubled: there it was measured. All codes for four samples turned out to be two of the first pairs of their table, so only the pairs are stored.
- **Proved by the films themselves.** Their encoder stored a sum over each decoded picture. In films whose sides are multiples of 16 that of ours is the same, which says more than that we do as
  `FFmpeg` does. (Of other sizes it is another one, for `FFmpeg` too: over which samples it goes there is not known. So the decoder does not look at it.)
- **Checked against** `FFmpeg` to the last bit: on films drawn by lot of all kinds of cells and codes (`src/tests.rs`; 1,000 more than those were the same), and on all pictures of five of the seven real films at hand, 2,255 of them. In the two others some pictures are damaged,
  and `FFmpeg` refuses them.
- **The line above a cell is changed by some cells.** Where a cell has one of the last eight of its 16 numbers, and no motion, the line above it is first rounded to the steps of that table, and stays so. No
  description says it; a real film was off by one in a single place without it. What each sample becomes was measured for all 128 values and eight numbers (`src/rounded.bin`).
- **`FFmpeg` is not followed in cells with a motion and such a number.** It rounds the first line in the earlier picture, which changes that picture itself. In the real films at hand cells with a motion have only
  the first eight numbers, so nothing tells whether it is meant so; and a picture would then not be the same in any order.
- **Sums go on from one sample to the next.** Two samples are added to as one number, and where they are doubled four are: what goes below 0 takes 1 from the next. Films keep to 0 to 127, so that it hardly ever shows,
  but damaged ones do not, and a cell after it goes on from there. Followed as measured.
- **What is behind the end that a sample names is not read.** One film has a damaged picture with some bytes behind it, and its cells run into them. Its own sum says that it is wrong, and here it says so too: `complete` is false.
- **What may be left as it is.** A code can say that a part of a picture is not stored and "left as it is": as in the memory that it is decoded to, which has one of the pictures before the last, or nothing.
  In cells with a motion that is the picture before, and is used by many films. In others none at hand has it; here they get what was in the picture before, and `complete` is false.
- **A picture that stands alone fills both places.** The format keeps two pictures and makes each of the one that it does not replace. After one that stands alone nothing older is used, so that one can begin there.
  (`FFmpeg` would use what is older, if a film asked for it; none does.)
- **Refused as unsupported:** motions of halves of samples, samples of 8 bits, and the ways 2, 5 to 9 and 12 to read a cell. The patent names them; no film at hand has any, and nobody reads them.
- **A picture that ends early** is shown, with the rest as in the one before, or grey; and `complete` is false, as is that of what is made of it.
- **A picture in any order,** and what is kept, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too. Every sample is shown in the order they are stored in.
- **No threads:** there are no pictures larger than 640 by 480.
- **Patents:** the one above was filed in 1993. As with all video of that time, that is for the owner to judge before it is distributed.
