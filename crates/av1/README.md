# paranoid-av1

AV1 frames, those of AVIF's pictures and films, for untrusted files, held to the Paranoid standard. The crate has no `unsafe`
code and no panic sites of its own. It charges all work before doing it. Its only dependencies are `paranoid-pixels` and `paranoid-reel` from this workspace.

```rust
use paranoid_av1::{Decoder, Limits, decode, decode_metered, probe};

let info = probe(&units, Limits::default())?;          // size, depth, how colours are laid out and what they mean
let picture = decode(&units, Limits::default())?;      // picture.planes: light, and two colours; picture.complete
let picture = decode_metered(&units, Limits::default(), &mut work)?;
let mut film = Decoder::new(Limits::default());        // film.picture(&units_of_one_time)? for each, in order
let mut run = Run::new(Limits::default());             // or in any order: run.push(&units_of_one_time)? for each, and then
let picture = run.picture(which, |i| &samples[i], &stop)?;   // any of them; `stop` may be set by another thread
```

With the `threads` feature, `decode_choice_threads`, `Decoder::on_threads` and `Run::on_threads` do the same on as many threads as are asked for.

It takes the units of a frame ("OBUs"), as they are in AVIF and in `.obu` files. It has all that AV1 has: 8, 10 and
12 bits; colours at all places, half of them or a quarter, or none; frames without loss; palettes, copied blocks, light that
colours follow; blocks of one or two other frames, of any size, moved, warped and mixed in every way there is; all filters,
frames that are stretched, and grain. Planes are given as they are stored: what colours they are is for who reads the container.

## Decisions

- **`decode` gives the first picture;** those after it are not looked at. A `Decoder` gives each, from the units of one time (a sample
  of a film). It holds up to eight frames for those to come: together with the one being decoded they are within `max_pixels`.
- **`Run` gives any picture of a film, in any order** (for a player that seeks). The headers alone say which frames each is made
  of; it decodes those that are not held, and nothing else, without copies or grain. There are no saved states: a frame is only
  its own data and the frames its header names, so that seeking, stepping back, and going on after a stop are all the same. What
  is held is within `max_pixels`, and what was of no use for longest goes first; no picture needs more than nine frames at once.
  `stop` is looked at for each row of squares of 64 or 128. A `Said` tells where a run can begin, and which pictures there are
  made of frames that were never read; those are refused, not shown wrong. `Run::needs` says how many frames and pixels are still
  to be decoded for a picture, without decoding any; `Run::held` and `Run::let_go` are for one who has several runs and one budget
  for them all, and `Run::set_max_pixels` for one whose budget changes. With `Run::picture_by` and `Run::let_go_by` the caller says which
  pictures it wants next, as in a film that goes back what comes next was of use longest ago (crates/reel/README.md). What is in the eight places after the last sample read counts as much as the next one would: any frame may ask for it, however long ago it was shown. `Run::picture_told` tells before each frame how
  many are left, so that a player can time them and tell whether a picture will come soon enough. `max_work` is for each picture, as a film may be of any length. All films of the tests are read forwards,
  backwards and at random, with much room and little, and are the same as from a `Decoder`. Measured on 2026-12-26 on a busy
  machine, with 250 pictures of 1280 by 720 of which only the first needs no other (`tools/seek`): 0.4 ms for one that is held or
  whose neighbours are. One of which nothing is held takes as long as all before it: `aomenc` names nearly every frame as one that
  others may use, so that hardly any can be left out.
- **Of a picture in layers the last,** which is the sharpest, or the one that `Choice` names. Where that is damaged or over a limit
  the last whole one is given instead, and `more` says why.
- **A frame that needs one that is not there is refused;** one made of damaged frames is shown, and `complete` is false.
- **A tile that is damaged is shown as far as it goes,** and so are all others: each is read by itself. What is not there is
  grey, and `complete` is false. A tile that does not end as it has to is damaged somewhere, though nothing else tells.
- **A frame is made in rows of squares,** each in a small buffer of the thread that makes it, and filtered there: a row's last lines wait for the row
  below, and what others need of it as it was before a filter is kept for them. *Why:* going over a whole frame once for each filter fetches all of it
  from memory each time. Frames with copied blocks (which may be far away) and stretched ones are made whole, and then filtered.
- **Threads work at several frames at once** (`crew` in `paranoid-reel`): a `Run` reads one while others are made, and makes one of another that is not
  done yet, row by row behind it. *Why:* the tiles of a frame can be read at once, but most films have few, and they take unlike times. A `Decoder`,
  which gets one frame after the other, shares its tiles and its rows among threads.
- **`Run::read_ahead`** lets the frames after the wanted one be begun by threads that would have nothing to do. They cost what they cost when they are
  asked for, not before; and what is wrong with them is said then.
- **Threads only when the caller asks:** the `threads` feature is off by default, and only `src/parallel.rs` can make any. The picture, the error and the
  work are those of one thread (`tests/threads.rs`, and fuzzing); what there is no room for is done in its turn. Vectors of frames before, stretching
  and grain are on one thread. There is one thread for each 16,384 pixels at most.
- **Checked against** dav1d 1.5.3 to the last bit: on frames of `aomenc` and `avifenc` with each tool they have
  (`tests/conformance.rs`); and on 2026-12-24 on 392 sample files of libavif, Netflix, Microsoft and others, 414 made ones, with
  the filters and without. One differs, which has a tile missing on purpose. On the same day 89 films and layered pictures
  (23 of libavif's, Netflix's and Link-U's samples, 41 made with `aomenc`'s tools one by one, 25 of layers): every frame shown is the
  same. No file has intra-only frames in the middle, switch frames, vectors of whole samples only, or references said the short way:
  those are by the specification's text alone. How far a warp may slant no encoder shows, and a test of its own has it.
- **Speed,** in pictures a second, copied out, by a `Run` with four frames begun ahead (2026-12-28, i7-6700T with 4 cores, five parts of three films with 4 or 8 columns
  of tiles, the best of three turns; `examples/seek.rs`, `forward`). In brackets: how long the slowest twentieth takes at least, in ms; those are pictures for which several frames have to
  be decoded.

  | Film | 1 thread | 4 threads | 8 threads |
  |---|---|---|---|
  | 1080p, from 780 | 40.4 (110) | 98.1 (35) | 100.8 (37) |
  | 1080p, from 120 | 20.7 (239) | 58.2 (62) | 60.7 (80) |
  | 1080p, another, from 1201 | 24.0 (212) | 60.9 (60) | 63.5 (62) |
  | 1080p, the same, from 2240 | 20.0 (284) | 56.8 (84) | 60.9 (78) |
  | 2160p | 5.2 (485) | 15.0 (229) | 16.1 (247) |

- **Filters are done in 16 bits, though their sums have more:** the upper bits of all samples are filtered apart, and what they leave of a sum is known by its lower 16 bits. So a
  processor does eight at once without anything written for it, and without `unsafe`. That nothing is lost by it is shown by tests with the largest taps and samples
  (`filters_in_16_bits_are_those_of_the_standard`, `sums_that_do_not_fit_are_black_or_white_all_the_same`): no film at hand has a sum of restoration that is too large.
