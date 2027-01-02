# paranoid-webp

WebP decoding for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic
sites. It charges every unit of work before doing it. Its only dependency is `paranoid-pixels` from this workspace.

```rust
use paranoid_webp::{Frames, Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;    // size, alpha, ICC, EXIF, XMP, animation
let image = decode(&bytes, Limits::default())?;  // RGB, or RGBA if it may be seen through (an animation: always)
let mut frames = Frames::new(&bytes, Limits::default())?;
while let Some(frame) = frames.next_frame()? {   // each frame's own pixels, place, time and how it is put on
}
```

## What it reads

Lossless images; lossy ones, with alpha beside them compressed or not; animations. Of an animation `decode` gives
the first frame where it stands. Putting frames on each other is the caller's, as for GIF and PNG.

`Frames` holds its data as any `AsRef<[u8]>`: a slice, or an `Arc<[u8]>` for a player that keeps it.

## Decisions

- **libwebp's pixels, byte for byte.** `tests/conformance.rs` holds every frame equal to libwebp's: its own 131 test
  files, 246 pictures its encoder makes in 82 ways, and animations.
- **Written from the two RFCs** (9649 and 6386). The tables of numbers were taken from their text by script.
- **A picture that breaks off is shown as far as it goes,** in whole rows; what is not there is 0, and
  `Image::complete` is false. A lossy image whose alpha is damaged is shown without it, or, where
  the alpha stops early, opaque from there on.
- **Tables have a bound of their own** (64 MB). *Why:* an image may have 65,536 groups of prefix codes, each
  described by a few bytes and looked up in a few thousand.
- **A lossy picture is made whole, then smoothed, then coloured.** *Why:* guesses are made from what is not yet
  smoothed. It costs a byte and a half a pixel while it is decoded.
- **What one frame's header says of its size must be so.** Frames outside the picture are passed over.
