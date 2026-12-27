# paranoid-vp8

VP8 video, as of WebM films, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of its
own. It charges all work before doing it. Its only dependency is `paranoid-reel` from this workspace.

A film, any picture of it in any order:

```rust
use paranoid_vp8::{Limits, Run};

let mut run = Run::new(Limits::default());
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

A sample is a frame. Some are not shown: they are there for others to be made of, and have no picture (`Said::shows`). Planes are given as
they are stored, a byte a sample, colours at half the columns and half the rows. A frame may say that it is to be shown larger than it is
(`Header::larger`): that is left to who shows it.

It has all of RFC 6386: the four versions with their filters, both filters of edges, segments, up to eight parts, and frames that are kept
for later. Versions from 4 on were left for later there, and never came.

## Decisions

- **A picture in any order.** Headers alone say what a frame may be made of, so `push` needs no pixel. `paranoid-reel` says from that what is
  to be decoded and what is kept. A header does not say which of the three kept frames are used: so all three are decoded.
- **Probabilities are kept as changes.** Each header changes some of 1,101 that hold from then on. Keeping them all for each frame would take
  a gigabyte for a long film. Only the changes are kept, and all are written down once there are 2,048 changes. So what is held
  is no more than some times the size of the headers, and any frame's are quickly made again.
- **Which part a square is of may hold for later frames,** so these maps are held apart from samples. For one that is needed without its
  frame, only the first part of that frame is read.
- **What a picture shows does not hang on what was there before it.** A square that is made of a frame that is not there is as if that were
  grey; `complete` is false then, and for all that is made of it. The same comes out in any order, with any memory (`tests/run.rs`, and
  fuzzing).
- **Damage:** where the first part ends too early, the squares after that are as they were in the last frame; where another ends, its
  squares are guessed, and nothing is added. `complete` says so. As in all arithmetic coding, a changed bit in the middle is most often not
  noticed.
- **`Said`** tells where a run can begin, and which pictures are not sound because something they may be made of was lost.
- **Where RFC 6386's text, its decoder and `libvpx` differ, it is as in `libvpx`,** by which all films were made:
  the changes of the edge filter's strength that a header leaves out stay as they were (the RFC's decoder makes them 0);
  the golden frame and the other one that change places both become the golden one; and how coarse a part is, is held to 0 to 127 before what
  is added for each kind of number (the RFC's decoder and `FFmpeg` hold only the sum). The last two were found by frames made by lot.
- **The filter of edges follows a row behind.** Squares are guessed from what was above them before it was smoothed: so the last lines
  of each row are kept as they were, and a row is smoothed as soon as it is made, while it is still in the processor's memory.
- **No threads.** A picture of 1920 by 1080 of an ordinary film takes some 90 million instructions, on one.
- **Limits:** a side of 2^14 (more than a header can say), 200 MP for all that is held at once, and work. A picture needs up to four frames
  with itself.
- **Checked against** the 62 test files of `libvpx` that are VP8's: all 1,932 pictures are right to the last bit, forwards and
  backwards (2026-12-27). They are not kept here. Kept are films that `libvpx` makes while the tests run, with all versions and its tools,
  against `FFmpeg`'s own decoder (`tests/films.rs`), and films made by lot, whose headers say anything they can and whose squares are of all
  kinds, against `libvpx`'s decoder (`tests/lots.rs`).
