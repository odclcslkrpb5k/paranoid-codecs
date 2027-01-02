# paranoid-indeo5

Indeo 5 (`IV50`) and Indeo 4 (`IV41`), which films of Windows and some of QuickTime had from the middle of the 1990s on: for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic
sites of its own. It charges all work before doing it. It depends on `paranoid-reel` from this workspace only.

```rust
use paranoid_indeo5::{Limits, Run};

let mut run = Run::new(Limits::default());
let said = run.push(&sample)?;                               // for each: headers only
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

Which of the two a film is, its samples say themselves: both are given to the same `Run`. Pictures are 4:1:0: one sample of each colour for each square of 16 pixels.

## Decisions

- **Where it comes from.** The wiki of multimedia.cx describes the heads, and how codes are made. It has neither the tables of runs and numbers, nor the steps, nor the transforms, nor how the four bands of a split
  picture come together. `FFmpeg`'s source, which has them, has another licence and was not read. They were measured: pictures were made whose bytes were chosen, and read by `FFmpeg` 8.0.1 as a closed box.
  Each step of Indeo 5 was found as the one number that fits all of several values, at each of the 64 places and each of the 24 levels; no place was left open. Those of Indeo 4 are products: one number for each place,
  times the level, in parts of 512; this gives all that was measured at all 32 levels.
- **Proved by the films themselves.** Most films store a sum over each band, and with each sum ours agrees: in seven films of Indeo 5 at hand, and in all 12,288 bands of the four of Indeo 4. That says more than that we do as `FFmpeg` does. So a band whose sum is another one
  makes the picture not `complete`.
- **Checked against** `FFmpeg` to the last bit: on films drawn by lot of all kinds of heads and codes (`src/tests.rs`), and on all pictures of ten of the twelve real films at hand. Of the eleventh its reader finds
  only the first picture. The twelfth is split:
- **Indeo 4 is checked the same way:** films by lot, with every transform, order and table there is, and three of the four films at hand are as `FFmpeg` has them to the last bit. The fourth is split too, and its sums show an error
  of `FFmpeg`:
- **In Indeo 4 the first value of a block goes on from that of the block before in all transforms.** `FFmpeg` has it otherwise where only rows or only columns are transformed (two of the four bands of a split picture). With
  its way none of the sums looked at in those bands agrees, and with ours all do, and so does the sum over the whole picture in those that were added up, after it is put together and cut to what a sample can be.
- **`FFmpeg` is not followed in films of Indeo 5 that are split into bands.** What it makes of the second band of light has in every other row something more than in the others, and this is not the same for
  every other sample. The film at hand stores a sum over its whole pictures. Without what `FFmpeg` adds, ours is less by nearly the same number in each (18,415 on average, and 271 more or less),
  with it by numbers that are three times as far apart; and the picture is smoother without. All else is as `FFmpeg` has it: where nothing is stored of that band, its pictures and ours are the same.
- **Not known: how the last bit is rounded there.** Ours is off from the film's sum by that number, which is a quarter of a step for each sample. 57,344 ways to round were tried, and none gives the sums. It cannot
  grow from picture to picture, as each is made of the bands of another and not of its samples.
- **Where a band is said to be empty** but to move as the first does, its blocks move. No description says so; the sums of 23 bands do.
- **When a step is told.** With a flag of the picture also for those blocks of the first band that have nothing stored, so that other bands can have the same; and a band takes them over only if it says that it has steps at all.
  No description says it; `FFmpeg` was asked.
- **Which picture a picture is made of.** One of kind 1 of the last that is of kind 0 or 1; those of kinds 2 and 3 of the last that is not of kind 3. Found by the sums. In Indeo 4 kinds 0 and 1 stand alone, 2 is as 2 and 4 as 3. So a player can leave out a part of a film.
- **Motions that lead outside** find the samples at the edge there. No film at hand has one, and `FFmpeg` refuses them.
- **What blocks are in Indeo 4** is told in the heads of bands, which a later picture need not tell again. So the heads of all bands are looked at when a sample is given, and pictures can be asked for in any order.
- **Refused as unsupported:** pictures of Indeo 4 that are made of two others (kind 3: no film at hand has one, and `FFmpeg` makes little of them), pictures in slices, more than four bands of light, bands of colours, transforms that nobody knows, and blocks of other sizes than films have. `FFmpeg` refuses these too, and no film at hand has them. What of a picture of Indeo 4 can be seen through is passed over.
- **A band that ends early** has the rest as in the picture before, or grey; and `complete` is false, as is that of what is made of it.
- **A picture in any order,** and what is kept, as in `paranoid-mpeg2`, whose [decisions](../mpeg2/README.md) hold here too. Every sample is shown in the order they are stored in.
- **Not followed: numbers far beyond any film's.** With numbers up to 1,000 times a step, one sample in 300 films drawn by lot was another than `FFmpeg`'s; why was not looked into. The tests draw them up to 500.
- **No threads:** films of that time are small.
- **Patents:** Intel had some on this. As with all video of that time, that is for the owner to judge before it is distributed.
