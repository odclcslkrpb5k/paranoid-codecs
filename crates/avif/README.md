# paranoid-avif

AVIF pictures and films, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of its own.
It charges all work before doing it. It depends on `paranoid-av1`, which reads the frames, and `paranoid-heif`, which reads the boxes and
makes the picture, both of this workspace.

```rust
use paranoid_avif::{Frames, Limits, Look, Way, decode, decode_light, decode_metered, metadata, probe, profile};

let info = probe(&bytes, Limits::default())?;          // size as shown, depth, grey, alpha, colours, whether it is HDR
let image = decode(&bytes, Limits::default())?;        // image.raster: grey or RGB, straight alpha last; image.missing
let icc = profile(&bytes, Limits::default())?;         // if there is one, decode gives colours as they are stored
let notes = metadata(&bytes, Limits::default())?;      // Exif and XMP, as they are stored
let image = decode_metered(&bytes, Way::Stored, Limits::default(), &mut work)?;   // never made sRGB
let (light, missing) =  decode_light(&bytes, Limits::default())?;                 // as floats: 1 is the white of a page
let mut film = Frames::new(&bytes, Way::default(), Limits::default())?;           // film.next_frame()?: image and milliseconds
```

With the `threads` feature, `decode_metered_threads` is `decode_metered` on as many threads as are asked for.

It reads frames and grids of them, with alpha for all or for each; 8, 10 and 12 bits; every layout of colours; data in one part
or many. It cuts, turns and mirrors a picture as the file says, so an Exif orientation is not to be applied again.

## Decisions

- **Exif and XMP are given as they are stored** (`metadata`): see `paranoid-heic`, it is the same code.
- **Colours are made sRGB** where the file says by numbers that they are others (Display P3, BT.2020...), unless it has an ICC
  profile: then they are as stored, for who reads the profile. Films' ways of storing light (BT.709's) are taken for sRGB's, as
  browsers do.
- **HDR (PQ and HLG):** the white of a page is 203 candelas a square metre (BT.2408), HLG is as on a screen of 1000. What is brighter
  is made darker by degrees; `Way::Shown` takes another look, `decode_light` gives all.
- **Colours stored for fewer places than pixels** are between the nearest, as in libavif's own way (its faster one is less exact).
- **What is damaged or missing is grey,** in a frame or a grid. Alpha that cannot be read is left out: all is seen.
- **A grid is no larger than its frames fill,** whatever it says; of a layered one the first layers may be smaller than the rest.
- **`missing` says why a picture is not whole:** `damaged`; `limited`, where a sharper picture is over the limits; or `left_out`, where
  the file may be sound but has something that is not known here.
- **Of a picture in layers the sharpest is shown,** or the one the file means (`a1op`, `lsel`). Where that is damaged or cut short the
  last whole one is, which may be smaller than `probe` says; in a grid it is made as large as the others.
- **Films: `Frames`,** one picture at a time, each with its milliseconds; `count` and `Info::plays` say how many and how often. `decode`
  gives the picture by itself, or the first of a film that has none. A film that does not say how often it plays does for ever, as
  in browsers. One cut short ends where its data does. Pictures are as large as they are stored; `Info::film_size` is what all are to be
  shown as (libavif stretches them to that), for a film may begin with smaller ones.
- **A file with no picture named, or none that can be read,** shows the first item that is one. If it names one of a kind that is not known here,
  `missing.left_out` says so.
- **Not used:** gain maps, depth, thumbnails, sound, and how a film's track is turned or cut.
- **Threads only when the caller asks,** as in `paranoid-jpeg`: the `threads` feature is off by default, and only `src/parallel.rs` of
  `paranoid-heif` can make any. So many frames of a grid are read at once, and of every picture so many bands of rows are made RGB. Of a
  single frame so many tiles are read at once (`paranoid-av1`; `avifenc` makes 8 of 9 megapixels unless told otherwise). `Frames::on_threads`
  reads each picture of a film so too, one after the other. The picture, what is missing and the work reported are those of one thread (`tests/threads.rs`): a frame read before
  its turn is only taken if no limit was met and there is still as much work left as it was, and else read again. All frames held
  at once are no larger than one may be; a file over the limit of work may have cost as many times that as there are threads.
  A grid of over 1024 frames is read on one
  thread, as a small file may have 65,536 that are not there, and beginning threads is counted by no limit. Measured on 2026-12-24 with 9 megapixels in 12 frames, on 1 to 5 threads: 402, 240, 179, 144 and 191 ms; and on
  2026-12-25 in one frame of 8 tiles, on 1 to 4: 359, 229, 182 and 157 ms (368, 334, 322 and 315 before a frame was divided).
- **Films on threads** (measured on 2026-12-25, ms a frame on 1, 2 and 4 threads): 1280×720 19.8, 12.5 and 7.9; 480×270 4.9, 3.9 and 3.4, but
  20.6, 22.3 and 22.6 where six other processes wanted the same two cores. A least size for threads was tried and left out: it cost as much
  on a quiet machine as it saved on a busy one. Only the caller can know which it is; for small films on a busy one, ask for one.
- **BT.2020's constant luminance** (one sample file) is taken for the usual kind.
- **Checked against** libavif 1.3.0 (`tests/conformance.rs`): within 1 of 255. On 2026-12-24 also on 392 sample files of libavif, Netflix,
  Microsoft and Link-U: all open, of those both read in full all are within 1, and 74 more open that libavif refuses. On the same day all 14 sample films: the
  same pictures, times and plays (three with alpha open here that libavif refuses), and all 10 layered pictures.
