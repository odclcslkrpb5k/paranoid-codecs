# paranoid-heif

What AVIF and HEIC files have in common, held to the Paranoid standard: pictures in boxes (ISO/IEC 14496-12 and 23008-12). The crate has no
`unsafe` code and no panic sites of its own, and charges all work before doing it. It is not for programs to use by themselves:
`paranoid-avif` does, and says what a file may be. It depends on `paranoid-pixels` only.

```rust
use paranoid_heif::{Codec, Found, Meter, Way, probe};

enum Mine {}
impl Codec for Mine { /* which items are frames; what a frame says of itself; its picture */ }

let mut meter = Meter::new(&mut work, limits, threads);
let info = probe::<Mine>(&bytes, &mut meter)?;          // none: the file has no items, and may have a film
let found = Found::read::<Mine>(&bytes, &mut meter)?;   // the same, with its picture, alpha, and what is missing
let image = found.image(Way::default(), &mut meter)?;
```

It finds the picture, its alpha and what is said of both; puts grids together; makes colours of what is stored; and cuts, turns and
mirrors. How each is done is told where it is seen: in the README of `paranoid-avif`.

## Decisions

- **One reader of boxes,** taken out of `paranoid-avif` on 2026-12-24, before there was a second: two of one structure would come to
  differ, and one of them would be wrong.
- **Frames are read by who uses it,** through the trait `Codec`, so that a program with AVIF has no HEVC in it.
- **Films are here too** (`film`), since there are two that have them: tracks, their tables, alpha, times and how often they play. What reads the
  pictures of a track is a `Player`, which each of the two has: AV1's come in the order in which they are stored, HEVC's do not.
- **Threads only when the caller asks:** the `threads` feature is off by default, and only `src/parallel.rs` can make any. It is turned on by the
  feature of the same name of the crates that use this one.
- **Checked by the tests of the crates that use it,** and by its own unit tests. When it was taken out, all sample files of AVIF gave the same
  pictures, the same work and the same errors as before.
