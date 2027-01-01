# paranoid-vc1

VC-1 video (SMPTE ST 421): the films of Windows Media Video 9 (`WMV3`), and of its later kind for discs and broadcasts (`WVC1`), for untrusted files,
held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. It depends on
`paranoid-reel` from this workspace.

```rust
use paranoid_vc1::{Limits, Run};

let mut run = Run::new(Limits::default());
run.setup(&headers)?;                                    // WVC1: what the container has apart from all samples, or `dvc1`
run.setup_simple(&four_bytes, (width, height))?;         // WMV3: so little is said of those
let said = run.push(&sample)?;                           // for each: headers only, some microseconds
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
let place = run.place(which);                            // as which of all samples it is seen, if the file has no times (AVI)
```

It has the simple, the main and the advanced profile with all their tools: pictures between others, four motions to a macroblock, light that changes
from one picture to the next, slices, and films of fields, whether each field is a picture or both are told together. It has the films of
the encoder from before the standard too. Pictures that a film of the main profile stores half as wide or half as high come so, for the caller to
stretch. Not read, and said by name: WMV 9's "complex" profile. WMV 7 and 8 are other formats, of which nothing is published.

(Patents: VC-1 had many. Whoever distributes a program with it has to look at where that stands.)

## Decisions

- **A picture in any order,** and what is lost, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too.
- **The standard, where `FFmpeg` differs.** No encoder of VC-1 is at hand, so all is checked against `FFmpeg` 8.0.1's decoder, its plain path (that with a machine's
  special instructions gives other samples now and then). It differs from the text of the standard in these, each of which was found and named:
  - The main profile's filter at the edges of blocks leaves out the three exceptions of §8.6.4.1, and motions taken from the later picture are
    not kept near the picture (figure 68). (What films by Microsoft's own encoder show speaks for the standard, if weakly.)
  - Of `DQUANT` 2, that the edges of a picture have another scale, nothing is known to it.
  - Colour motions without quarters (`FASTUVMC`) are rounded away from zero for the second of two motions, and after the half line between two fields is added
    where a macroblock has one motion, but before where it has four. In frames of two fields only the second of two motions is rounded, where none is to be.
  - Pictures with half the contrast (`RANGEREDFRM`) that are made of others are never made whole: even one in which nothing changes comes out paler.
  - Marks between rows (`SYNCMARKER`, §8.8) are not known to it, and motions of a progressive picture in a film of fields can be read with the reach of
    the picture before.
  - Of an earlier picture made of two fields, lines far above or below are taken from the wrong field; and with a change of light the first line of a
    whole picture is changed as if it were of the other field.
  - After a picture that only repeats the last, the change of light from before it stays.
  - Where the order of the two fields changes from one picture to the next, "direct" motions come from the wrong field.
- **Three things the standard leaves open, or says in two ways,** are as `FFmpeg` has them: where macroblocks of fields and of whole
  frames meet, those lines are made smooth together that lie beside each other in the picture; a second motion can't say that its macroblock has none; and in a
  picture one macroblock wide the block above is asked for the motions of the right blocks as well (figure 54, against a sentence of §8.3.5.3.2).
- **Films of the encoder from before the standard** (the last bit of the four bytes is 0) are read as they were written: each block says again which half of it has
  numbers, and the first motion of a row is guessed from the last macroblock of the row above. Neither is published. Both were found by trying, and with
  them all pictures of such films are the same as `FFmpeg`'s.
- **Drawn by lot, not encoded.** `src/made.rs` makes films of nothing but chance: where the reader finds something that makes no sense, the bits from that macroblock on
  are drawn again. So they have all that can be said, as often as it is short. That found mistakes here that no real film at hand had shown,
  and most of the above there.
- **What arrives is read as far as it makes sense.** The rest of a slice is as in the picture before, and `complete` is false.
