# paranoid-codecs

Image codecs held to the [Paranoid standard](https://github.com/odclcslkrpb5k/paranoid-typescript):
no dependencies, no `unsafe`, no panics, every limit enforced before allocating, fuzzed,
mutation-tested, and checked against an independent reference decoder. Shared by
[Mainsheet](https://github.com/odclcslkrpb5k/mainsheet) (a paranoid PDF viewer) and
[Cartouche](https://github.com/odclcslkrpb5k/cartouche)
(an image viewer).

## Crates

Each crate's folder has a README describing the crate and justifying the decisions made in it
(the structure check refuses a crate without one).

- **[`paranoid-jpeg`](crates/jpeg/README.md)**: sequential and progressive JPEG, decoded at 1/8, 1/4, 1/2 or full scale
  straight from the DCT coefficients, sample-for-sample equal to libjpeg-turbo's output.
  Arithmetic-coded, lossless, hierarchical and 12-bit JPEGs are refused by name.
- **[`paranoid-pixels`](crates/pixels/README.md)**: the raster type the codecs return, and a 2×2 halving and pyramid for
  shrinking rasters (from Cartouche).
- **[`paranoid-inflate`](crates/inflate/README.md)**: inflate (RFC 1951) and zlib (RFC 1950), with bounded output and
  partial results kept; differentially tested and fuzzed against `miniz_oxide` (from Mainsheet).
- **[`paranoid-lzw`](crates/lzw/README.md)**: LZW in PDF's, TIFF's and GIF's variants (bit order, literal width, early
  change), with bounded output and partial results kept (from Mainsheet, generalised).
- **[`paranoid-brotli`](crates/brotli/README.md)**: Brotli (RFC 7932), with bounded output, metered work and partial
  results kept; compared with `google/brotli` (from Mainsheet).
- **[`paranoid-film`](crates/film/README.md)**: where the pictures and sounds of a film lie in its file (IVF, MPEG streams, H.264 and HEVC too,
  MP4 and MOV). It asks for the bytes it wants and reads nothing itself, and can be asked before it is done.
- **[`paranoid-aac`](crates/aac/README.md)**: AAC sound of films, broadcasts and music, with HE-AAC of both kinds: streams in any pieces, or
  frames that a film's file has cut; samples out.
- **[`paranoid-ac3`](crates/ac3/README.md)**: Dolby Digital sound, AC-3 and Enhanced AC-3, of all channels: bytes in any pieces, frames of
  samples out.
- **[`paranoid-dts`](crates/dts/README.md)**: DTS sound of discs, with all that later forms add to it, DTS-HD Master Audio (without loss) too.
- **[`paranoid-mpa`](crates/mpa/README.md)**: MPEG sound of layers I, II (MP2) and III (MP3), the same way.
- **[`paranoid-opus`](crates/opus/README.md)**: Opus sound of web films, calls and music, speech and music and both at once, with what fills
  in for packets that are missing.
- **[`paranoid-truehd`](crates/truehd/README.md)**: Dolby TrueHD sound of Blu-rays, and MLP of DVDs with sound alone, both without loss.
- **[`paranoid-vorbis`](crates/vorbis/README.md)**: Vorbis sound, of Ogg files, of older web films and of games: packets in, samples out.
- **[`paranoid-subtitles`](crates/subtitles/README.md)**: subtitles as text, of files (SRT, WebVTT, ASS) and of films: plain lines, and when they are shown.
- **[`paranoid-flac`](crates/flac/README.md)**: FLAC sound, every sample as it was, and every damaged frame known.
- **[`paranoid-alac`](crates/alac/README.md)**: Apple Lossless sound (ALAC), every sample as it was.
- **[`paranoid-pcm`](crates/pcm/README.md)**: sound that is stored as plain numbers, of films, WAV files, DVDs and Blu-rays.
- **[`paranoid-mpeg2`](crates/mpeg2/README.md)**: MPEG-1 and MPEG-2 video: any picture of a film, in any order, decoding only what
  it needs; equal to `FFmpeg` to the last bit.
- **[`paranoid-h264`](crates/h264/README.md)**: H.264 video: any picture of a film, in any order, decoding only what it needs; with all
  that films use, up to 14 bits a sample, fields, and without loss.
- **[`paranoid-reel`](crates/reel/README.md)**: which frames of a film a picture is made of and which to keep, for codecs of films.
- **[`paranoid-png`](crates/png/README.md)**: PNG and APNG, equal to libpng's output (with `png_set_expand` and
  `png_set_strip_16`) on PngSuite and on 1470 generated images; ICC, EXIF, XMP and colour
  chunks; APNG frames with their placement, delay, dispose and blend.
- **[`paranoid-ccitt`](crates/ccitt/README.md)**: CCITT fax, Group 3 (one- and two-dimensional) and
  Group 4, as PDF and TIFF carry them, equal to libtiff's output.
- **[`paranoid-tiff`](crates/tiff/README.md)**: TIFF and BigTIFF, strips and tiles, uncompressed,
  PackBits, LZW, deflate, fax and JPEG, equal to libtiff's output.
- **[`paranoid-xml`](crates/xml/README.md)**: not a codec: an XML reader for SVG, XPS, EPUB and whatever else
  a paranoid project reads. Events, namespaces, nothing fetched, no entity expanded unasked.
- **[`paranoid-gif`](crates/gif/README.md)**: GIF images with their graphic control, indices equal to giflib's; RGBA
  on request.
- **[`paranoid-webp`](crates/webp/README.md)**: WebP images, lossy and lossless, with alpha and animation, equal to
  libwebp's output.
- **[`paranoid-jxl`](crates/jxl/README.md)**: JPEG XL pictures: lossy, lossless and in layers, with colours, alpha and
  light brighter than white; cut-short files are shown as far as they go.
- **[`paranoid-avif`](crates/avif/README.md)**: AVIF: pictures and films of AV1 frames, with their colours, alpha, grids, layers and turns.
- **[`paranoid-heif`](crates/heif/README.md)**: what AVIF and HEIC have in common; not for use by itself.
- **[`paranoid-av1`](crates/av1/README.md)**: AV1 frames: the pictures and films of AVIF.
- **[`paranoid-heic`](crates/heic/README.md)**: HEIC, as phones make it: pictures of HEVC frames, with colours, alpha, grids and turns.
- **[`paranoid-hevc`](crates/hevc/README.md)**: HEVC video, any picture of a film in any order, and the pictures of HEIC. (Patents: see there.)
- **[`paranoid-vp8`](crates/vp8/README.md)**: VP8 video, as in older WebM: any picture of a film in any order.
- **[`paranoid-vp9`](crates/vp9/README.md)**: VP9 video, as in WebM: any picture of a film in any order.
- **[`paranoid-dds`](crates/dds/README.md)**: DirectDraw surfaces (DDS): BC1 to BC7 and all plain kinds, in any of the sizes a file has.
- **[`paranoid-exr`](crates/exr/README.md)**: OpenEXR pictures (EXR), as light or as pictures to show.
- **[`paranoid-hdr`](crates/hdr/README.md)**: Radiance pictures (HDR, RGBE), as light or as pictures to show.
- **[`paranoid-xcf`](crates/xcf/README.md)**: GIMP's files (XCF): the layers put together as GIMP shows them, with every version, precision and mode.
- **[`paranoid-psd`](crates/psd/README.md)**: Photoshop's PSD and PSB: the picture of all layers together, in every colour mode and depth.
- **[`paranoid-raw`](crates/raw/README.md)**: Camera raw files' own previews: Canon, Nikon, Sony, Fujifilm, DNG and more.
- **[`paranoid-ico`](crates/ico/README.md)**: Windows' icons and cursors: every picture in one, and the one for a size.
- **[`paranoid-bmp`](crates/bmp/README.md)**: Windows' and OS/2's bitmaps, of every header and depth, BMP Suite's pictures.
- **[`paranoid-tga`](crates/tga/README.md)**: TGA images of every kind and origin, with what a file says of its alpha.
- **[`paranoid-pnm`](crates/pnm/README.md)**: PBM, PGM, PPM and PAM images, equal to Netpbm's output.
- **[`paranoid-qoi`](crates/qoi/README.md)**: QOI images, equal to the reference decoder's output.
- **[`paranoid-vector`](crates/vector/README.md)**: not a codec either: paths, strokes and dashes to
  antialiased coverage, for the SVG renderer.
- **[`paranoid-svg`](crates/svg/README.md)**: SVG to pixels: shapes, strokes, styles, gradients, clipping
  patterns, masks, filters, markers, embedded images and text, emoji included.
- **[`paranoid-font`](crates/font/README.md)**: TrueType and CFF fonts, for the text in drawings: outlines,
  character maps, widths, and shaping of Latin, Arabic and the like, equal to HarfBuzz's.
- **[`paranoid-unicode`](crates/unicode/README.md)**: the order of text of both directions, joining, marks,
  composition.

Two crates support the gate rather than the consumers:
[the speed harness](crates/bench/README.md) and [the lint canary](crates/lint-canary/README.md).

Every decode's work is charged before it is done, against a caller's allowance (`max_work`, in
units of about a nanosecond), and a test holds every kind of input, hostile included, to about
the same time per unit.

## Status

Pre-release: JPEG, PNG, GIF, inflate and LZW done (milestones C0–C5); Mainsheet uses JPEG,
inflate and LZW. See [docs/plan.md](docs/plan.md).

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
