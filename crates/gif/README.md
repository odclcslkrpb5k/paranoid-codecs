# paranoid-gif

GIF decoding for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code
and no panic sites. It charges every unit of work before doing it. Its only dependencies are
`paranoid-lzw` and `paranoid-pixels` from this workspace.

```rust
use paranoid_gif::{Frames, Limits, probe};

let info = probe(&bytes, Limits::default())?;   // screen, palette, image count, loops
let mut frames = Frames::new(&bytes, Limits::default())?;
while let Some(frame) = frames.next_frame()? {
    let rgba = frame.rgba()?;                    // or frame.indices with frame.palette
}
```

## What it gives

- **`probe`.** It returns:
  - the logical screen;
  - the global palette and the background index;
  - how many images the file has;
  - the first image's rectangle;
  - the NETSCAPE2.0 (or ANIMEXTS1.0) loop count.
- **`Frames::next_frame`.** It returns each image with the graphic control before it: the
  rectangle, the palette in use (local, else global), the transparent index, the delay,
  disposal and user input, and the indices in display order (de-interlaced). `Frame::decoded`
  says how many pixels were decoded.
- **`Frame::rgba`.** It turns an image into RGBA:
  - the transparent index and pixels never decoded are transparent black;
  - an index past the palette is opaque black.

## Decisions

- **giflib's reading.** A conformance test holds every field and index equal to giflib 5.2.2's
  `DGifSlurp` (through `tools/reference/gif-decode.c`). It covers:
  - 336 GIFs that the test writes: every LZW code size, sizes from 1×1 to 300×200, interlacing,
    sub-blocks of 1 to 255 bytes, tables reset when full or left full at 12 bits, and local and
    global palettes;
  - two animations.

  *Why:* the reference decides what is correct, on every gate run.
- **Images, not composition.** Placing frames on a canvas, disposing of them and growing the
  canvas stay with the caller. *Why:* Cartouche composes already, and these are viewer policies.
  One is to grow the canvas for a first frame larger than the screen.
- **`probe` and `Frames` share one block walker (`next_block`).** It reads and pays for each
  extension, or each image with all its data, before anything decides what to do with it.
  - *Why:* fuzzing found three inputs where two separate walkers disagreed about where an image
    started and ended: a cut descriptor, a missing code size, and an image refused before its
    data was passed over.
  - Patching each case was the wrong rung. One walker makes the disagreement impossible
    (Eliminate).
- **`Frames` owns its data or borrows it (`Frames<D: AsRef<[u8]>>`).** Between frames it keeps
  only a position into the data. *Why:* a viewer plays an animation for as long as a window
  lives. Cartouche keeps it in a `'static` box beside an `Arc<[u8]>` of the file. A `Frames<'a>`
  borrowing that `Arc` could only live there through self-referential `unsafe` code. Recreating
  it for each frame and skipping ahead would be quadratic. A test boxes one as Cartouche does.
- **A refused image does not end the file.** An image too large for the limits, or with an LZW
  code size outside 2 to 8, is an `Err` from `next_frame`. The next call goes on to the
  following image. *Why:* one bad frame should not hide the rest of an animation, and the caller
  decides whether to skip it.
- **An image of no pixels is a frame.** Zero wide or high, it comes back as a frame with its
  graphic control (its delay still counts) and no indices; only `Frame::rgba` refuses it. *Why:*
  browsers keep such a frame's delay, and the caller decides how to draw nothing.
- **Damage is not all-or-nothing.**
  - Data that ends early, or a code that names nothing, decodes up to the break.
  - Data past an image's pixels is ignored, as giflib does.
  - A descriptor cut short ends the images, as the probe counts them.

  *Why:* truncated GIFs are common, and browsers show the decoded part.
- **Work is charged before each image is decoded.** The charge covers the bytes and sub-blocks
  walked, then the image's data bytes, its pixels and a fixed cost per image. Pixels are charged
  at 6 units, because noisy images have short LZW codes and cost the most per pixel.
  `tests/meter.rs` holds every class of input within 16 times the cheapest in time per unit:
  noise, long strings, deferred clears, interlacing, one-byte sub-blocks, floods of clear codes
  or extensions, and 20 000 one-pixel images. *Why:* as for PNG, an allowance only bounds time
  if nothing buys uncounted work.
- **RGBA through a per-frame table.** A 256-entry table of RGBA values is built once a frame, and
  each index is one lookup. *Why:* Cartouche's profile showed the per-pixel palette lookup at 12%
  of a large frame.
- **No step that can panic.** Rows are stepped by a hand-written iterator (`Rows`), because
  `step_by` asserts a non-zero step. Chunk widths are `NonZeroUsize`. *Why:* the
  release build is searched for panics, and none is left but in std's growth code, which is never
  reached (docs/panic-sites.txt).
