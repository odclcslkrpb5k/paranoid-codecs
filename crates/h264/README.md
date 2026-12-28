# paranoid-h264

H.264 video (ITU-T H.264, ISO/IEC 14496-10), as of most films from the net, discs and cameras, for untrusted files, held to the Paranoid
standard. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. Its only dependency is
`paranoid-reel` from this workspace.

```rust
use paranoid_h264::{Limits, Run};

let mut run = Run::new(Limits::default());
run.setup(&avcc)?;                                       // what the container has apart from all samples: `avcC`, or units with start codes
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
// picture.planes: light, and two colours, a byte each or two; picture.fields: which comes first; picture.complete
```

A sample is one frame, or the two fields of one, with the headers before it: `cut` makes them of a film without a container. Planes are
given as they are stored, without what the film says is not to be seen (`Info` says what colours they are).

It has all that films use: the profiles Baseline, Main and High, and those above it: 4:0:0, 4:2:0, 4:2:2 and 4:4:4, also with planes
apart; 8 to 14 bits a sample; fields, and frames whose blocks are of fields; both ways of storing numbers (CAVLC and CABAC); weights; and
what is stored without loss. Groups of slices, slices in any order and switching slices (SP) are there too. Not there: slices whose data
is in three parts, and the slices of kind SI, which are of the Extended profile that no film is known to use: `Error::Unsupported`. Of
films with several layers or views (Annexes G and H) the first one is shown.

## Decisions

- **`Heads` follows a stream by its headers alone:** where each picture begins, its turn, and whether the film can be entered with it.
  Containers without an index (`paranoid-film`) and `cut` are made on it, and it is the same code that decodes. *Why:* two readings of
  the same rules would differ sometime (Eliminate).

- **`Run::place`, for films in AVI, says when a picture is shown** as soon as that is certain: the film says how many frames may be late, or else its level
  allows so many (table A-1), 16 at the most. `Run::end` says that nothing more comes.

- **A picture in any order.** Headers alone say what each frame is made of: `push` follows which frames are held, as the standard has
  it (§8.2.5), without a pixel. `paranoid-reel` says from that what is to be decoded and what is kept.
- **`Said`** tells where a run can begin, and which pictures are not sound because something they may be made of was lost or never
  read. After a lost sample, or where a film is entered in the middle, all are in doubt until the next key, or until the film says that
  all is well again (`recovery_point`), as those do that have few keys.
- **What a picture shows does not hang on what was there before it.** What is lost is filled up from a picture it chooses from, at the
  same place, or else is grey; `complete` is false then, and for all that is made of it. Damaged or not, the same comes out in any order,
  with any memory, and on any number of threads. *Why it is written down:* three faults of this kind were in the first version, each a place in
  a damaged picture that nothing was written to, and only comparing on several threads showed them.
- **Codes that are none, numbers out of their range and slices with nothing in them break off,** where other decoders read on. The rest
  of a damaged picture is worth more than what is read out of step.
- **`Run::coded`** says all that hardware has to be told: parameters, where each slice lies, and what it is made of by our numbers.
- **`Run::read_ahead`** reads frames that come next beside the one that is wanted. Reading one frame can hardly be shared among threads (CABAC
  is one chain of numbers for each slice), but making its samples can: by rows, each a few blocks behind the one above.
- **Memory is used again** from frame to frame: new memory for each took as long as a good part of the decoding.
- **Threads only when the caller asks:** the `threads` feature is off by default, and only `src/parallel.rs` can make any. The picture, the
  error and the work are those of one thread (`tests/threads.rs`, and fuzzing).
- **Checked against** `FFmpeg` 8.0.1 and JM 19.1 (the reference decoder), to the last bit; H.264 leaves nothing open. On 2026-12-26 all 292
  streams at hand, among them those of the ISO that are of these profiles, were as `FFmpeg` has them, or JM where
  `FFmpeg` can't read them. They come without a licence to pass them on. So the tests have films of their own (`src/picture/made.rs`), drawn by
  lot with the decoder as a guide: whatever number may come next, comes. Of 1,000 such films all but 2 were the same by JM or
  `FFmpeg` as here, 804 by both; of the 2, JM stops partway, and no picture was told otherwise by both. (`FFmpeg` errs in films without
  loss whose colours have an offset, and JM at some edges between slices.) 58 of them are in `tests/films`, with the digest of what
  the reference makes of them. They found three faults that the 292 streams did not.
- **Speed,** measured on 2026-12-27: 35 ms for a picture of 1920 by 1080 at 8 Mbit/s on one thread, 14 ms on four, 12 ms on eight.
