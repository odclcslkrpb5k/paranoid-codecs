# paranoid-vp9

VP9 video, as of WebM and MP4 films, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of
its own. It charges all work before doing it. Its only dependency is `paranoid-reel` from this workspace.

A film, any picture of it in any order:

```rust
use paranoid_vp9::{Limits, Run};

let mut run = Run::new(Limits::default());
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

A sample is what the container has for one time: a frame, or several of which at most one is shown (a superframe). Nothing else is needed: what
the container says of the codec (`vpcC`) is said in the frames too.

It has all four profiles: 8, 10 or 12 bits a sample, colours at all places, half or a quarter of them; and every tool of the specification,
version 0.7: frames made of others of another size, segments, tiles, two frames mixed, and blocks without loss. Planes are given as they are
stored, a byte a sample or two: what colours they are is for who reads the container, but for the matrix, which a frame says itself
(`Format::matrix`).

## Decisions

- **A picture in any order.** Headers alone say what each frame is made of, so `push` needs no pixel. `paranoid-reel` says from that
  what is to be decoded and what is kept.
- **A frame is two things to what comes after it:** its samples, and what it leaves once it is read (probabilities that it learned,
  vectors, segments). Most later frames need the second of all before them back to the last key, but the first of a few only. So they are held
  apart, and a frame of which nobody needs the samples is read but not made. *Where a film was made with `frame-parallel`, those between need not
  even be read* (`tests/run.rs`, `what_is_only_read_costs_less`).
- **What a frame leaves is kept whenever it is read,** also where only its samples were asked for: the frame after it is read with that. So no
  frame is read twice when a film is played (`tests/run.rs`, `no_frame_is_read_twice`). It counts as an eighth of the frame's pixels.
- **Reading and making are two stages,** shared among threads by `paranoid_reel::crew`, as in `paranoid-h264`, `paranoid-hevc` and `paranoid-av1`:
  columns of tiles are read at the same time, then rows of 64 lines are made at the same time, each some squares behind the one above; and
  a frame can be made while those that it is made of still are. `Run::read_ahead` lets threads with nothing to do begin with later frames.
- **What a picture shows does not hang on what was there before it.** A frame that is made of one that is not there is as if that were
  grey; `complete` is false then, and for all that is made of it. The same comes out in any order, with any
  memory, and on any number of threads (`tests/threads.rs`, `tests/run.rs`, and fuzzing).
- **Damage is hardly seen in VP9.** It has no sums, and arithmetic coding reads on through whatever is there. A tile that ends too early
  makes `complete` false; a changed bit in the middle most often does not.
- **A frame that turns out to be damaged leaves what it had until then,** so that all after it is as well as may be.
- **`Said`** tells where a run can begin, and which pictures are not sound because something they may be made of was lost.
- **Limits:** a side of 2^16 (all that can be said), 200 MP for all that is held at once, and work. A picture needs up to four
  frames with itself.
- **Threads only when the caller asks:** the `threads` feature is off by default, and only `src/parallel.rs` can make any.
- **The butterflies of the transforms were generated** from the steps in the specification (§8.7.1), and not copied by hand; so were the tables.
- **Checked against** the 307 test files of `libvpx` that have checksums and are VP9's: all 4,816 pictures are right to the last bit, forwards,
  backwards and on four threads (2026-12-27). Among them are all profiles of 8 bits, frames of changing size, and frames without a key before
  them. They are not kept here. Kept are films that `libvpx` makes while the tests run, with all its tools, all layouts, and 8, 10 and 12 bits, against
  `FFmpeg`'s own decoder (`tests/films.rs`); and prediction from frames of any size against the formulas of the specification (`src/inter.rs`).
- **Speed,** measured on 2026-12-28 on four cores of a desktop, pictures a second on one thread and on four with three begun ahead: 74 and 180 of a film of
  1920 by 1080, 51 and 150 of a harder one, 13 and 41 of one of 3840 by 2160 (`examples/forward.rs`).
- **What is kept decides on the slowest picture.** A frame may be read with what one of long ago left. Where that is gone, all since then is read again: in a
  real film a hundred frames for one picture. So with `Run::picture_by` all that a sample after the last one read may
  still use counts as much as that sample would; and a player should value what comes over all that was shown.
