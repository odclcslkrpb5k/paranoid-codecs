# paranoid-codecs

Decoders of video, sound, pictures, subtitles and drawings, and writers of the most common pictures and of films (FFV1, Motion JPEG, Matroska), in safe Rust, for files that nobody vouches for. They are held to the
[Paranoid standard](https://github.com/odclcslkrpb5k/paranoid-typescript): no dependencies, no `unsafe`, no panics, every limit
enforced before allocating, fuzzed, and checked against an independent reference decoder. Shared by
[Capstan](https://github.com/odclcslkrpb5k/capstan) (a player of films and music),
[Cartouche](https://github.com/odclcslkrpb5k/cartouche) (an image viewer) and
[Mainsheet](https://github.com/odclcslkrpb5k/mainsheet) (a PDF viewer).

| | What can be read |
|---|---|
| **Video** | H.264, HEVC, AV1, VP9, VP8, Theora, VC-1 (WMV 9), MPEG-4 Part 2 (DivX, Xvid), H.263 of phones, MPEG-2, MPEG-1, ProRes, DV |
| **Sound** | AAC and HE-AAC, Opus, Vorbis, MP3 and MP2, FLAC, ALAC, Dolby Digital and Digital Plus, Dolby TrueHD and MLP, DTS, DTS-HD and DTS Express, Windows Media Audio 1 and 2, PCM, ADPCM, GSM, AMR |
| **Files of films and sound** | MP4 and MOV, Matroska and WebM, MPEG transport and program streams, AVI, ASF (`.wmv`, `.wma`), Flash (`.flv`), RealMedia, DV, Ogg, WAV and other files of sound alone, bare streams |
| **Subtitles** | SRT, WebVTT, ASS, and text inside films; pictures of Blu-ray (PGS) and DVD (VobSub) |
| **Pictures** | JPEG, PNG and APNG, GIF, WebP, AVIF, HEIC, JPEG XL, TIFF, BMP, ICO, TGA, PNM, QOI, DDS, OpenEXR, Radiance HDR, PSD, XCF, previews of camera raw files |
| **Drawings** | SVG with its fonts and text |

## Crates

Each crate's folder has a README describing the crate and justifying the decisions made in it
(the structure check refuses a crate without one).

### Video

Any picture of a film in any order, decoding only what it needs: made for players that seek without a wait.

- **[`paranoid-h264`](crates/h264/README.md)**: H.264 video: any picture of a film, in any order, decoding only what it needs; with all
  that films use, up to 14 bits a sample, fields, and without loss.
- **[`paranoid-hevc`](crates/hevc/README.md)**: HEVC video, any picture of a film in any order, and the pictures of HEIC. (Patents: see there.)
- **[`paranoid-av1`](crates/av1/README.md)**: AV1 video, as in newer films of the web: any picture of a film in any order; and the pictures of AVIF.
- **[`paranoid-vp9`](crates/vp9/README.md)**: VP9 video, as in WebM: any picture of a film in any order.
- **[`paranoid-vp6`](crates/vp6/README.md)**: VP6 video, as in Flash films from 2005 on, with transparency too: any picture of a film in any order.
- **[`paranoid-vp8`](crates/vp8/README.md)**: VP8 video, as in older WebM: any picture of a film in any order.
- **[`paranoid-theora`](crates/theora/README.md)**: Theora video, as in old Ogg films: any picture of a film in any order.
- **[`paranoid-mpeg2`](crates/mpeg2/README.md)**: MPEG-1 and MPEG-2 video: any picture of a film, in any order, decoding only what
  it needs; equal to `FFmpeg` to the last bit.
- **[`paranoid-mpeg4`](crates/mpeg4/README.md)**: MPEG-4 Part 2 video, as DivX and Xvid films have it, H.263 of phones and of Flash, and `RealVideo` 1 and 2: any
  picture of a film in any order.
- **[`paranoid-realvideo`](crates/realvideo/README.md)**: `RealVideo` 3 and 4, as in `.rmvb` films: any picture of a film in any order. (Patents: see there.)
- **[`paranoid-indeo3`](crates/indeo3/README.md)**: Indeo 3, as in films of Windows and `QuickTime` from 1992 on: any picture of a film in any order. (Patents: see there.)
- **[`paranoid-indeo5`](crates/indeo5/README.md)**: Indeo 4 and 5, as in films of Windows from the 1990s on: any picture of a film in any order. (Patents: see there.)
- **[`paranoid-svq1`](crates/svq1/README.md)**: Sorenson Video 1, as in `QuickTime` films of 1998 to 2002: any picture of a film in any order. (Patents: see there.)
- **[`paranoid-svq3`](crates/svq3/README.md)**: Sorenson Video 3, as in `QuickTime` films of 2001 to 2005: any picture of a film in any order. (Patents: see there.)
- **[`paranoid-vc1`](crates/vc1/README.md)**: VC-1 video, as in WMV films and early Blu-ray discs, and the older WMV 7 and 8 and MS-MPEG4 (DivX 3): any picture of a film in any order. (Patents: see there.)
- **[`paranoid-dct`](crates/dct/README.md)**: the transform that MPEG-1, MPEG-2 and MPEG-4 Part 2 share, and the finer one of ProRes and DV.
- **[`paranoid-mjpeg`](crates/mjpeg/README.md)**: Motion JPEG of cameras, television cards, QuickTime (formats A and B) and Avid, with fields and alpha.
- **[`paranoid-oldvideo`](crates/oldvideo/README.md)**: Cinepak, Microsoft Video 1 and RLE, QuickTime Animation, Video and Graphics, and Flash Screen Video.
- **[`paranoid-lossless`](crates/lossless/README.md)**: `HuffYUV` of capture cards and FFV1 of archives, which lose nothing, up to 16 bits a sample.
- **[`paranoid-prores`](crates/prores/README.md)**: Apple ProRes, 422 Proxy to 4444 XQ, with alpha, on several threads if asked.
- **[`paranoid-apv`](crates/apv/README.md)**: APV (RFC 9924), in which phones and cameras record what is to be edited: 4:2:2, 4:4:4, alpha and grey, 10 to 16 bits, on several threads if asked.
- **[`paranoid-cineform`](crates/cineform/README.md)**: CineForm (`CFHD`, near SMPTE VC-5): 4:2:2, RGB with and without alpha, camera raw, and pictures in pairs, on several threads if asked.
- **[`paranoid-dnxhd`](crates/dnxhd/README.md)**: DNxHD and DNxHR (SMPTE VC-3), all kinds up to 4:4:4 of 12 bits, with alpha, on several threads if asked.
- **[`paranoid-dv`](crates/dv/README.md)**: DV of camcorders, DVCAM, DVCPRO and DVCPRO50: picture, sound, time code and when it was recorded.
- **[`paranoid-reel`](crates/reel/README.md)**: which frames of a film a picture is made of and which to keep, for codecs of films.

### Sound

Packets, frames or bytes in any pieces go in, samples come out.

- **[`paranoid-aac`](crates/aac/README.md)**: AAC sound of films, broadcasts and music, with HE-AAC of both kinds and xHE-AAC: streams in any pieces, or
  frames that a film's file has cut; samples out.
- **[`paranoid-opus`](crates/opus/README.md)**: Opus sound of web films, calls and music, speech and music and both at once, with what fills
  in for packets that are missing.
- **[`paranoid-vorbis`](crates/vorbis/README.md)**: Vorbis sound, of Ogg files, of older web films and of games: packets in, samples out.
- **[`paranoid-mpa`](crates/mpa/README.md)**: MPEG sound of layers I, II (MP2) and III (MP3), the same way.
- **[`paranoid-flac`](crates/flac/README.md)**: FLAC sound, every sample as it was, and every damaged frame known.
- **[`paranoid-alac`](crates/alac/README.md)**: Apple Lossless sound (ALAC), every sample as it was.
- **[`paranoid-wavpack`](crates/wavpack/README.md)**: WavPack sound, without loss or with it, of numbers with a point, and of one bit a sample (DSD).
- **[`paranoid-ape`](crates/ape/README.md)**: Monkey's Audio, every sample as it was.
- **[`paranoid-tta`](crates/tta/README.md)**: TTA sound (True Audio), every sample as it was.
- **[`paranoid-speex`](crates/speex/README.md)**: Speex, speech of calls and of Ogg files, narrow to ultra-wide, for one ear or two.
- **[`paranoid-ac3`](crates/ac3/README.md)**: Dolby Digital sound, AC-3 and Enhanced AC-3, of all channels: bytes in any pieces, frames of
  samples out.
- **[`paranoid-truehd`](crates/truehd/README.md)**: Dolby TrueHD sound of Blu-rays, and MLP of DVDs with sound alone, both without loss.
- **[`paranoid-dts`](crates/dts/README.md)**: DTS sound of discs, with all that later forms add to it, DTS-HD Master Audio (without loss) too, and DTS Express, which is what few bytes a second are for.
- **[`paranoid-pcm`](crates/pcm/README.md)**: sound that is stored as plain numbers, of films, WAV files, DVDs and Blu-rays.
- **[`paranoid-adpcm`](crates/adpcm/README.md)**: sound of which differences are stored (ADPCM), Microsoft's and the IMA's, of WAV, AVI and QuickTime.
- **[`paranoid-wma`](crates/wma/README.md)**: Windows Media Audio, versions 1 and 2, Professional, Lossless and Voice, of `.wma` and `.wmv` files.
- **[`paranoid-imc`](crates/imc/README.md)**: Intel Music Coder and Indeo Audio, the sound of many AVI films of the 1990s.
- **[`paranoid-nellymoser`](crates/nellymoser/README.md)**: the sound that Flash recorded from microphones, and many of its early films have.
- **[`paranoid-realaudio`](crates/realaudio/README.md)**: the sound of RealMedia files: Cook (RealAudio G2 and after), 14.4 and 28.8, and Sipro's four kinds for speech.
- **[`paranoid-shorten`](crates/shorten/README.md)**: Shorten, in which concerts were shared around the year 2000, every sample as it was.
- **[`paranoid-qdm`](crates/qdm/README.md)**: QDesign Music, both formats, the sound of many QuickTime films around the year 2000.
- **[`paranoid-atrac`](crates/atrac/README.md)**: the sound of MiniDiscs and Walkmans: the first ATRAC, ATRAC3, which some RealMedia films have too, and ATRAC3plus.
- **[`paranoid-dsd`](crates/dsd/README.md)**: sound of one bit a sample, as of SACDs (`.dsf`, `.dff`), also packed (DST).
- **[`paranoid-musepack`](crates/musepack/README.md)**: Musepack sound, versions 7 and 8.
- **[`paranoid-gsm`](crates/gsm/README.md)**: sound of the first digital telephones (GSM 06.10), of WAV, AVI and QuickTime.
- **[`paranoid-amr`](crates/amr/README.md)**: sound of mobile telephones (AMR, narrow and wide), of `.amr` and 3GP files and of films made with phones.

### Films

What lies around the pictures and the sound.

- **[`paranoid-film`](crates/film/README.md)**: where the pictures and sounds of a film lie in its file (MP4 and MOV, Matroska and WebM, MPEG
  streams, AVI, ASF, Flash, RealMedia, DV, MXF, Ogg, WAV, IVF, bare streams), when they are shown, and what the file says of itself. It asks for the bytes it wants and
  reads nothing itself, and can be asked before it is done.
- **[`paranoid-subtitles`](crates/subtitles/README.md)**: subtitles as text, of files (SRT, WebVTT, ASS) and of films: plain lines, and when they are shown; and as pictures, of Blu-ray, DVD and broadcasts (DVB).

### Pictures

- **[`paranoid-jpeg`](crates/jpeg/README.md)**: sequential and progressive JPEG, decoded at 1/8, 1/4, 1/2 or full scale
  straight from the DCT coefficients, sample-for-sample equal to libjpeg-turbo's output.
  Arithmetic-coded, lossless, hierarchical and 12-bit JPEGs are refused by name.
- **[`paranoid-png`](crates/png/README.md)**: PNG and APNG, equal to libpng's output (with `png_set_expand` and
  `png_set_strip_16`) on PngSuite and on 1470 generated images; ICC, EXIF, XMP and colour
  chunks; APNG frames with their placement, delay, dispose and blend.
- **[`paranoid-gif`](crates/gif/README.md)**: GIF images with their graphic control, indices equal to giflib's; RGBA
  on request.
- **[`paranoid-webp`](crates/webp/README.md)**: WebP images, lossy and lossless, with alpha and animation, equal to
  libwebp's output.
- **[`paranoid-avif`](crates/avif/README.md)**: AVIF: pictures and films of AV1 frames, with their colours, alpha, grids, layers and turns.
- **[`paranoid-heic`](crates/heic/README.md)**: HEIC, as phones make it: pictures of HEVC frames, with colours, alpha, grids and turns.
- **[`paranoid-jxl`](crates/jxl/README.md)**: JPEG XL pictures: lossy, lossless and in layers, with colours, alpha and
  light brighter than white; cut-short files are shown as far as they go.
- **[`paranoid-tiff`](crates/tiff/README.md)**: TIFF and BigTIFF, strips and tiles, uncompressed,
  PackBits, LZW, deflate, fax and JPEG, equal to libtiff's output.
- **[`paranoid-bmp`](crates/bmp/README.md)**: Windows' and OS/2's bitmaps, of every header and depth, BMP Suite's pictures.
- **[`paranoid-ico`](crates/ico/README.md)**: Windows' icons and cursors: every picture in one, and the one for a size.
- **[`paranoid-tga`](crates/tga/README.md)**: TGA images of every kind and origin, with what a file says of its alpha.
- **[`paranoid-pnm`](crates/pnm/README.md)**: PBM, PGM, PPM and PAM images, equal to Netpbm's output.
- **[`paranoid-qoi`](crates/qoi/README.md)**: QOI images, equal to the reference decoder's output.
- **[`paranoid-dds`](crates/dds/README.md)**: DirectDraw surfaces (DDS): BC1 to BC7 and all plain kinds, in any of the sizes a file has.
- **[`paranoid-exr`](crates/exr/README.md)**: OpenEXR pictures (EXR), as light or as pictures to show.
- **[`paranoid-hdr`](crates/hdr/README.md)**: Radiance pictures (HDR, RGBE), as light or as pictures to show.
- **[`paranoid-psd`](crates/psd/README.md)**: Photoshop's PSD and PSB: the picture of all layers together, in every colour mode and depth.
- **[`paranoid-xcf`](crates/xcf/README.md)**: GIMP's files (XCF): the layers put together as GIMP shows them, with every version, precision and mode.
- **[`paranoid-raw`](crates/raw/README.md)**: Camera raw files' own previews: Canon, Nikon, Sony, Fujifilm, DNG and more.
- **[`paranoid-heif`](crates/heif/README.md)**: what AVIF and HEIC have in common; not for use by itself.

### Writing pictures

- **[`paranoid-topng`](crates/topng/README.md)**: PNG, whole or row by row, of 1 to 16 bits, with palettes, ICC profiles and what HDR needs.
- **[`paranoid-toffv1`](crates/toffv1/README.md)**: FFV1 video, which loses nothing: 8 to 16 bits, grey, YUV and RGB, with and without alpha, on several threads if asked.
- **[`paranoid-tomkv`](crates/tomkv/README.md)**: films in Matroska: pictures, sound and text of any codec, with a list for seeking.
- **[`paranoid-tojpeg`](crates/tojpeg/README.md)**: JPEG, baseline or progressive, with codes made for each picture.
- **[`paranoid-togif`](crates/togif/README.md)**: GIF, still or moving: chooses colours, mixes others of dots, and writes only what changes.

### Drawings and text

- **[`paranoid-svg`](crates/svg/README.md)**: SVG to pixels: shapes, strokes, styles, gradients, clipping
  patterns, masks, filters, markers, embedded images and text, emoji included.
- **[`paranoid-vector`](crates/vector/README.md)**: not a codec either: paths, strokes and dashes to
  antialiased coverage, for the SVG renderer.
- **[`paranoid-font`](crates/font/README.md)**: TrueType and CFF fonts, for the text in drawings: outlines,
  character maps, widths, and shaping of Latin, Arabic and the like, equal to HarfBuzz's.
- **[`paranoid-unicode`](crates/unicode/README.md)**: the order of text of both directions, joining, marks,
  composition.
- **[`paranoid-xml`](crates/xml/README.md)**: not a codec: an XML reader for SVG, XPS, EPUB and whatever else
  a paranoid project reads. Events, namespaces, nothing fetched, no entity expanded unasked.

### Shared

What the others are built on, and Mainsheet's PDF filters.

- **[`paranoid-pixels`](crates/pixels/README.md)**: the raster type the codecs return, and a 2×2 halving and pyramid for
  shrinking rasters (from Cartouche).
- **[`paranoid-inflate`](crates/inflate/README.md)**: inflate (RFC 1951) and zlib (RFC 1950), with bounded output and
  partial results kept; differentially tested and fuzzed against `miniz_oxide` (from Mainsheet).
- **[`paranoid-zip`](crates/zip/README.md)**: zip archives: those that documents are kept in, by strict rules (from Mainsheet), and
  ordinary ones, of which it tells what is odd.
- **[`paranoid-gzip`](crates/gzip/README.md)**: gzip, all members of a file, each held to its checksum.
- **[`paranoid-bzip2`](crates/bzip2/README.md)**, **[`paranoid-lzma`](crates/lzma/README.md)**, **[`paranoid-zstd`](crates/zstd/README.md)**: bzip2, XZ and LZMA, and Zstandard.
- **[`paranoid-ppmd`](crates/ppmd/README.md)**: `PPMd`, as some 7z archives have it.
- **[`paranoid-7z`](crates/7z/README.md)**: 7z archives, and what is odd in them.
- **[`paranoid-rar`](crates/rar/README.md)**: RAR archives of RAR 3 to 6, read only.
- **[`paranoid-tar`](crates/tar/README.md)**: tar archives of all kinds (ustar, pax, GNU), and what is odd in them.
- **[`paranoid-paths`](crates/paths/README.md)**: names of things in archives: where they lead, and when two are one.
- **[`paranoid-deflate`](crates/deflate/README.md)**: the other way round: makes deflate and zlib, in pieces or at once.
- **[`paranoid-brotli`](crates/brotli/README.md)**: Brotli (RFC 7932), with bounded output, metered work and partial
  results kept; compared with `google/brotli` (from Mainsheet).
- **[`paranoid-woff`](crates/woff/README.md)**: WOFF and WOFF2, the packed fonts of the web, back to the fonts they were
  made of; judged by fontTools (from Mainsheet).
- **[`paranoid-lzw`](crates/lzw/README.md)**: LZW in PDF's, TIFF's and GIF's variants (bit order, literal width, early
  change), with bounded output and partial results kept (from Mainsheet, generalised).
- **[`paranoid-ccitt`](crates/ccitt/README.md)**: CCITT fax, Group 3 (one- and two-dimensional) and
  Group 4, as PDF and TIFF carry them, equal to libtiff's output.

Two crates support the gate rather than the consumers:
[the speed harness](crates/bench/README.md) and [the lint canary](crates/lint-canary/README.md).

Every decode's work is charged before it is done, against a caller's allowance (`max_work`, in
units of about a nanosecond), and a test holds every kind of input, hostile included, to about
the same time per unit.

## Status

Pre-release, and in use by the three programs above. What is done, what comes next and why is in [docs/plan.md](docs/plan.md). Not every
crate has had its mutation tests yet: those of video and sound are the newest, and most of them have not.

Some formats are covered by patents, HEVC and H.264 among them, which is for whoever distributes a program to think of: each has a crate
of its own, and `paranoid-film` depends on neither unless it is asked to. The licence below is for the code, and not for patents.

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
