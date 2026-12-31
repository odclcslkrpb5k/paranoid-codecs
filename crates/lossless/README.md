# paranoid-lossless

Two codecs of films that lose nothing, for untrusted files, held to the Paranoid standard: `HuffYUV`, as capture cards on home computers stored them, and FFV1
(RFC 9043), as archives do. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. Its only dependency is
`paranoid-reel` from this workspace.

Each picture of `HuffYUV` stands for itself:

```rust
use paranoid_lossless::{Limits, huffyuv};

let decoder = huffyuv::Decoder::new(Limits::default(), strf)?;  // Windows' description of the pictures, with what follows it
let picture = decoder.picture(sample, &stop)?;                  // `stop` may be set by another thread
```

In FFV1 the coder may go on from one picture to the next, so a film of it gives any picture in any order:

```rust
use paranoid_lossless::{Limits, ffv1};

let mut run = ffv1::Run::new(Limits::default(), (width, height), description)?; // "Configuration Record"; the first versions have none
let said = run.push(sample(0))?;                         // for each: reads its first bits, and decodes nothing
let picture = run.picture(which, |i| sample(i), &stop)?; // any of them
```

Pictures are planes as they are stored, of 8 to 16 bits: light and two colours, or red, green and blue, and how opaque each pixel is. Nothing is turned into
other colours. With `paranoid-film`, `HuffYUV` is `HFYU` and `FFVH`, set up by `Track::setup(*b"strf")`; FFV1 is `FFV1`, and its description `priv` in AVI and
Matroska, and `glbl` in MP4.

## Decisions

- **`HuffYUV` was written after** the public description by Roberto Togni, and FFV1 after RFC 9043. `FFmpeg`'s decoders were read for how they behave where
  those are silent; nothing was copied.
- **The codes of `HuffYUV`'s first versions** are in no film and in no description, only in programs. They were measured: `FFmpeg` was run on films of random bits, and
  from its pictures a program found which bits mean what. Both tables came out complete: no bits are left that mean nothing. A test compares pictures of random
  bits with `FFmpeg`'s once more.
- **`HuffYUV`, all that is met:** the versions 1 and 2 with every way to guess, lines of one field or of two; and what `FFmpeg` added as `FFVH`: 4:2:0, tables in
  each picture, planes one after the other, more than 8 bits. Its median of more than 8 bits begins each line from the lowest 8 bits of the sample above: that
  was a slip once, and films are stored so.
- **FFV1, versions 0, 1 and 3,** with both coders, tables of steps of a film's own, and sums. Version 2 was never released, and version 4 is not finished.
  Red, green and blue of 9 to 15 bits without a plane of opacity have green and blue in each other's place, as the RFC says of all films there are.
- **Where a film can be entered:** each FFV1 sample's first bit says so. Films are mostly made so that all can.
- **What is held** is the last pictures, and with each what the coder has learnt, which is counted as memory too.
- **Damage:** a slice whose sum is wrong is decoded as far as it goes; the picture is not `complete`, nor are those that go on from it. What is missing is 0.
- **An empty sample** shows nothing, and changes nothing for the next.
- **Threads** (feature `threads`, `ffv1::Run::on_threads`): slices of a picture, which films of version 3 mostly have 4 or more of. `HuffYUV` cannot be cut.
- **Limits:** a side of 2^14, 200 MP for all that is held at once, and work.
- **Not done:** `HYMT`, which is `HuffYUV` in slices, and samples of less than 8 bits.
- **Checked against** `FFmpeg` 8.0.1 (2026-12-31): 16 real films of `HuffYUV`, and 226 that it encoded, of every kind of both, besides those that the tests make: the first 40 pictures of each are the same to
  the last bit.
