# paranoid-vp6

VP6 video, On2's, as of Flash films from 2005 on and of older AVI files, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and
no panic sites of its own. It charges all work before doing it. Its only dependency is `paranoid-reel` from this workspace.

A film, any picture of it in any order:

```rust
use paranoid_vp6::{Limits, Run, Shape, flash};

let (part, _) = flash(&samples[0])?;                     // Flash films only: a byte before each frame
let mut run = Run::new(Limits::default(), Shape { from_below: false, part });
let said = run.push(frame(0))?;                          // for each: the header only
let picture = run.picture(which, |i| frame(i), &stop)?;  // any of them; `stop` may be set by another thread
```

Planes are given as they are stored, a byte a sample, colours at half the columns and half the rows.

A frame does not say which way up it is, nor how much of its squares is to be shown. The file does: in AVI (`VP60`, `VP61`, `VP62`) the lowest row comes first, and
the size is the file's; in Flash (`VP6F`) neither is so, and a byte before each frame says what to leave out. `Shape` takes both. Flash's
films with transparency (`VP6A`) are two films in one: `split` gives the samples of each, and the light of the second says how much the first covers.

It has versions 6.0, 6.1 and 6.2, both profiles, numbers stored with probabilities or as whole bits, the golden frame, and pictures of two fields.

## Decisions

- **Built from On2's own description** ("VP6 Bitstream & Decoder Specification", 1.02, 2006), which is public by now though it is marked as confidential; the
  owner of this repository decided that it may be used. All tables were taken out of its text by a program.
- **Where that text is wrong or silent, films decide.** `FFmpeg`'s decoder was read for how it behaves there, and nothing was copied:
  - a vector is long where the bit says 1; of the three sets for kinds of squares the second is for "no vectors near" and the third for "one"; and the first table of
    how often they come has its pairs the other way round;
  - the table of how much edges are smoothed is VP3's in the text. With the right one, a film's last picture before each key frame is nearer to that key frame: in
    parts that stand still, in 11,610 blocks against 6,945. Its numbers were measured (docs/provenance.md);
  - which samples decide between two taps and four: those of the vector cut off towards 0, not rounded down. The same test says so, 9,287 to 7,124;
  - version 6.0 has shorter transforms for blocks of few numbers, one of which loses a number. Encoders had the same fault, so it has to be so.
- **Pictures of two fields** are not in the text at all. The order of their numbers was measured. In a square whose rows are of two fields `FFmpeg` 8.0 smooths the
  colours two rows too high; here it is where the block is. No sample of the film at hand differs by more than 1 for it.
- **No limit is none:** where the text says that a longest vector of 0 means any length, `FFmpeg` takes a half sample. No film at hand has it.
- **A picture in any order.** Headers alone say what a frame may be made of, so `push` needs no pixel. `paranoid-reel` says from that what is to be decoded and
  what is kept.
- **Probabilities are kept as changes.** Each header changes some of 604 numbers that hold from then on. Only the changes are kept, and all are written down once
  there are 1,200 of them.
- **Edges are smoothed in what a block is guessed by,** never in a frame: so a frame is used as it was made, and only blocks that need it take that work.
- **What a picture shows does not hang on what was there before it.** A square that is made of a frame that is not there is as if that were grey; `complete` is
  false then, and for all that is made of it. The same comes out in any order, with any memory (`tests/run.rs`, and fuzzing).
- **Damage:** where the data ends too early, the squares after that are as they were in the last frame. `complete` says so. As in all arithmetic coding, a changed
  bit in the middle is most often not noticed.
- **No threads:** each square is read with what those before it left.
- **Limits:** a side of 2^14 (more than a header can say), 200 MP for all that is held at once, and work. A picture needs up to three frames with itself.
- **Checked against** `FFmpeg` with seven real films of all versions, 7,488 pictures, all right to the last bit but for what is said above of colours in two fields
  (2026-12-31). They are not kept here. Kept are films made by lot (`tests/lots.rs`).
