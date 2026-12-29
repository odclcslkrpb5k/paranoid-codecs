# paranoid-theora

Theora video, as of old Ogg films (`.ogv`), for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic
sites of its own. It charges all work before doing it. Its only dependency is `paranoid-reel` from this workspace.

A film, any picture of it in any order:

```rust
use paranoid_theora::{Limits, Run};

let mut run = Run::new(&head, Limits::default())?;       // the three packets of its head as one, as Matroska has them; or `Run::of`
let said = run.push(&sample)?;                           // for each: some bits only
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

A sample of no bytes shows the frame before again; one that is missing is told with `Run::lost`. Planes are given as they are stored, a byte
a sample, colours at half the columns and rows, at half the columns, or whole (`Head::halves`), and cut to the part that is to be shown.

It has all of the Theora I specification (March 2017) for version 3.2 of the format, which is all that was ever used in films.

## Decisions

- **A picture in any order.** The second bit of a frame says whether it begins anew; if not, it may be made of the frame before and of the last
  that began anew. `paranoid-reel` says from that what is to be decoded and what is kept. A picture needs three frames with itself at most, but
  all those since the last that began anew have to be made: with `libtheora`'s usual distance that may be 64 or more.
- **A frame's numbers are all read before its samples are made,** as they are stored: the first of all blocks, then the second of all.
  That takes 128 bytes a block, once for a film.
- **Rows are the lowest first,** as the format counts them, and are turned round when a picture is given out: so what is written here
  can be read beside the specification.
- **The transform is as it is written, to 16 bits.** Where numbers are so large that they do not fit, `FFmpeg` goes on with 32 bits
  and differs; no encoder makes such numbers. The test beside it follows the text step by step, with numbers of any size.
- **Edges are smoothed a row behind.** The order matters where edges cross; a row's edges touch nothing that a row further up has yet to
  change, so frames come out as if all were made first.
- **An odd offset** of what is shown gives as many samples of colours as belong to any sample that is shown (4.4.4): one more than half.
- **Damage:** a frame that ends too early keeps all numbers that were there, and what was not told of is as if it were 0; `complete` is false then, and
  for all that is made of it. The format has no sums: a changed bit in the middle is most often not noticed.
- **`Said`** tells where a run can begin, and which pictures are not sound because something they may be made of was lost.
- **Reading a head is not charged:** it is at most some 25 KB of tables and 80 books of 32 codes, whatever it says.
- **VP3,** of which Theora was made, is not read: its films have no head, and other rules for where rows and edges are. None was asked for.
- **No threads.** Films of this kind are small.
- **Limits:** a side of 2^14, 200 MP for all that is held at once, and work.
- **Checked against** `FFmpeg`'s own decoder, to the last bit, while the tests run: films that `libtheora` makes with each kind of colours
  (`tests/films.rs`), and films made by lot, whose heads say anything they can, with books, tables and ranges of their own, and whose frames
  have all kinds of blocks, vectors and codes (`tests/lots.rs`).
