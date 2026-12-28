# paranoid-prores

Apple ProRes (SMPTE RDD 36), the video that cameras record and editors work with, for files that nobody vouches for. Held to the Paranoid standard: no
dependencies but `paranoid-dct`, no `unsafe` code, no panics.

```rust
let decoder = Decoder::new(Limits::default()).on_threads(threads);  // (with the feature `threads`)
let info = decoder.info(sample)?;                                   // from its first 160 bytes
let picture = decoder.picture(sample, &stop)?;                      // planes of 10 or 12 bits, as they are stored
```

It has all six kinds, 422 Proxy to 4444 XQ, whole pictures and fields, and alpha of 8 and 16 bits. ProRes RAW is another format, and not published.

## Decisions

- **No `Run`, unlike other codecs of films here.** *Why:* each picture stands for itself, so that there is nothing to keep, to plan or to doubt.
- **12 bits for 4:4:4, 10 for 4:2:2.** *Why:* the format does not say how many bits a sample has; Apple says that these are what the kinds are made for, and
  `FFmpeg` has the same. Rounding is done once, at the end.
- **Samples are not cut to 4..1019**, which some links between machines need, and the whole range is given. *Why:* a player has no such link; `FFmpeg` cuts.
- **The transform is that of `paranoid-dct` with finer steps** (`fine`): annex A of the standard only says how near one has to come.
- **Slices are shared among threads by rows of macroblocks.** Each says where the next one is, so nothing has to be read to divide them. Threads only
  when the caller asks.
- **Of a slice that is damaged, what comes before the damage is shown,** and nothing of it if its head is; `Picture::complete` is false, and all others are as they
  were. *Why:* each stands for itself, and there is no
  picture before to take anything from.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on films by its encoder of every kind: the standard lets a transform be a little off, and `FFmpeg`'s is
  another, so samples may differ by one, or by two of 12 bits, and not to one side. Alpha, which has no transform, is the same to the last bit.
- **The table of annex A** of the standard, which says how far off a transform may be, is one of the tests of `paranoid-dct`.
- On threads the picture is the same (`tests/threads.rs`, and the fuzz target).
