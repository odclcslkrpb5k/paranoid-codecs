# paranoid-mpeg2

MPEG-1 and MPEG-2 video (ISO/IEC 11172-2, ITU-T H.262), as on DVDs, in broadcasts and in many old files, for untrusted files, held to
the Paranoid standard. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. Its only
dependency is `paranoid-reel` from this workspace.

```rust
use paranoid_mpeg2::{Limits, Run};

let mut run = Run::new(Limits::default());
run.setup(&headers)?;                                    // if the container has some apart from all samples
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
// picture.planes: light, and two colours, a byte each; picture.motion: its fields; picture.complete
```

A sample is one frame, or the two fields of one, with the headers before it. It has all of MPEG-1, and of MPEG-2 all but layers
("scalable" films, which nobody makes): 4:2:0, 4:2:2 and 4:4:4; frames and fields, and frames whose blocks are of fields; dual
prime; weights that change with each picture; films whose size changes. Planes are given as they are stored: the caller knows from
`Info` what colours they are, and takes fields apart if it wants to.

## Decisions

- **A picture in any order.** Headers alone say what each frame is made of; `paranoid-reel` says what is to be decoded and what is
  kept. A picture between two others is never decoded for another's sake. No picture needs more than three frames at once.
- **What headers claim is believed until it is wrong.** Pictures after a "closed" group's key, and a second field after a key's
  first, are said to need nothing earlier, so that a jump to them is short. Where a block uses an earlier frame all the same, and
  there is one, the picture is made again with it, and that is remembered. Where there is none, what it would be made of is
  grey, and `complete` is false.
- **`Said`** tells where a run can begin, and which pictures are not sound because something they may be made of was lost or never
  read. After a lost sample all are in doubt until the next key.
- **What is lost is filled up** from the picture before, at the same place; in a key, with the last line above. A slice that breaks
  off is shown as far as it goes, and those after it are read. `complete` is false then, and for all that is made of such a picture.
- **Each macroblock is made once in a picture,** and one that comes again breaks its slice off: so the work is known from the size of a
  picture and the length of its data before it begins.
- **The transform is `FFmpeg`'s plain one,** number for number. The standard only says how near one has to come; each other way
  drifts from what the encoder saw, and most encoders of today are `FFmpeg`'s. It is also what makes comparing to the last bit possible.
- **Threads only when the caller asks:** the `threads` feature is off by default, and only `src/parallel.rs` can make any. Rows of
  MPEG-2 are shared among them by how much there is to read; MPEG-1's slices may go on in the next row, so that is on one. The
  picture, the error and the work are those of one thread (`tests/threads.rs`, and fuzzing).
- **Checked against** `FFmpeg` 8.0.1 to the last bit. The tests make films by lot, with every tool, and have them read by both
  (`tests/conformance.rs`); on 2026-12-26 this was done with 2,400 such films. On the same day 58 of the ISO's own test streams
  (1,972 pictures) and 26 real and encoded films (3,545 pictures) were compared. All pictures are the same but for these: where a number
  passes 2047, which the standard cuts off (§7.4.3) and `FFmpeg` does not (3 of the ISO's streams, which are the same when we
  do not either); pictures that are damaged or made of such, or that `FFmpeg` leaves out, as those at a cut or before a change of size; and rough
  pictures (D), which it does not read. Whole-sample motions of a macroblock that is left out, in MPEG-1's pictures made of two, it takes
  for half as large: that follows the standard's text here, and a test of its own has it.
- **Speed,** measured on 2026-12-26 on one thread: 11 ms for a picture of 1920 by 1080 at 25 Mbit/s, 2.7 ms for one of a DVD; on four
  threads 4.7 ms and 1.3 ms.
