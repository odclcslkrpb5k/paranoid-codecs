# paranoid-mjpeg

Motion JPEG for files that nobody vouches for: films of which each picture is a JPEG, or two, one for every other line. Digital cameras recorded so for
years; so did the cards that brought television into computers, QuickTime (Photo JPEG, and Motion JPEG formats A and B) and Avid's programs. Held to the
Paranoid standard: no dependencies but `paranoid-jpeg`, no `unsafe` code, no panics.

```rust
let decoder = Decoder::new(Limits::default()).in_film(width, height);   // as the film has them: a player should always say it
let decoder = decoder.with_first(First::Bottom);                        // only where the film says which field is stored first
let info = decoder.info(sample)?;                                       // from its markers, without decoding
let picture = decoder.picture(sample, &stop)?;                          // planes as they are stored
let next = decoder.picture_in(sample, &stop, Some(picture))?;           // in the memory of one that is wanted no more
```

Not here: Motion JPEG without loss (T.81 annex H, which Pegasus sold), SP5x and AMV (JPEG without any head, by the makers of small cameras and players), and
films that are stored upside down.

## Decisions

- **No `Run`, unlike most codecs of films here, and no threads of its own.** *Why:* each picture stands for itself, so there is nothing to keep or to plan;
  and a player that wants several at once gives each thread its own sample (`Decoder` is `Copy`).
- **It is a crate of its own, not a part of `paranoid-jpeg`.** *Why:* what is here is of films only, and viewers of images need none of it.
- **Two JPEGs in a sample are two fields if each is half as high as the film.** Without the film's size, two of the same size are. *Why:* some cameras put
  a small picture first, and others a second one after it.
- **Which field is stored first:** the film's word (`with_first`), then the sample's own (`AVI1`), then Avid's kind of television (525 lines: the lower
  one), then the upper one. *Why:* the films that were looked at (Matrox, Pegasus) are smooth so and combed otherwise. `FFmpeg` takes the
  lower one for all AVI, which is right for one file of its tests, whose own word is wrong: a player may let people choose.
- **Avid's lines above the picture are left out,** 10 or 16 of them: what the film's height leaves over. Its levels are those of television
  (16 to 235), and a second pair of JPEGs is how much is seen of what is behind; it is given the other way round, as `alpha`.
- **Levels are 0 to 255** otherwise, unless a comment says `CS=ITU601`. *Why:* cameras do so. Television cards may not, and nothing in their files tells.
- **A field without the other stands for both,** and `Picture::complete` is false. *Why:* every other line grey is worse.
- **Tables of codes that are left out are the usual ones** (T.81, K.3.3), and an image without its end marker is whole if its scans are. *Why:* most
  cameras leave out the first, and Avid the second.
- **Format B is made into the JPEG that it is without its markers,** and read as one. *Why:* one decoder for hostile data is enough.
- **A whole picture is not copied:** a plane may have a longer `stride` than `width`, and begin later than its memory.

## How it was tested

- **21 films** from cameras, cards and programs (samples.ffmpeg.org, not in this repository), the first 12 pictures of each: all samples are within 1 of
  `FFmpeg` 8.0.1's, whose transform is another, with the size, lines and fields it has; but for the order of fields above.
- **`tests/pictures.rs`** puts samples together out of `cjpeg`'s images in all of these ways, and holds each line to that of the image alone; and
  compares films by `FFmpeg` with what it reads itself.
- Fuzzed (`fuzz/fuzz_targets/mjpeg.rs`).
