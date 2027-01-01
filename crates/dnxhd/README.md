# paranoid-dnxhd

Avid's DNxHD and DNxHR (SMPTE ST 2019-1, "VC-3"), the video that editors work with, for files that nobody vouches for. Held to the Paranoid standard: no
dependencies but `paranoid-dct`, no `unsafe` code, no panics.

```rust
let decoder = Decoder::new(Limits::default()).on_threads(threads);  // (with the feature `threads`)
let info = decoder.info(sample)?;                                   // from its head
let picture = decoder.picture(sample, &stop)?;                      // planes of 8, 10 or 12 bits, as they are stored
let next = decoder.picture_in(sample, &stop, Some(picture))?;       // in the memory of one that is wanted no more
```

It has all kinds of the standard: DNxHD for discs and broadcasts, whole pictures and fields, and DNxHR of any size, from LB to 444; 4:2:0, 4:2:2 and 4:4:4, and
alpha, stored as waves or without loss.

## Decisions

- **No `Run`, unlike other codecs of films here.** *Why:* each picture stands for itself, so that there is nothing to keep, to plan or to doubt.
- **4:4:4 that says it is RGB is given as RGB,** also where its blocks hold light and two colours, turned by the numbers of formula 9.2 as they stand. *Why:* so the
  standard has it, and a film of 2015 that `FFmpeg` cannot have made is stored so. What `FFmpeg` 8.0.1 writes differs from that in two ways, and nothing in a picture tells
  its films from others. What it makes of light and two colours has the mark of RGB, but its colours span 448 to each side and not 438: so they come out 2% too strong.
  And what it makes of RGB has no mark, and green, blue and red in place of light and colours, of all of the range: a caller can know these by the range that the
  film says (`is_full` of `paranoid-film`, from MOV's `ACLR`).
- **Numbers are put in the middle of their steps,** as formula 10.1 of the standard has it, in all its editions since 2008. `FFmpeg` 8.0.1 puts them at
  three quarters. *Why:* beside that it is the standard: of a picture of noise that `FFmpeg` had encoded at 185 Mbit/s, ours was nearer to what it was made
  of, 39.2 dB instead of 38.5.
- **The kind 1271 (DNxHR HQX) has the weights of 1241,** and not those of 1235, which table D.1 of the standard says. *Why:* of a film of a test card with
  12 bits, each bar is even up to its border with them, to half a step of 4096, and with the others off by 7 to 18. `FFmpeg` has the same.
- **DNxHD of 1440 or 960 samples a line has as many,** whatever its head says. *Why:* some writers say 1920 there, which is how wide it is shown. The
  shape of a pixel is told beside it.
- **Red, green and blue come as such,** also where a macroblock is stored as light and two colours, which each says for itself; they are turned before they are
  rounded. *Why:* a caller could not do it after us.
- **The transform is that of `paranoid-dct` with finer steps** (`fine`).
- **Rows of macroblocks are shared among threads.** The head says where each begins, so nothing has to be read to divide them. Each thread takes the next
  row that nobody has, so that none waits for one that has more to do. Threads only when the caller asks.
- **`picture_in` takes the memory of a picture that is wanted no more,** which the system would have to clear first. What was in it is never seen
  (`tests/conformance.rs`, and fuzzing).
- **Codes of up to 10 bits are looked up,** and the others, which all begin with the same ones, in a second table. The compiler makes both of the
  standard's codes, which a test proves complete.
- **Of a row that is damaged, what comes before the damage is shown,** and then grey, or, of alpha, opaque; `Picture::complete` is false, and all other rows
  are as they were. *Why:* there is no picture before to take anything from.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), made to put numbers where that does: of every kind that it encodes, and of pictures drawn by lot, which have codes
  of all lengths. Samples differ by one at the most, or by four of 12 bits, or of what was turned into red, green and blue: both round a transform in their
  own ways. How near ours is to the formula is a test of `paranoid-dct`.
- **What `FFmpeg` does not read** (4:2:0, alpha, and red, green and blue in the same picture as light and two colours) is compared with what it was made of, or with
  pictures of other kinds that have the same numbers in them.
- **Films of editors and cameras,** of the kinds 1260, 1270, 1271 and 1274, by eye and by how smooth they are where blocks meet.
- On threads the picture is the same (`tests/threads.rs`, and the fuzz target).
- **Speed,** measured on 2027-01-01 on an i7-6700T (four cores) with noisy pictures by `FFmpeg`, by `picture_in`, in ms a picture:

  | Film | One thread | Four |
  |---|---|---|
  | 1920 by 1080, 10 bits, 7.3 Mbit a picture | 24 | 6.5 |
  | 1920 by 1080, 8 bits, 1.5 Mbit a picture | 7.6 | 2.1 |
  | 3840 by 2160, 8 bits, 29 Mbit a picture | 98 | 26 |
