# paranoid-svq3

Sorenson Video 3 (`SVQ3`), which most films of `QuickTime` had from 2001 to 2005, film trailers above all: for untrusted files, held to the Paranoid
standard. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. It depends on `paranoid-reel` and `paranoid-inflate` from
this workspace.

```rust
use paranoid_svq3::{Limits, Run};

// What the file says of its pictures: `size` and `setup(*b"SMI ")` of a track of `paranoid-film`. A file may have no `SMI `: then nothing (`&[]`).
let mut run = Run::new(Limits::default(), size, &setup)?;
let said = run.push(&sample)?;                               // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
let place = run.place(which);                                // as which of all samples it is seen, if the file has no times
```

## Decisions

- **Where the numbers come from.** The format was made from a draft of H.264, ITU-T H.26L, whose fifth test model (TML-5) is public: its scales, codes, orders and
  patterns are those of that text. What Sorenson made otherwise, and how pictures are put together, is described in the wiki of multimedia.cx, and was measured where that says nothing: films
  were read by `FFmpeg` 8.0.1 as a closed box, and a prototype changed until all samples were the same. `FFmpeg`'s own source, which has another licence, was not read.
- **Checked against** `FFmpeg` 8.0.1 to the last bit: on films drawn by lot of every kind of picture, macroblock and piece (`src/tests.rs`), and on 17 real films from its collection with some
  25,000 pictures, but for what the next two points say.
- **`FFmpeg` slips once, and is not followed.** In a macroblock between two others that has no motion of its own, colours are the mean of both. Of parts that are 4 samples wide, whose colours are
  2 wide, `FFmpeg` takes only the later one where both parts of a motion are halves. Nothing in the format says so, and nothing is made of such pictures; so here it is the mean, like everywhere else. With that
  slip imitated, every picture was the same.
- **How much of a motion a picture between two others takes** was measured: in 506 cases (distances of 2 to 5 pictures, and motions of up to 6 samples) exactly one answer gave `FFmpeg`'s
  picture each time, and one rule gives all of them: the part in twelfths of a sample, cut off, and then the nearest half. The films alone had not shown it: a simpler rule is wrong in few blocks only.
- **Pieces stand for themselves.** The description says that what is outside of a piece counts as not there. `FFmpeg` holds to that for the ways of blocks, but makes whole macroblocks out of samples of
  other pieces. Nobody can say which is right: in all 17 films every picture is one piece. Here nothing of another piece is used (but for
  one sample, where what is above and what is on the left are both there, and the corner between them is not), and films of several pieces are only compared with themselves.
- **A picture that ends early** is shown, with the rest as in the one before, and `complete` is false, as is that of what is made of it. One film has one: `FFmpeg` leaves that picture out.
- **Protected films** carry a small picture as their mark. A remainder of its bytes is mixed into four bytes of each piece. It is no secret, and who made the film wanted it seen: they are read like all others.
- **Four bits of each head, and a few of the film's,** are not known. They are skipped, as nothing depends on them in any film at hand. So is a 25th kind of macroblock made of nothing else: no film has
  it, and the piece ends there.
- **A picture in any order,** and what is kept, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too.
- **Samples use all 256 values,** as in JPEG, and not 16 to 235.
- **No threads yet.** Films have one piece a picture, and the largest take some 2 ms.
- **Patents:** the films are from 2001 to about 2007. As with all video of that time, that is for the owner to judge before it is distributed.
