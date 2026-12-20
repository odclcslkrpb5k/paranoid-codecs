# paranoid-codecs

Image codecs held to the [Paranoid standard](https://github.com/odclcslkrpb5k/paranoid-typescript):
no dependencies, no `unsafe`, no panics, every limit enforced before allocating, fuzzed,
mutation-tested, and checked against an independent reference decoder. Shared by
[Mainsheet](https://github.com/odclcslkrpb5k/mainsheet) (a paranoid PDF viewer) and, if it
proves faster than what it uses now, [Cartouche](https://github.com/odclcslkrpb5k/cartouche)
(an image viewer).

## Crates

- **`paranoid-jpeg`**: sequential and progressive JPEG, decoded at 1/8, 1/4, 1/2 or full scale
  straight from the DCT coefficients, sample-for-sample equal to libjpeg-turbo's output.
  Arithmetic-coded, lossless, hierarchical and 12-bit JPEGs are refused by name.
- **`paranoid-pixels`**: the raster type the codecs return, and a 2×2 halving and pyramid for
  shrinking rasters (from Cartouche).
- **`paranoid-inflate`**: inflate (RFC 1951) and zlib (RFC 1950), with bounded output and
  partial results kept; differentially tested and fuzzed against `miniz_oxide` (from Mainsheet).
- **`paranoid-lzw`**: LZW in PDF's, TIFF's and GIF's variants (bit order, literal width, early
  change), with bounded output and partial results kept (from Mainsheet, generalised).

## Status

Pre-release (milestone C0). See [docs/plan.md](docs/plan.md).

## Use

As a git dependency pinned to a reviewed commit:

```toml
paranoid-jpeg = { git = "https://github.com/odclcslkrpb5k/paranoid-codecs", rev = "<commit>" }
```

```rust
use paranoid_jpeg::{Limits, Scale, Transform, decode, probe};

let info = probe(&bytes, Limits::default())?;
let scale = Scale::covering((info.width, info.height), 1916, 1008);
let image = decode(&bytes, scale, Transform::Auto, false, Limits::default())?;
// image.raster: width × height × components bytes; image.color_space; image.complete
```

## Development

Only Docker is needed: `./check` runs the whole gate in the pinned build image, `./dev <cmd>`
runs anything else there.

## License

MIT.
