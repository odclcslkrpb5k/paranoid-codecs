# paranoid-prores

Apple ProRes (SMPTE RDD 36), the video that cameras record and editors work with, for files that nobody vouches for. Held to the Paranoid standard: no
dependencies but `paranoid-dct`, no `unsafe` code, no panics.

```rust
let decoder = Decoder::new(Limits::default()).on_threads(threads);  // (with the feature `threads`)
let info = decoder.info(sample)?;                                   // from its first 160 bytes
let picture = decoder.picture(sample, &stop)?;                      // planes of 10 or 12 bits, as they are stored
let next = decoder.picture_in(sample, &stop, Some(picture))?;       // in the memory of one that is wanted no more
```

It has all six kinds, 422 Proxy to 4444 XQ, whole pictures and fields, and alpha of 8 and 16 bits. ProRes RAW is another format, and not published.

## Decisions

- **No `Run`, unlike other codecs of films here.** *Why:* each picture stands for itself, so that there is nothing to keep, to plan or to doubt.
- **12 bits for 4:4:4, 10 for 4:2:2.** *Why:* the format does not say how many bits a sample has; Apple says that these are what the kinds are made for, and
  `FFmpeg` has the same. Rounding is done once, at the end.
- **Samples are not cut to 4..1019**, which some links between machines need, and the whole range is given. *Why:* a player has no such link; `FFmpeg` cuts.
- **The transform is that of `paranoid-dct` with finer steps** (`fine`): annex A of the standard only says how near one has to come.
- **Slices are shared among threads by rows of macroblocks.** Each says where the next one is, so nothing has to be read to divide them. Each thread
  takes the next row that nobody has, so that none waits for one that has more to do. Threads only when the caller asks.
- **`picture_in` takes the memory of a picture that is wanted no more.** *Why:* the 33 MB of a picture of 3840 by 2160 are new memory otherwise, which the
  system has to clear first, on one thread. What was in it is never seen (`tests/conformance.rs`, and fuzzing).
- **Codes of up to 9 bits are looked up**, in tables that the compiler makes of the standard's own rules; longer ones are worked out. A test holds one to
  the other.
- **Of a slice that is damaged, what comes before the damage is shown,** and grey if its head is, or, of alpha, opaque; `Picture::complete` is false, and all others are as they
  were. *Why:* each stands for itself, and there is no
  picture before to take anything from.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on films by its encoder of every kind: the standard lets a transform be a little off, and `FFmpeg`'s is
  another, so samples may differ by one, or by two of 12 bits, and not to one side. Alpha, which has no transform, is the same to the last bit.
- **The table of annex A** of the standard, which says how far off a transform may be, is one of the tests of `paranoid-dct`.
- On threads the picture is the same (`tests/threads.rs`, and the fuzz target).
- **Speed,** measured on 2026-12-28 on an i7-6700T (four cores), with 422 HQ by `FFmpeg`, by `picture_in`, in ms a picture. In brackets what it took before
  that day.

  | Film | One thread | Four |
  |---|---|---|
  | 1920 by 1080, 7.1 Mbit a picture | 25 (56) | 6.3 (21) |
  | 3840 by 2160, 21 Mbit a picture | 71 (173) | 20 (70) |

  Built for `x86-64-v3` it takes 25 to 35% less.
