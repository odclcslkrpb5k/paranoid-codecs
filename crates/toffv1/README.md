# paranoid-toffv1

Writes FFV1 (RFC 9043, version 3), the video of archives: nothing of a picture is lost. What it is read with is [`paranoid-lossless`](../lossless/README.md). No dependencies, no
`unsafe` code.

```rust
use paranoid_toffv1::{Colours, Encoder, Info, Plane, Samples, Ways};

let info = Info { width, height, depth: 10, colours: Colours::Yuv { across: 1, down: 0 }, has_alpha: false };
let encoder = Encoder::new(info, &Ways::default())?.on_threads(threads);  // (with the feature `threads`)
film.describe(encoder.description());                                     // once: `CodecPrivate` in Matroska
let sample = encoder.picture(&planes, &stop)?;                            // for each picture
```

Grey, YUV of any subsampling down to a sixteenth, and RGB; 8 to 16 bits; with or without a plane that says how opaque pixels are.

## Decisions

- **A crate of its own.** *Why:* a program that only reads films should have nothing in it that writes them.
- **Every picture stands for itself.** *Why:* any of them can then be shown at once, damage stays in one, and pictures can be written in any order. Going on from the one before
  would make films a few hundredths smaller.
- **Always the range coder, and always sums.** *Why:* it is smaller than the other way of storing, and has all numbers of bits; archives want to know of damage.
- **A slice for each 262,144 pixels, unless told otherwise,** up to 64. *Why:* each is some milliseconds of work for a thread, and costs less than a hundredth of the film.
- **A cut that would lose colours is refused** (`Error::BadSlices`). *Why:* in version 3 a slice that begins at an odd line has half of its lines, rounded up, counted from the line before
  it: of a picture of 3 lines in two slices the second line of colours is in neither.
- **Which neighbours count for what** was chosen by measuring (`STEPS` in `src/setup.rs`), and a film says it in its description.
- **Samples with more bits than was said are refused,** rather than cut off without a word.
- **Not in it:** what a film says of the shape of its pixels and of fields, which containers say; version 4, which is not finished.

## How it was tested

- **Read again** by `paranoid-lossless` and by `FFmpeg` 8.0.1, which has nothing to warn of (`tests/conformance.rs`): every kind and number of bits, of slopes, edges, noise, and the
  largest beside the smallest. Fuzzed in the same way.
- On threads the same is written (`tests/threads.rs`, and the fuzz target).
- **Size,** in bytes a picture, against `FFmpeg` with every picture alone, four slices and sums, in the better of its two models (2027-01-01):

  | | paranoid-toffv1 | `FFmpeg` |
  |---|---|---|
  | film, 1280 × 720, 4:2:0, 8 bits | 137,582 | 133,325 |
  | photograph, 1920 × 1080, 4:2:0, 8 bits | 880,429 | 860,514 |
  | photograph, 1920 × 1080, 4:2:2, 10 bits | 1,918,935 | 1,920,417 |
  | film, 720 × 480, RGB, 12 bits | 549,308 | 532,616 |
  | photograph, 1280 × 720, RGB, 12 bits | 2,260,371 | 2,334,687 |

- **Speed,** on an i7-6700T (four cores): that photograph of 8 bits takes 82 ms on one thread and 27 on four; that of 10 bits 152 and 53.
