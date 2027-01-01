# paranoid-jxl

JPEG XL pictures, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of its own.
It charges all work before doing it. It depends only on `paranoid-pixels`, of this workspace.

```rust
use paranoid_jxl::{Frames, Limits, Look, Way, count, decode, decode_light, decode_metered, metadata, probe, profile};

let info = probe(&bytes, Limits::default())?;          // size as shown, depth, grey, alpha, whether it is HDR, whether it moves
let image = decode(&bytes, None, Limits::default())?;  // image.raster: grey or RGB, straight alpha last; image.missing
let small = decode(&bytes, Some((200, 100)), Limits::default())?;   // no smaller than that; a half, a quarter or an eighth, if that will do
let icc = profile(&bytes, Limits::default())?;         // if there is one, decode gives colours as they are stored
let notes = metadata(&bytes, Limits::default())?;      // Exif and XMP, as they are stored
let image = decode_metered(&bytes, Way::Stored, None, Limits::default(), &mut work)?;   // never made sRGB
let (light, missing) = decode_light(&bytes, Limits::default())?;   // as floats: 1 is the white of a page

let many = count(&bytes, Limits::default())?;          // pictures of a film, without reading them
let mut frames = Frames::new(bytes, Way::default(), Limits::default())?;   // owns the data, or an Arc of it
while let Some(frame) = frames.next_frame()? {}        // frame.image, all of it; frame.duration in milliseconds
```

It reads all of the format that libjxl's `cjxl` writes and its conformance suite has: lossy and lossless pictures, whole numbers up to
31 bits and floats, JPEG files stored anew, progressive ones, layers, patches, splines, noise, spot colours and four inks. It turns
a picture as the file says, so an Exif orientation is not to be applied again.

## Decisions

- **libjxl decides** where the format is in doubt. The standard (ISO/IEC 18181) is sold and was not bought: the crate was written from
  libjxl's source, and from J40 and the draft where those are clearer. Its tables are libjxl's (`docs/provenance.md`), each number
  compared with its source by `tools/reference/jxl-tables.py`.
- **`decode` shows the first picture** of a file that moves; `Info::plays` says that it does.
- **`Frames` gives whole pictures,** with what stays from those before: how a file builds one from another is its own affair, and there
  are more ways than in GIF or WebP. It holds what later ones need, reads each when asked, and starts anew only as a new one. The
  limit of work is for all of them, as one that plays for ever would otherwise have none; `each_within` sets one for each as well. A picture that cannot be read is an error,
  and the next may be asked for. Times are to the nearest millisecond; time codes are left out.
- **A picture cut short is shown:** a progressive one is blurred, others lack their lower part or their colours. The same goes for a
  part that is damaged. `missing.damaged` says so. What is over the limits is refused whole.
- **Exif and XMP are given** (`metadata`) from boxes of their own, unpacked where they are packed with Brotli, 16 MiB at the most; damaged ones are none.
  *Why Brotli:* it is the format's own way, and `paranoid-brotli` is there.
- **Colours are made sRGB** where the file says by numbers that they are others (Display P3, BT.2020...). Where it has an ICC profile
  instead they are as stored, for who reads the profile; but lossy pictures are kept as the eye sees them, and those are made sRGB
  whatever profile there is, as nothing but that profile's owner would need them otherwise.
- **HDR (PQ and HLG)** is as in `paranoid-avif`: the white of a page is 203 candelas a square metre (BT.2408). What is brighter is made
  darker by degrees; `Way::Shown` takes another look, `decode_light` gives all.
- **Four inks are made red, green and blue** by multiplying with black, without the file's profile: near enough to see what it is.
  `Info::inks` says that a picture is such.
- **Spot colours are mixed in,** as libjxl does it: into light where a lossy frame is all there is to see, and else into colours as stored; other channels than alpha and black (depth, heat...) are left out, and `missing` does not say so: they
  are no part of what is seen.
- **Alpha that is mixed in is taken out again,** and a colour is no brighter for that than white.
- **A smaller picture** is a half, a quarter or an eighth as wide and high, each pixel the mean of those it stands for. An eighth is
  ten times faster and more, as lossy files hold those means apart; a half and a quarter are two to seven times faster for a photo, as
  all its frequencies are still read. The filter that keeps edges is left out of them: they are
  0.2 of a step of 255 off the true means for it at usual qualities, and 0.7 at the lowest. An eighth of a JPEG's colours
  that have a half of the samples is made of means of 16 by 16. They are only given
  where that is all there is to the picture: one lossy frame, without other channels, patches or splines; also one made from a JPEG whose colours have fewer samples. Noise is left out of it.
- **The JPEG file** that one was made from is not made again; `jbrd` boxes are not read, nor Exif and other notes.
- **Large, but not without end:** the limits are of pixels, and at most five samples for each are held for a frame.
- **A lossy photo is made some rows at a time:** it takes 5 to 6 bytes a pixel, with the 3 that are shown, and 1.6 to 2 for a half (24
  and 9 megapixels, 2026-12-24). So it is for one frame that is all of the picture, without other channels, patches, splines or noise; all else
  is held whole, at 15 bytes a pixel and more.
- **Checked against** libjxl 0.11.1 (`tests/conformance.rs`): the conformance suite's 27 files, and what `cjxl` makes in 100 ways, within
  a rounding of 8 bits. Before that, on 2026-12-24, its floats: of 346 comparisons, frames apart and put together, all are within
  1/1024 but for one sample, where libjxl's curve jumps.
- **What no encoder writes is compared too** (`tests/enc/hand.rs`): headers written by the tests, bit by bit, before samples of `cjxl`'s.
  So for previews, filters and steps with numbers of their own, weights for making a frame larger, frames beside the picture, clocks,
  every kind of extra channel, and pieces of other frames put in all eight ways. Only fuzzed: colours halved in another way than
  JPEG's own four, and steps of their own for the largest blocks.
- **Speed:** one thread, 25 to 200 nanoseconds a pixel for lossy pictures and 85 to 310 for lossless ones: from as fast as libjxl, which has
  hand-written SIMD, to twice its time.
