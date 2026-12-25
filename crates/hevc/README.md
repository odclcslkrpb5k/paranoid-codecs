# paranoid-hevc

HEVC (H.265) pictures that are made of no others, as those of HEIC, for untrusted files, held to the Paranoid standard. The crate
has no `unsafe` code, no panic sites of its own and no dependencies. It charges all work before doing it.

```rust
use paranoid_hevc::{Limits, decode, decode_metered, probe, units};

let units: Vec<&[u8]> = units(&stream).collect();      // of a stream; HEIC and MP4 have them with their lengths
let info = probe(&units, Limits::default())?;          // size, depths, how colours are laid out and what they mean
let picture = decode(&units, Limits::default())?;      // picture.planes: light, and two colours; picture.complete
let picture = decode_metered(&units, Limits::default(), &mut work)?;
```

It has 8 to 12 bits a sample; colours at all places, half or a quarter of them, or none; and every tool such pictures may have in
the first edition and the range extensions: tiles, rows that are apart, slices, lists of steps, samples as they are, blocks
without loss, colours that follow light, and all filters. Planes are given as they are stored: what colours they are is for who
reads the container.

HEVC is covered by patents in many countries, and this crate's licence gives no right to any of them. It is a crate of its own so
that whoever does not want it does not have it: no other crate here depends on it but the one for HEIC.

## Decisions

- **Refused as unsupported:** pictures made of others (films), more than 12 bits a sample and the tools for 16, colours coded
  apart, layers over the first (passed over), and the tools of the edition for pictures of screens.
- **The first picture is given;** those after it are not looked at.
- **What of a picture is damaged or not there is grey,** and `complete` is false. A slice is read as far as it goes. A square that is there
  twice, a number larger than a stream may have, and a part without its end are damage.
- **What is said and cannot be read makes all that was said before of its kind uncertain,** as it may be in its place: a slice
  that needs it is refused. (With the older one of the same number a picture was wrong and called complete.)
- **Where parts of a slice begin is not taken from its header:** each begins where the one before ends.
- **`Limits` are of the picture as it is shown,** unless 64 columns or rows or more of it are not: then of all of it.
- **Checked against** libde265 1.0.16 to the last bit: on pictures of `x265` with each tool it has (`tests/conformance.rs`), and on
  made ones, 12,000 on 2026-12-24 and 2000 at each change, with the tools it does not have (`src/made.rs`, which also says where
  libde265 is wrong). On the same day against the checksums in ITU-T H.265.1's own streams, those of up to 6 MB: every picture in them that is
  made of no other, up to three of each, 210 pictures
  of 127 streams, is as they say; of 51 more without a checksum the first is as libde265 has it.
  Four things no stream shows, and they are by the standard's text alone: the fifth state for colours, sizes of numbers that go on to a
  dependent slice, more than two steps of colours to choose from, and which of two slices is first at an edge with tiles.
