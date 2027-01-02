# paranoid-codecs: plan

Codecs of pictures, video and sound for the family of viewers (Mainsheet, Cartouche, Capstan), written to the Paranoid standard
(paranoid-typescript and its Rust appendix). Agreed between the Mainsheet and Cartouche sessions
and approved by the owner on 2026-12-20.

## 1. Purpose and consumers

A codec reads hostile bytes. Every crate here is held to the bar Mainsheet holds its document
code to: no `unsafe`, no panics (by lint and by a reviewed inventory of what std can still panic
on, failed allocations included), every length checked, every limit enforced before allocating,
fuzzed, mutation-tested, and checked against an independent reference decoder.

- **Mainsheet** (PDF viewer) uses `paranoid-jpeg` for `DCTDecode` images from milestone M5,
  through its own adapter (PDF's `/Decode`, `/ColorTransform`, truncated streams).
- **Cartouche** (image viewer) uses `paranoid-jpeg` (with `threads`), `paranoid-gif` and
  `paranoid-png`, in a contained helper process. It keeps its own copy of the halving code (§6).

Both consume this repo as a git dependency pinned by commit.

## 2. Stack

- Rust, edition 2024. **rust-version 1.99** (toolchain 1.99.1): the lower of the consumers'
  pins, so every crate builds for both (Cartouche 1.99.1, Mainsheet 1.100.1).
- **No dependencies** in codec crates: their normal dependency tree holds crates of this
  workspace only (tools/check-structure, rule 5). Test-only crates (proptest) and the fuzz crate
  (libfuzzer-sys) are the exceptions, never linked into a consumer. The benchmark harness (§7)
  will add `jpeg-decoder` as a bench-only dependency, outside the codec crates.
- MIT licence.

## 3. Rules

The Paranoid Rust appendix, as Mainsheet applies it (`Cargo.toml` `[workspace.lints]`):
clippy pedantic; `unwrap`, `expect`, `panic`, indexing and slicing, `as` conversions,
arithmetic with side effects, wildcard enum matches denied; exceptions only as
`#[expect(lint, reason = "...")]`. `unsafe_code` is denied with no exception at all. Every
codec crate root starts with the no-panic block (`tools/no-panic-block.rs`). `crates/lint-canary`
proves each configured lint still fires.

`clippy.toml` bans what a codec must not reach for: ambient input and output, randomness
(`HashMap`'s `RandomState`), clocks and threads. A codec is a pure function of the bytes it is
given; its consumers run it in sandboxes where those calls are refused.

**Threads, only when the caller asks (owner, 2026-12-20).** A codec creates no thread unless its
caller enables the `threads` cargo feature (off by default) and calls a `_threads` entry point.
Then only `std::thread::scope`, only in `src/parallel.rs` of `crates/jpeg` and, since 2026-12-24,
`crates/heif` for AVIF and HEIC (frames of a grid, and bands of rows; AVIF's README says how), `crates/xcf` and `crates/av1`
(tiles of a frame, and strips of its filters) (clippy refuses it anywhere else), splitting work that is independent by construction: bands of output rows
(upsampling, colour conversion) and of a progressive image's blocks (inverse DCTs). And a
sequential image's output buffer is cleared on one while its scans are read. A JPEG's entropy
decoding stays on the caller's thread; AV1's tiles are each read whole on one. The output and the reported work must equal the
single-threaded decode's: `tests/threads.rs` checks every kind of image at every scale on one
to five threads, damaged data included, and the gate runs it. The reason for the old blanket
ban, a sandboxed consumer, justifies "never unless asked", not "never": Mainsheet's render
helper may create no thread at all, never enables the feature, and its structure check refuses
it. Measured with four threads (2026-12-20): baseline at half scale 75 → 69 ms (12 MP), full
scale 147 → 119 ms; deferring a sequential image's inverse DCTs as well cost more in memory
traffic than it saved (74 → 89 ms at half scale) and was dropped.

**H.264, only when the caller asks (2026-12-27).** `paranoid-film` reads H.264 in MPEG streams with `paranoid-h264` itself, and has
it only with its `h264` feature, which is off: the patents are for each who distributes a program to think of. A codec whose patents
may still be in force never comes with a crate that is not named after it; `tools/check-structure` looks at each crate's tree.

## 4. Crates

### 4.1 paranoid-pixels

`Raster`: 8-bit samples, 1 to 4 interleaved components, the last optionally alpha, whose length
is always exactly width × height × components. `halve` (a 2×2 box filter, alpha-weighted, odd
edges averaged with themselves) and `Pyramid` (levels made on demand; the smallest that covers a
target), copied from Cartouche (§6).

### 4.1a paranoid-inflate and paranoid-lzw (moved from Mainsheet, 2026-12-20)

The building blocks for PNG, GIF and TIFF here, and Mainsheet's `FlateDecode` and `LZWDecode`
(owner, 2026-12-20: the order that serves both consumers). `inflate`/`zlib`: output capped by
the caller's limit, everything before a break kept, the reason given, memory reserved
fallibly; its work is linear in input and output (a 512-entry fast table, table builds of fixed
cost that allocate nothing). Linear is not enough for a meter, though: a stream of nothing but
empty dynamic-Huffman blocks (about 11 bytes and three table builds each) costs some 50 times
more a byte than an ordinary one, so `inflate_metered`/`zlib_metered` charge every block before
reading it (`DYNAMIC_BLOCK_WORK`, `BLOCK_WORK`) against the caller's allowance, and stop with
`WorkLimit` past it (C5, 2026-12-20; Mainsheet's `FlateDecode` should adopt it).
`paranoid-lzw::decode` with a `Variant`: PDF and TIFF (most significant bit first, 8-bit
literals, early change by parameter) and GIF (least significant bit first, 2 to 8 literal bits,
no early change); a full table stays at 12 bits until cleared. Each table entry knows its length
and first byte and extends an earlier entry, so a code's string is written straight into the
output, back to front along its chain (C5: about twice as fast on long strings as building it
in a scratch buffer and reversing it). Tests: `inflate`'s edge cases and a differential property test
against `miniz_oxide` (test-only); `lzw`'s round trips through a reference encoder in every
variant, the PDF specification's example and a GIF tutorial's frame (independent data for the
GIF variant). Both fuzzed.

`paranoid-brotli` (from Mainsheet, 2026-12-26, for PDF's `/BrotliDecode`) has `inflate`'s interface; its reasons are in
crates/brotli/README.md. Not in it: large windows, and dictionaries of the caller's own (RFC 9841).

### 4.1b paranoid-png (C5, 2026-12-20)

`probe` walks the chunks (CRC-checked): `IHDR` checked against the specification and the
limits, `PLTE`, `tRNS`, ICC (`iCCP`, inflated, at most 16 MiB), EXIF (`eXIf`), XMP (`iTXt`
`XML:com.adobe.xmp`, inflated if compressed), `gAMA`, `sRGB`, `cHRM`, `cICP`, and APNG's
`acTL`/`fcTL`/`fdAT` with their sequence numbers. `decode` gives what libpng gives with
`png_set_expand` and `png_set_strip_16`: palettes to RGB(A), grey below 8 bits scaled to 8,
`tRNS` to alpha, 16-bit samples to their high byte; an index past the palette is opaque black,
as libpng leaves it. `Frames` gives an APNG's frames, each decoded the same way, with offset,
delay, dispose and blend; composing them is the caller's (Cartouche has it). An APNG whose
frame controls are invalid (sequence, bounds, ops, a first frame that is not the canvas) has no
animation: viewers show the default image, as browsers do.

Policies: a header, palette or image-data chunk failing its CRC is used as it stands, `complete`
false (owner, 2026-12-21: parsing an image isn't all-or-nothing). The rest are libpng's: an
ancillary chunk failing its CRC is passed over; an unknown critical chunk is refused by name (as
is Apple's `CgBI`). Data that ends early, or a bad filter type, decodes to where it breaks, zero
beyond, `complete` false; if no row decodes, that is an error. A wrong zlib checksum on whole data
is not damage.

Work is known from the header and chunk lengths, so it is charged before anything is decoded:
chunk bytes walked and CRC-checked, compressed bytes, bytes inflated and unfiltered, samples
and pixels written, a fixed cost per image or frame; the deflate blocks as they are read
(paranoid-inflate's meter). An ancillary chunk is charged for the most it could inflate to
(1032 times its size, capped at 16 MiB) before it is inflated.

Conformance (`tests/conformance.rs`): PngSuite (176 images, committed, free for any use: 162
equal to libpng sample for sample, the 14 broken ones refused by both or reported incomplete
by us) and 1470 PNGs written by the test in every colour type, depth, size (Adam7 passes empty
and not), filter (each alone, and mixed), `tRNS` and chunk split, decoded by libpng through
`tools/reference/png-decode.c` (compiled by the test). The libpng in the image (1.6.57) reads no
APNG, so each APNG frame is checked against libpng's decode of the same data packaged as a PNG
of its own.

### 4.1c paranoid-gif (C5, 2026-12-20)

`probe` walks the blocks: the logical screen, global palette, background index, image count,
first image's rectangle, and the NETSCAPE2.0/ANIMEXTS1.0 loop count. `Frames` decodes each
image with the graphic control before it: palette indices de-interlaced, the palette they use
(local, else global), transparent index, delay, disposal, user input. `Frame::rgba` makes RGBA
(transparent index and undecoded pixels transparent black, an index past the palette opaque
black). Data that ends early, or a code that names nothing, decodes to where it breaks
(`Frame::decoded`); data past the image's pixels is ignored, as giflib does; LZW code sizes
outside 2 to 8 are refused by name. Work: bytes walked and sub-blocks, then each image's data
bytes and pixels and a fixed cost, charged before it is decoded.

Conformance (`tests/conformance.rs`): 336 GIFs written by the test (every LZW code size, sizes
from 1×1 to 300×200, interlaced or not, sub-blocks of 1 to 255 bytes, tables reset when full or
left full at 12 bits, global and local palettes, graphic controls) and two animations, read by
giflib's `DGifSlurp` through `tools/reference/gif-decode.c`: every field and index equal.

### 4.1k paranoid-webp (C10, 2026-12-22)

RFC 9649's container and lossless format and RFC 6386's key frames, written from those texts; the number tables
were taken from them by script. `probe`, `decode` and `Frames`; ICC, EXIF and XMP chunks; animation frames with
place, duration, dispose and blend. A file cut short gives the rows it has. Decisions: crates/webp/README.md.

Conformance: libwebp through `tools/reference/webp.c`: its own 131 test files (fetched by commit into the build
image), 246 pictures its encoder makes in 82 ways, and animations. Every byte of every frame equal.

### 4.1l paranoid-qoi, paranoid-pnm, paranoid-tga, paranoid-bmp and paranoid-ico (C11, 2026-12-23)

The first of Cartouche's small formats. Equal to the format's own decoder (`tools/reference/qoi.c`, its header by
commit in the build image) on pictures of every kind its encoder makes and on bytes at random.

PNM is held to Netpbm, of every kind and depth; TGA to `stb_image` (`tools/reference/stb.c`), and to the specification
where that reads less; BMP to 65 of BMP Suite's files and its pictures of them, its broken files shown as far as
there is anything to show; icons to icoutils' `icotool`. All give what there is of a file cut short. Each crate's
README has its decisions.

### 4.1n paranoid-raw (C13, 2026-12-24)

The pictures cameras put into their raw files beside what the sensor saw, which are JPEGs: by the files' own structure
(TIFF's directories, Fujifilm's header, the boxes of Canon's CR3), or by a search where that gives nothing large. The
sensor's data is not developed. Seven cameras' files are in the build image; 32 were looked at by hand, of which 25 have one.
Decisions: crates/raw/README.md.

### 4.1o paranoid-psd (C13, 2026-12-24)

Photoshop's PSD and PSB: the picture of all layers together that Photoshop puts at the end; layers are not read. Every
colour mode and depth. Held to `stb_image` where that reads the same (red, green and blue); on 2026-12-24 the 679 files of
psd-tools' tests were looked at: all but one damaged one and 20 saved without that picture are shown whole.
Decisions: crates/psd/README.md.

### 4.1p paranoid-xcf (C13, 2026-12-24)

GIMP's XCF, versions 0 to 23. There is no picture of all layers in one, so they are put together: groups, masks, opacity, all
modes, dissolve's noise too. Formulas were found by comparing with GIMP 3.2.2's own pictures: 243 made files, kept in
`tests/gimp.bin` (made by tools/reference/xcf.py), and 30 real ones (KDE's tests, GIMP's own) looked at on 2026-12-24, all
within 1 of 255. Since 2026-12-25 with the `threads` feature, and the profile `probe` gives is that of the picture given.
Decisions and times: crates/xcf/README.md.

### 4.1q paranoid-hdr, and light in paranoid-pixels (C13, 2026-12-24)

Radiance's RGBE and XYZE, all ways round and packings. Held to `stb_image` to the last bit. `paranoid_pixels::{Light, Look,
Shade, Primaries}` are for all formats that hold light: floats, exposure, an optional softening of what is brighter than
half of white (asked for by Cartouche, to compare with a cut at white), other colours brought to sRGB's. Decisions:
crates/hdr/README.md, crates/pixels/README.md.

### 4.1r paranoid-exr (C13, 2026-12-24)

OpenEXR: rows and tiles, parts, every packing but JPEG 2000, sparse colours, other primaries. Held to OpenEXR 3.1 (in the
image, `libopenexr-dev`), which makes the tests' files too. Not read: deep pixels. On 2026-12-24 OpenEXR's example files and
KDE's were gone through: all but the deep ones are as OpenEXR has them. Decisions: crates/exr/README.md.

### 4.1s paranoid-dds (C13, 2026-12-24)

DDS: BC1 to BC7, masks, palettes, whole numbers and floats, in any of the sizes a file has (asked for by Cartouche). Held to
bcdec (in the image at /opt/bcdec) on squares without order. Decisions: crates/dds/README.md.

### 4.1t paranoid-av1 (C14, 2026-12-24)

AV1 frames, for AVIF: pictures, layers and films, to planes as they are stored. Held to dav1d (in the image, `libdav1d-dev`, through
`tools/reference/dav1d.c`) to the last bit, on frames made by `aomenc` and `avifenc` as the tests run. Its tables are made
from the specification's text by `tools/reference/av1-tables.py`. Decisions: crates/av1/README.md.

### 4.1u paranoid-avif (C14, 2026-12-24)

AVIF for Cartouche: items, grids, alpha, cuts and turns, colours to sRGB or as light. Held to libavif 1.3.0 (in the image, `libavif-dev`,
through `tools/reference/avif.c`) on files `avifenc` makes as the tests run. Decisions: crates/avif/README.md. Layered
pictures and films too since the same day.

### 4.1v paranoid-jxl (C14, 2026-12-24)

JPEG XL for Cartouche: all of the format, films one picture at a time. Held to libjxl 0.11.1 (in the image,
`libjxl-dev`, through `tools/reference/jxl.c`) on the conformance suite's files (in the image at /opt/jxl-tests) and on files `cjxl`
makes as the tests run. Its tables are compared with libjxl's source by `tools/reference/jxl-tables.py`, by hand when they change: the
source is not in the image. Decisions: crates/jxl/README.md.

### 4.1w paranoid-hevc (C14, 2026-12-24)

HEVC pictures that are made of no others, for HEIC. Held to libde265 1.0.16 (in the image, `libde265-dev`, through
`tools/reference/hevc.c`) to the last bit, on pictures `x265` makes as the tests run and on streams made by chance from what the
decoder asks for (`crates/hevc/src/made.rs`). Films too since 2026-12-27, for a player: any picture in any order, held to the sums that `x265`
puts in films as the tests run, and by hand to the ITU's streams, which come without a licence to pass them on. Decisions: crates/hevc/README.md.

### 4.1x paranoid-heif (C14, 2026-12-24)

What AVIF and HEIC have in common: boxes, items, grids, alpha, cuts and turns, colours. Taken out of paranoid-avif. Who uses it brings the
decoder of the frames. Decisions: crates/heif/README.md.

### 4.1y paranoid-mpeg2 and paranoid-reel (2026-12-26)

MPEG-1 and MPEG-2 video for a player: any picture of a film in any order. Held to `FFmpeg` 8.0.1 (in the image, `ffmpeg`, as a program) to
the last bit, on films the tests make by lot with every tool of the format, and on some it makes itself. The ISO's test streams were
compared by hand: they come without a licence to pass them on, and are not in the image. What finds the frames a picture needs, and keeps
them, is `paranoid-reel`, for the codecs of films to come. Decisions: crates/mpeg2/README.md, crates/reel/README.md.

Where such films lie in program and transport streams is found by `paranoid-film` (4.1w), which had MP4 and IVF. Such files have no index,
so it reads all of the file once. H.264 and HEVC in them, and alone, came the day after (2026-12-27): the codec itself tells where its
pictures begin. Matroska and WebM too: they say where decoding can begin, so that a player need not wait until all of it was gone
through. What films say about themselves (makers, places, covers, attached files) is one list for all kinds. Decisions: crates/film/README.md.

### 4.1y paranoid-h264 (2026-12-27)

H.264 video for a player: any picture of a film in any order, with all that films use, up to 14 bits a sample. Held to the last bit to
films that its tests draw by lot: twelve of each kind are read by `FFmpeg` 8.0.1 as the tests run, and 58 are kept with the digest of what JM 19.1, the
reference decoder, made of them (`crates/h264/tests/films`; JM is not in the image). The ISO's streams were compared by hand, as they come without a
licence to pass them on. It also tells what hardware has to know to decode a picture itself. Decisions: crates/h264/README.md.

### 4.1y paranoid-vp9 (2026-12-27)

VP9 video for a player, as in WebM and much of the web: any picture of a film in any order, all profiles, 8 to 12 bits. Right to the last bit in all
307 of `libvpx`'s test files that have checksums, by hand; the tests as they run have `libvpx` make films with each of its tools and compare with
`FFmpeg`'s own decoder. Frames whose samples nobody needs are read (what comes after them learns from that) but not made. Decisions:
crates/vp9/README.md.

### 4.1y paranoid-vp6 (C16, 2026-12-31)

VP6 as in Flash and AVI films, built from On2's own description; the owner decided on 2026-12-30 that it may be used. Seven real films of all three versions, one of
them of two fields, are as `FFmpeg` decodes them, but for one fault of its own. Where the description and `FFmpeg` disagree, films decided: a wrong reading drifts, and the
next key frame shows by how much. Decisions: crates/vp6/README.md.

### 4.1y paranoid-vp8 (2026-12-27)

VP8 video for a player, as in the first years of WebM: any picture of a film in any order. Right to the last bit in all 62 of `libvpx`'s test
files that are VP8's, by hand; the tests as they run have `libvpx` make films and compare with `FFmpeg`'s own decoder, and draw frames by lot that say
anything a frame can, which no encoder does, and compare with `libvpx`'s. Decisions: crates/vp8/README.md.

### 4.1y paranoid-theora (2026-12-29)

Theora video for a player, as in Ogg films before WebM: any picture of a film in any order. Right to the last bit on films that `libtheora` makes and
on frames drawn by lot that say anything a frame can, both compared with `FFmpeg`'s own decoder. Decisions: crates/theora/README.md.

### 4.1y paranoid-mpa and paranoid-ac3 (2026-12-26)

The sound of DVDs and broadcasts for a player: MPEG layers I and II, and Dolby Digital with its Enhanced form. Bytes go in as the container
cuts them, frames of samples come out, for all channels as they are stored. Held to `FFmpeg` 8.0.1 on streams that the tests make by lot
with every way of storing sound that it knows; the ISO's streams and real ones were compared by hand, as they come without a licence to pass
them on. Decisions: crates/mpa/README.md, crates/ac3/README.md. Layer III, MP3, came on 2026-12-27, compared in the same two ways.

### 4.1y paranoid-aac (2026-12-27)

The sound of nearly every film in MP4, for a player: LC, Main, LTP and HE-AAC of both kinds, as frames that a film's file has cut or as a
stream (ADTS, LOAS). Held to `FFmpeg` 8.0.1 on streams that the tests make by lot, bits by chance that the decoder's own tables take for codes, so
that a table that is wrong is read otherwise by `FFmpeg`; the ISO's streams were compared by hand, as they come without a licence to pass them on. That
comparison and 3GPP's text found what `FFmpeg` does otherwise. Decisions: crates/aac/README.md.

USAC, the sound of xHE-AAC (C16, 2026-12-30), is in the same crate: waves and speech, as the format's reference decoder (libxaac) has them, and
high sounds made from low ones: copied or stretched, with levels told or foretold; and two sides made of one. A player is told how loud a stream says it is; how to make loud and
quiet more even (DRC) is passed over.

### 4.1y paranoid-opus (2026-12-27)

The sound of WebM and of many films in Matroska and MP4, for a player: packets in, samples out, for up to 255 channels. Written after RFC 6716
and 8251 and libopus 1.5.2, whose numbers its tables are. Held to the libopus of the image's `FFmpeg` on packets by lot and on an encoder's,
and to 1.5.2's own sound around gaps (crates/opus/tests/gaps), where the later version does otherwise; the RFC's twelve streams
were compared by hand, as they are 70 MB. Decisions: crates/opus/README.md.

### 4.1y paranoid-pcm, -flac, -alac and -vorbis (2026-12-27)

The sound of films in MOV and Matroska, of discs, of older WebM, and of music files: packets in, samples out. FLAC after RFC 9639, right to the last bit
in the IETF's test suite (by hand; it is large); ALAC after Apple's own program; Vorbis after its specification. Those two are held to `FFmpeg` and to
`libvorbis` on streams by lot that say anything one can, as no encoder does, which found two differences that no real file showed; PCM and FLAC to
`FFmpeg` on what goes in and comes out. Decisions: crates/pcm/README.md, crates/flac/README.md, crates/alac/README.md, crates/vorbis/README.md.

### 4.1z paranoid-subtitles (2026-12-27)

Subtitles as plain lines, of files (SRT, WebVTT, ASS and SSA) and of films' tracks (those and 3GPP's text). What helps to read is kept (bold, italic,
colour, above or below), all else dropped. Held to `FFmpeg`, which turns a file into each of the others and puts it into films. Decisions:
crates/subtitles/README.md. Those that are pictures came two days later: see below.
### 4.1y paranoid-dts (2026-12-27)

The sound of discs and of films made of them: the core, all that can be added to it (more channels, more bits, twice as many samples a second), and
sound without loss. Whole numbers only, as what is without loss is what the core lacks. The same as `FFmpeg` 8.0.1 to the last bit on streams that the
tests make by lot and on 23 real ones, compared by hand. Four tables that no edition of the specification has were measured out of played
sound. DTS Express too, in stereo where a stream has a mix for that. Decisions: crates/dts/README.md.

### 4.1y paranoid-truehd (2026-12-27)

The sound without loss of Blu-rays (TrueHD) and of DVDs with sound alone (MLP), up to eight channels. No description of what is in its parts is open to
all, so it was written after `FFmpeg`, and is the same as it to the last bit on streams that the tests make by lot and on 4 real ones; the
table of noise was measured. Streams tell a sum of what was recorded, which is handed on. Decisions: crates/truehd/README.md.

### 4.1y paranoid-mpeg4, paranoid-dct, paranoid-adpcm, paranoid-gsm, and AVI (2026-12-27)

Films of the years of DivX and Xvid. MPEG-4 Part 2 of the Simple and Advanced Simple profiles, and H.263 as phones filmed with it; the same as `FFmpeg`
8.0.1 to the last bit on films of its own encoder, of Xvid, and on films that the tests draw by lot, but for what it does not do as the standard says. The
transform it shares with MPEG-2 is a crate of its own. AVI is read by paranoid-film. ADPCM and GSM are the sounds of such films that were not
there yet. Not there: Microsoft's own MPEG-4 (DIV3, MP42), which nobody published. Decisions: the READMEs of these crates.

### 4.1x2 paranoid-mjpeg (2026-12-31)

A thin crate over `paranoid-jpeg`: which JPEGs a sample holds, which lines they are, and what of them is the picture. `paranoid-jpeg` got `planes`, which gives
components as they are stored, and the usual tables of codes for files that have none. `paranoid-film` got `Track::fields`. Decisions are in the
crate's README.

### 4.1x3 paranoid-oldvideo (2026-12-31)

Six codecs in one crate: each is a page or two, and they share what they draw on, palettes and the film (`Run`, on `paranoid-reel`). `paranoid-film` gives for them all
that a film says of its pictures (`strf`, `stsd`), and where the palette changes (`Film::repaints`). Decisions are in the crate's README. Flash Screen Video came later on the same day; it unpacks its squares with paranoid-inflate.

### 4.1x4 paranoid-lossless (2026-12-31)

`HuffYUV` and FFV1 in one crate: both guess each sample from those around it and store what is left, and give planes of one kind. FFV1 is a film (`Run`, on
`paranoid-reel`), as its coder may go on from picture to picture; `HuffYUV` is not. Decisions are in the crate's README.

### 4.1x6 Writing video: paranoid-toffv1 (2027-01-01)

FFV1 version 3, which loses nothing: every picture stands for itself, in slices that are written at the same time and have sums. Read again by paranoid-lossless and by
`FFmpeg` 8.0.1, and about as small as what that writes. Motion JPEG is made by paranoid-tojpeg of planes as they are
(`encode_planes`). paranoid-tomkv puts them in films. Decisions: the README of the crate.

### 4.1x5 Writing files: paranoid-deflate, paranoid-topng, paranoid-tojpeg and paranoid-togif (2026-12-31)

Wanted by the owner: PNG, JPEG and GIF, and later video. Each is a crate of its own, so that programs that only read have no writer in them. PNG came first, with a compressor that
others can use too. What is written is read again by our own decoder and by another program. JPEG came second, baseline and progressive, and GIF third, with its choice of colours. Decisions are in the crates' READMEs.

### 4.1y paranoid-prores and paranoid-dv (2026-12-28)

What cameras record and editors work with, and the tapes of camcorders. In both every picture stands for itself, so there is no `Run`. Both use the finer
transform of paranoid-dct, held to annex A of SMPTE RDD 36. paranoid-film reads `.dv`, and DV that AVI has with its sound inside. Not there: DVCPRO HD,
and ProRes RAW, which is not published. Decisions: the READMEs of these crates.

### 4.1y paranoid-svq3 (2027-01-01)

Sorenson Video 3, for a player: the film trailers of 2001 to 2005, protected ones too. Its tables are those of the public draft that it was made from, and the rest was measured. The
same as `FFmpeg` to the last bit on films drawn by lot and on some 25,000 pictures of real ones, but for a slip of its own. Decisions: crates/svq3/README.md.

### 4.1z paranoid-svq1 (2027-01-01)

Sorenson Video 1, the codec of `QuickTime` films before version 3. The wiki of multimedia.cx describes all of it but its tables, and those are only to be had as `FFmpeg`'s source, which is not read. So they were
measured with `FFmpeg` as a closed box: pictures of 16 by 16 whose bits were chosen, and what came of them. All codes fill what there is exactly, which shows that none is missing. The same as
`FFmpeg` on films drawn by lot and six real ones; where it differs on a seventh, the film shows that it is wrong. Decisions: crates/svq1/README.md.

### 4.1za paranoid-indeo3 (2027-01-01)

Indeo 3, the codec of early films of Windows. Intel's patent and the wiki of multimedia.cx describe it but for its tables, which were measured as those of Sorenson Video 1 were; and a rule came to light that neither
has. Films have a sum over each picture, and ours agrees: a proof that does not rest on another decoder. Decisions: crates/indeo3/README.md.

### 4.1zd paranoid-imc (2027-01-02)

Intel Music Coder and Indeo Audio, the sound of films with Indeo and of others. The wiki of multimedia.cx describes their heads; codes, tables and how bits are shared out were measured, with `FFmpeg` as a closed box,
and hold on 27 films and files: all but one block in 1500 are alike. In one rare case `FFmpeg` is shown to be wrong. Decisions: crates/imc/README.md.

### 4.1zb paranoid-indeo5 (2027-01-01)

Indeo 4 and 5, which came after Indeo 3 in films of Windows. The wiki of multimedia.cx describes its heads; tables, steps and transforms were measured. Films have sums over their bands, and ours agree;
in the two films at hand whose light is in four bands they also show that `FFmpeg` decodes these wrongly, each in another way. Decisions: crates/indeo5/README.md.

### 4.1zc Archives: paranoid-zip, -tar, -gzip, -zstd, -lzma, -bzip2, -ppmd, -7z, -rar, with -paths and -window (2027-01-01)
Zip archives. The strict part is Mainsheet's `mainsheet-zip`, which the owner decided to adapt; `Ordinary` is new and opens the archives that the strict rules refuse, telling what is odd. `paranoid-tar` lists tar archives; `paranoid-paths` judges the names for both. `paranoid-gzip` is the frame that most of them come in.
`paranoid-zstd` is written after RFC 8878, `paranoid-lzma` (XZ, LZMA alone, and the processors' filters) after the specifications in the public domain, `paranoid-bzip2` after Joe Tsai's
description; `paranoid-window` is the output that Zstandard and LZMA copy from. `paranoid-7z` opens 7z archives, also with `paranoid-ppmd` and the deflate with 64 KB that paranoid-inflate has. `paranoid-rar` reads what RAR 3 to 6 make.
Decisions: the README of each crate.

### 4.1y paranoid-apv (2027-01-01)

APV, Samsung's format for films that are to be edited, which its phones record: written after RFC 9924, and the same to the last bit as `FFmpeg` 8.0.1 and the reference decoder on
the 13 streams that come with that. Every picture stands for itself, and tiles are threads' work. paranoid-film names its kinds. Decisions: the README of the crate.

### 4.1y paranoid-cineform (2027-01-01)

CineForm, which GoPro's programs and many editors wrote before VC-5 was made of it: written after SMPTE ST 2073 and GoPro's SDK, and the same as `FFmpeg` 8.0.1 to the
last bit on all films at hand. A wavelet, so every picture stands for itself, but for pairs, of which the first sample has both. paranoid-film names its kinds. Not there:
smaller pictures, for which fewer levels would be enough; VC-5 in MXF; the notes of cameras about their raw pictures.
Decisions: the README of the crate.

### 4.1y paranoid-dnxhd (2027-01-01)

Avid's DNxHD and DNxHR, the other format that editors work with, after SMPTE ST 2019-1:2026. Every picture stands for itself, so there is no `Run`; it has the finer
transform of paranoid-dct. paranoid-film names its kinds in MOV, AVI and Matroska, and reads MXF, the container that Avid's own programs write (SMPTE ST 377-1 and 379-2): of that,
films in several files, uncompressed pictures and JPEG 2000 are not there.
Decisions: the README of the crate.

### 4.1y paranoid-vc1 (2026-12-28)

The films of Windows Media Video 9, and of discs and broadcasts of those years: the simple, main and advanced profiles, whole pictures and fields. The same as
`FFmpeg` 8.0.1 on all public films at hand and on thousands that the tests draw by lot, but for nine things that it does not do as the standard says.
Not there: the "complex" profile. Decisions: the README of the crate. Since 2026-12-31 `paranoid_vc1::older` reads what came before: MS-MPEG4 versions 1 to 3, and WMV 7
and 8, which nobody published; written after a public description and measurements, without the code of others. Of them the "J" pictures of WMV 8 are not there. paranoid-film reads the files they come
in, ASF (`.wmv`, `.wma`).

### 4.1y paranoid-wma (2026-12-28)

The sound of the files of 4.1y paranoid-vc1, versions 1 and 2, which most of them have. Nobody published it; its tables were measured by playing streams made for that,
and three oddities were decided by real files. The same as `FFmpeg` 8.0.1 on what its encoder writes, on streams by lot and on public files. Professional came the same day: up to
eight channels, its seven books measured too, the same as `FFmpeg` on 33 public files and on streams by lot. Then Lossless, bit for bit as `FFmpeg` and, of one song, as the recording it was made from; and `Frame::early`, which says how long before a packet's time its sound is to be heard. And Voice, which is another format: its tables measured as well, the same as `FFmpeg` on streams by lot, and as the sound that `FFmpeg`'s tests are held to on three real files, which `FFmpeg` 8 itself no longer is. Decisions: the README of the crate.

### 4.1y paranoid-wavpack (C16, 2026-12-29)

WavPack for a player, as in music files and Matroska: every sample as it was, whole numbers of 8 to 32 bits, numbers with a point, up to 32 channels,
files with losses, and DSD, of which a filter makes ordinary samples. The same as what `FFmpeg` and the format's own program make of 26 sample files and
of 918 that this program wrote, in every way that it has; short ones of these are the tests. `paranoid-film` reads `.wv` with its tags, and finds a time
without going through all of the file. Decisions: crates/wavpack/README.md.

### 4.1y paranoid-ape (C16, 2026-12-29)

Monkey's Audio, for a player: `.ape` files of versions 3.93 (2001) up to today's, of 8 to 32 bits, with fractions too, and up to 32 channels. Compared with the
format's own program and with `FFmpeg`. A frame is as long as 27 seconds, and is decoded in pieces. Decisions: crates/ape/README.md.

### 4.1y RealMedia: paranoid-realaudio (C15 and C16, 2026-12-29)

`paranoid-film` reads `.rm`, `.rmvb` and `.ra`: pictures that lie in pieces, sound that is woven over many packets, several forms of a track, and the list of where
decoding can begin. `paranoid-realaudio` decodes Cook, the sound of most of them: its numbers are those of ITU-T G.722.1, from which it came, and how it tells two channels
together was measured. It has 28.8 (`RealAudio` 2) too, which is ITU-T G.728 in other frames; and 14.4 (`RealAudio` 1) and
Sipro's sound of speech, all of whose numbers were measured. `paranoid-mpeg4` decodes the pictures of `RealVideo` 1 and 2 (`Run::real`). Decisions: the READMEs of both.

### 4.1y paranoid-atrac (C16, 2026-12-31)

The sound of `MiniDiscs` and of later Walkmans: the first ATRAC, ATRAC3 and `ATRAC3plus`. Nothing is published of any of them, and all their numbers were measured. The same
as `FFmpeg` to 120 dB and more, but for two faults of its version 8.0.1. `paranoid-film` reads Sony's own files, `.aea` and `.oma`, and says of encrypted ones that they are.
Decisions: crates/atrac/README.md.

### 4.1y paranoid-qdm (C16, 2026-12-31)

`QDesign` Music, both formats (`QDM2` and `QDMC`), the sound of many `QuickTime` films around the year 2000. Nothing is published of them, and all their numbers were measured. The same as `FFmpeg` but for the 16 bits of its samples, on packets by
lot and on 19 real films. `paranoid-film` reads films of that time whose index is compressed (`cmov`), too. Decisions: crates/qdm/README.md.

### 4.1y paranoid-shorten (C16, 2026-12-31)

Shorten, for a player: every sample as it was, of 8 or 16 bits and up to 8 channels. A file has no packets and no index, so the decoder reads it in parts, and a
copy of it is a place to go back to; `paranoid-film` tells of the file as one sample. Compared with `FFmpeg` on files by lot. Decisions: crates/shorten/README.md.

### 4.1y paranoid-realvideo (C16, 2026-12-29)

`RealVideo` 3 and 4, for a player: the films of `.rmvb`. Nothing is published of them, and all their numbers were measured. The same as `FFmpeg` to the last bit on films drawn by
lot and on some 40,600 pictures of real ones, but for 100 that it refuses or that are damaged. Decisions: crates/realvideo/README.md.

### 4.1aa Subtitles that are pictures (2026-12-29)

For a player: PGS of discs of high definition, and `VobSub` of DVDs. `paranoid-film` lists them as tracks of text in Matroska, transport streams of discs, program
streams and `.sup` files, each packet with all that is shown at one time; `paranoid_subtitles::pictures` makes numbers and colours of them. An `.idx`
and its `.sub` beside a film are read by `Reader::beside`, which has all at once from the text (2026-12-31). DVB's, which broadcasts have, came last
(2026-12-31), after ETSI EN 300 743. Decisions:
crates/subtitles/README.md and crates/film/README.md.

### 4.1y paranoid-speex (C16, 2026-12-29)

Speex, for a player: narrow, wide and ultra-wide, for one ear or two, with what is made up for missing packets. Follows libspeex with its rounding, and is
the same to the last bit on nearly all streams that were tried, those of its encoder and others by lot. `paranoid-film` reads it in Ogg. Decisions:
crates/speex/README.md.

### 4.1y Flash: paranoid-nellymoser, and more of three others (C15 and C16, 2026-12-29)

`paranoid-film` reads `.flv`, with H.264, AAC and what RTMP was given later as well; `paranoid-mpeg4` decodes Sorenson's H.263 (`Run::flash`), and
`paranoid-adpcm` Flash's differences. Nellymoser's sound has a crate of its own; nobody published it, and its bits are given out as in the program that first
took it apart. On2's VP6 came later (paranoid-vp6). Decisions: the four READMEs.

### 4.1y paranoid-dsd (C16, 2026-12-29)

Sound of one bit a sample, as of SACDs, for a player: `paranoid-film` reads `.dff` and `.dsf`, and `paranoid-dsd` unpacks DST and makes samples of 24 bits,
with the filter that `paranoid-wavpack` had. Compared with `FFmpeg` and with MPEG's own program. Decisions: crates/dsd/README.md.

### 4.1y paranoid-musepack (C16, 2026-12-29)

Musepack, versions 7 and 8, for a player. The same as its own program to 129 dB on all that was tried, of its encoder and by lot. `paranoid-film` reads
`.mpc`, whose frames may begin anywhere in a byte. The filter and the codes are those of `paranoid-mpa`. Decisions: crates/musepack/README.md.

### 4.1y paranoid-tta (C16, 2026-12-29)

TTA, True Audio, for a player, as in `.tta` files and Matroska: every sample as it was, of 8 to 24 bits and up to 8 channels. Compared with `FFmpeg`, both
ways. Files that are kept secret by a password are not read. Decisions: crates/tta/README.md.

### 4.1y paranoid-amr (C16, 2026-12-28)

The sound of films made with phones before AAC, and of recorded speech: AMR, narrow (4.75 to 12.2 kbit/s) and wide (6.6 to 23.85). Bit for bit as the
reference programs of 3GPP TS 26.073 and 26.173 on all their test streams and on streams by lot, with frames that are missing or damaged. paranoid-film
reads it in MP4 and 3GP, and `.amr`. Not there: AMR-WB+, and files of several channels. Decisions: the README of the crate.

### 4.1y paranoid-heic (C14, 2026-12-25)

HEIC for Cartouche: paranoid-heif with paranoid-hevc for its frames. Held to libheif 1.21.2 (in the image, `libheif-examples`) on files its
`heif-enc` makes as the tests run. Films since 2026-12-27. Decisions: crates/heic/README.md.

### 4.1e paranoid-ccitt (C7, 2026-12-21)

Group 3, one- and two-dimensional, and Group 4 fax data to packed rows, 1 for black, for Mainsheet's
`CCITTFaxDecode` first and TIFF later. The crate's README has the parameters and the decisions.
Conformance: libtiff 4.7.0 through `tools/reference/fax.c`, in TIFF's 12 variants and for every
run length, and an encoder of the tests' own for the variants only PDF has. Every row is charged,
since one bit can be a row, and every bit read.

### 4.1f paranoid-tiff (C8, 2026-12-21)

TIFF and BigTIFF for Cartouche, in place of the `tiff` crate, which has `unsafe` code. The first
full-resolution page to 8-bit grey, RGB or CMYK, alpha last; strips and tiles through this workspace's
own decoders. The crate's README has what is read and the decisions. Conformance: libtiff 4.7.0 through
`tools/reference/tiff.c`, which writes the pages and shows them; files libtiff does not write come from
a small writer in the tests.

### 4.1d Work meters (C5)

`tests/meter.rs` in paranoid-png, paranoid-gif, paranoid-jpeg, paranoid-ccitt and paranoid-tiff times every class of input, ordinary and
hostile (large images of each kind, one-byte chunks or sub-blocks, floods of empty deflate
blocks, ancillary chunks, extensions or clear codes, metadata bombs, 20 000 one-pixel frames)
in a release build, and requires the dearest within 16 times the cheapest in nanoseconds per
unit, and none above 4. Measured 2026-12-20: PNG 0.34–1.36 ns/unit, GIF 0.26–1.22. The gate's
"work meters" step runs them.

### 4.2 paranoid-jpeg

- `probe`: the markers up to the first scan. Size, components, sampling, progressive or not,
  the Adobe transform flag, JFIF, raw EXIF (TIFF data), ICC reassembled from its APP2 chunks.
  Refuses arithmetic coding, lossless, hierarchical and 12-bit JPEG by name.
- `decode`: sequential and progressive Huffman JPEG at an explicit `Scale` (1/8, 1/4, 1/2, 1/1),
  output `ceil(side × eighths / 8)`. Sequential blocks go straight through the scaled IDCT into
  their component planes; progressive coefficients are kept until every scan is read.
  `Transform` says whether to convert (none, as the markers say, or forced as PDF's
  `/ColorTransform 1` requires). Truncated data decodes to where it ends, mid-grey beyond,
  damaged data as libjpeg-turbo decodes it (taking hold again at restart markers), and
  says so (`Image::complete`).
- **Output equal to libjpeg-turbo's**, sample for sample: its accurate integer IDCT
  (`jidctint.c`) at full scale, its reduced IDCTs (`jidctred.c`) at 1/2, 1/4, 1/8, its choice of
  each component's IDCT size (chroma kept larger instead of upsampled), its upsampling
  (`jdsample.c`: the fancy h2v1, h1v2, h2v2 filters above 1/8 scale, replication otherwise), and
  its YCbCr conversion tables (`jdcolor.c`). This is our own code computing the same integers;
  the algorithms are the Independent JPEG Group's (THIRD-PARTY-NOTICES.md).

### 4.1g paranoid-xml (C9's first part, 2026-12-22)

An XML reader for SVG and for any other XML a paranoid project reads (the owner, 2026-12-21; Mainsheet's
needs for XPS and EPUB are in its interface). Decisions and their reasons: crates/xml/README.md.
- Events with namespaces resolved, over text; `text` converts UTF-16 and ISO-8859-1.
- Nothing outside the document is read. Its own entities are off by default, capped when on.
- Reference: expat 2.7.4 (`tools/reference/xml.c`), for what is accepted and every event.
- Limits: depth, attributes, namespaces in scope, entities, expansion, work; no recursion but the
  entities', eight deep.

### 4.1h paranoid-vector (C9's second part, 2026-12-22)

Paths, transforms, curves, dashes, strokes and antialiased filling, for paranoid-svg. Decisions and
their reasons: crates/vector/README.md. Coverage is exact signed area a pixel, summed along each row;
tested against points inside or not, and strokes against the distance to the line. Work: points,
lines a row, the pixels each passes, pixels covered.

### 4.1i paranoid-svg (C9's third part, begun 2026-12-22)

SVG to pixels. Decisions and their reasons: crates/svg/README.md. By stages: (1) shapes, fill, stroke,
transforms, `use`, nested drawings, CSS: done; (2) gradients: done; (3) clip paths, masks, blending: done; (4) text,
with fonts handed in: both directions, joining, marks, vertical, variable and coloured fonts: done; (5) filters, patterns, markers,
images the file carries (WebP when it can be read): done.
- Reference: resvg 0.51.0's test suite, 1820 drawings with pictures, fetched by commit into the build image.
  Every drawing is right or listed, with a reason if it is meant to differ.
- Hostile: `use` bombs, loops, nesting, selectors that go back, rules times elements, long lists, layers;
  tests/render.rs and tests/meter.rs.

### 4.1j paranoid-font (for C9's text, 2026-12-22)

Mainsheet's font reader, copied by the owner's decision (docs/provenance.md): TrueType and CFF outlines,
character maps, widths; and, written here, collections, metrics, names, kerning and ligatures, held to
HarfBuzz's output for every pair of letters in nine fonts. Decisions: crates/font/README.md. Fonts are handed in by the caller of
paranoid-svg as bytes; a drawing cannot name a file. Mainsheet may take this one in place of its own.

The nine scripts of India that OpenType has rules of their own for are set as HarfBuzz sets them (`indic.rs`, over a small
matcher of grammars, `syllable.rs`, which the others use): equal for every pair of letters and for strings by chance. So are Khmer, Burmese and, by OpenType's
universal rules, some 50 others (`khmer.rs`, `myanmar.rs`, `universal.rs`).

### 4.1m paranoid-unicode (for C9's text, 2026-12-22)

What setting text needs to know of characters: the bidirectional algorithm, joining, combining classes, scripts,
composition. Tables made by tools/unicode-tables; Unicode's own test. Decisions: crates/unicode/README.md.

## 5. Gate

`./check`, in the pinned Docker image (`./dev`): structure, hidden characters, secrets,
shellcheck, plants still apply, format, clippy, lint canary, cargo-deny over the whole graph,
panic sites (reviewed inventory, `docs/panic-sites.txt`), tests with a per-binary floor, release
build, fuzz crate check. It stamps the tree; `.githooks/pre-push` refuses an unstamped tip.
`.githooks/pre-commit` and `commit-msg` refuse to name a private machine or project, where the owner's tool that knows
them is installed; elsewhere they do nothing.

What takes the time (the tests, the work meters and the speed counts) runs for the crates a change
can affect: those that differ from the nearest commit that passed the gate, and every crate that
depends on one (`tools/scope`; the owner, 2026-12-22). Everything else looks at the whole tree every
time. A file the script does not know affects every crate, and its own step holds it to what the
crates' tests read outside themselves. `./check --full` runs everything for every crate.

`prove-checks` plants one bug per control (tools/plants.sh) and checks that the gate fails at that
step, for that reason. It, `panic-sites` and `rust-checks` are the standard's own tools
(docs/tool-reviews.md).

Conformance runs as a test (`crates/jpeg/tests/conformance.rs`): synthetic images encoded by
`cjpeg` in every configuration that matters (each sampling layout, progressive, restart
intervals, greyscale, stored RGB, optimised tables, tiny and odd sizes) and decoded by `djpeg`
and by us at all four scales must agree in every sample. The reference tools run only on images
the test makes, never on untrusted input.

Fuzzing: `fuzz/` (cargo-fuzz on the pinned nightly), seeds in `fuzz/seeds/<target>`.
Mutation testing: `./dev tools/mutants`.

## 6. Copied code

Code copied from another repository says so in its first line, naming the repository and the
full commit, and is listed in `docs/provenance.md` with what was changed (tools/check-structure,
rule 9).

## 7. Speed (next)

Cartouche's adoption bar: no more instructions than `jpeg-decoder` 0.3.2 (default features off,
`platform_independent` on) on every fixture, baseline and progressive, at the scale Cartouche would choose. The harness will
count instructions with valgrind's callgrind (exact, and available in the container without perf
access), on fixtures made the way Cartouche's M0b ones were (4:2:0, quality 90, plasma plus
noise; the generator refuses anything not 4:2:0), measuring the decode alone at each scale and
one end-to-end fit to 1916×1008. Its baseline is committed, and the gate fails on a regression.
Known headroom (Cartouche's M0b profile of jpeg-decoder): baseline decoding is ~70% Huffman,
progressive ~49% AC refinement; libjpeg-turbo needs 1.5–1.9× fewer instructions.

The comparison is against jpeg-decoder's scalar build, which has no `unsafe` code. Its default
build runs hand-written SSSE3 or NEON SIMD (`unsafe`) for the 8×8 IDCT and colour conversion.
Matching that build would need `unsafe` code here. The owner decided (2026-12-20) not to trade
safety for speed: paranoid-codecs stays free of `unsafe`, and its bar is the like-for-like build.

## 7a. PNG and GIF speed (C6)

Cartouche measured C5 (902dccc) in wall time: PNG about 4 times the png 0.18.1 crate's time,
GIF about 1.4 times gif 0.14.2's. `tools/speed` now counts PNG and GIF rows too, against those
crates as Cartouche calls them, on fixtures their own encoders write (photo-like and
screenshot-like, every colour type, and an animation), and the gate holds ours to the recorded
counts. Step 1 (2026-12-20), all safe Rust, output still exact:
- inflate: eight-byte refills, an inline fast-table step in the block loop, run copies whole
  periods at a time instead of byte by byte, a wider fast table (widths of 9 to 12 bits measured
  within 1%: 10 kept), and table builds that allocate nothing;
- PNG: unfiltering specialised on the pixel's size (a const generic: left and corner pixels in
  registers), CRC-32 sliced by 8;
- LZW and GIF: a literal's byte pushed directly; RGBA through a per-frame table; the indices of
  an image that is not interlaced kept rather than copied.

Wall time after step 1 (best of five, this machine, file read and checksum included on both
sides): PNG 12 MP RGB 356 ms against 206, 4K screenshot 79 against 46, 1080p 65 against 39;
GIF 12 MP 160 against 145, the 60-frame animation 305 against 279. What remains for PNG is
inflate's cost per symbol on literal-heavy data (about 60 instructions a literal; fdeflate, the
png crate's, about half that, decoding two literals per table lookup).

Step 2 (2026-12-20, Cartouche's profile on Pillow-written files; the owner chose the cheap fixes
before any inflate rework):
- a lane-parallel Adler-32;
- a branch-free Paeth predictor;
- `paranoid_inflate::zlib_with`, so PNG reserves its exact size and skips the checksum it would
  ignore;
- a non-interlaced output grown a row at a time.

On zlib-written fixtures (level 6, libpng's filter choice, as Pillow writes them), best of five:
- 1080p photo: 64 → 58 ms (the png crate 37);
- 4K screenshot: 80 → 68 ms (46).

The rest of the gap is inflate's block loop, about twice fdeflate's instructions.

Step 3 (2026-12-20, the owner: "do the decompression-loop work first"): inflate's block loop.
- The output became a buffer grown ahead of a write position.
- Up to three literals are decoded per refill.
- The distance code and extra bits are read inline, and the length and distance tables merged.
- Overlapping runs are copied by slices.
- Tried and measured slower: two-literal entries (fdeflate's), and the loop out of line.

Results, best of five (instructions in docs/speed.txt):
- zlib-written 1080p photo: 58 → 50 ms (png crate 36);
- 4K screenshot: 68 → 64 ms (47);
- 12 MP photo: 352 → 287 ms (about 210).

PNG is now 1.27–1.4 times the crate's instructions on photos.

Step 4 (2026-12-21). Cartouche's idle-machine run (i7-8650U, in-process, median of 9) found
photos at about 2 times the png crate's wall time, more than the instructions said. Timing the
phases in-process here showed:
- inflating was about 90% of our decode;
- a second image-sized buffer cost about 19 ms of 12 MP (allocated, zeroed, faulted in).

Two changes:
- an image whose stored pixels are its output is unfiltered inside the inflated data and moved
  down over the filter bytes, so there is no second buffer;
- short back-references are copied a 64-bit word at a time.

In-process medians of 9, this machine (Xeon E-2186G), ours against the png crate:
- 12 MP RGB: 248 → 202 ms (163);
- 12 MP RGBA: 370 → 282 (223);
- 12 MP grey: 79 → 69 (57);
- zlib-written 1080p: 32 → 29 (23).

Tried and not kept: a 12-bit fast table again, on wall time (no change), and 16-byte words (no
faster than 8).

Step 5 (2026-12-21). Cartouche's run at a1c8257 still had 8-bit photos at about 1.9 times the
crate's time on its laptop, with RGB and grey hit harder than RGBA. Its photos are real ones,
and on a real photo an encoder's adaptive filters choose mostly Paeth, which the synthetic
fixtures do not. On the owner's bacon photo (9 MP), written the same way, unfiltering took about
40 of 130 ms.
- Paeth now uses `stb_image`'s form, with a shorter chain from byte to byte. A test checks all
  2^24 inputs.
- `tools/speed` gained `photo-bacon-rgb` and `photo-bacon-grey`, so the gate holds the case.

Results (in-process medians, this machine, ours against the crate):
- bacon RGB: 130 → 108 ms (81);
- bacon grey: 68 → 48 (39).

Instructions there are 1.17 times the crate's. The rest of the wall-time gap is inflate's
instructions per cycle.

Step 6 (2026-12-21). Cartouche's run at 894e515: RGB 241 → 187 ms and grey 101 → 73, but RGBA
went from 253 to 277, and 16-bit grey stayed at 2.1 times the crate's time. Two new real-photo
rows, an opaque RGBA photo and a 16-bit grey one, reproduced both: `stb_image`'s Paeth on `u8`
state lost at 4-byte pixels, and at 2-byte pixels both forms were slow. Paeth's state is now
`[i16; B]`, as the png crate keeps it. In-process, ours against the crate:
- 16-bit grey: 120 → 70 ms (51);
- RGBA: 157 → 142 (103).
RGB and 8-bit grey are unchanged.

Cartouche's 1080p photo was written by ImageMagick (libpng, zlib level 9) with 1079 of its 1080
rows Avg-filtered. An Avg-only bacon photo (`photo-bacon-rgb-avg`) shows Avg's unfiltering
costing almost nothing next to inflating, so that photo's gap is inflate's. The row stays in
the gate.

Step 7 (2026-12-21, the owner: "let's exhaust the options on the table ... the decompressor
inner loop first"): inflate's block loop rewritten on fdeflate's design, in safe Rust.
- Fast-table entries are 32 bits, holding a literal's byte or a length's or distance's base and
  extra bits.
- A fast loop runs while 8 input bytes and 274 output bytes are left, with a branch-free
  refill, up to four literals per refill, a match decoded in full before it is consumed, and
  copies in 16- or 8-byte chunks.
- Everything else takes the checked step.

In-process, ours against the crate:
- bacon RGB: 108 → 89 ms (91);
- RGBA: 142 → 102 (102);
- grey: 48 → 37 (41);
- grey16: 70 → 47 (52);
- Avg: 100 → 64 (71);
- 4K screenshot: 18 → 15.5 (14.5).

The synthetic noise photos gained less: 12 MP 203 → 188 (172).

Step 8 (2026-12-21):
- `paranoid_inflate::zlib_parts` inflates a stream split into parts without joining them, and
  PNG passes its image-data chunks as they lie. That saves a copy of the compressed data and
  its page faults, about 8,000 more faults than the crate on Cartouche's 24 MP photo.
- The fast loop looks the next code up before its refill, so the refill's load runs beside
  the lookup: synthetic 12 MP 188 → 183 ms, noisy 1080p 27.2 → 26.3.

Cartouche's idle run at b99f768: grey16 and palette at par, grey +13 ms; RGB +56, RGBA +49,
24 MP +109 (its photos are ImageMagick plasma and noise, like the synthetic rows here, where we
trail by 5–10%). The zlib-written bacon photo is at par here (80 against 79 ms), so the
encoder is not the difference; noise is.

Step 9 (2026-12-21):
- 16-bit images without a key are cut to 8 bits in place, so there is no second buffer.
- Sub and Average work out each pixel whole, as the png crate writes them. Average at 2-byte
  pixels was four times slower before.

Synthetic 16-bit grey (every row Average): 165 → 134 ms (crate 113–123). The bacon 16-bit grey
photo: 50 → 47 (50).

## 8. Milestones

| | Milestone | State |
|---|---|---|
| C0 | Repository, gate, `paranoid-pixels`, `paranoid-jpeg` decoding equal to libjpeg-turbo | done (2026-12-20) |
| C1 | Speed harness and gate against jpeg-decoder (§7); Huffman lookahead and AC refinement tuned | done: fewer instructions than jpeg-decoder's scalar build on every fixture and scale (0.24–0.82×, docs/speed.txt) |
| C2 | Mainsheet adopts `paranoid-jpeg` (its M5) | done |
| C3 | Cartouche's adoption decision, on the C1 numbers | done: adopted (owner, 2026-12-20) |
| C4 | `paranoid-inflate` and `paranoid-lzw` from Mainsheet; Mainsheet uses them | done (2026-12-20) |
| C5 | PNG and GIF, equal to libpng and giflib (Cartouche's first) | done (2026-12-20): §4.1b–4.1d |
| C6 | PNG and GIF speed against the png and gif crates Cartouche uses (§7a) | done (2026-12-21): PNG and GIF adopted by Cartouche |
| C7 | CCITT fax, for Mainsheet's `CCITTFaxDecode` first; fax TIFFs later | done (2026-12-21): §4.1e; adopted by Mainsheet |
| C8 | TIFF, in place of the `tiff` crate in Cartouche | done (2026-12-21): §4.1f; adoption is Cartouche's |
| C9 | SVG, with an XML parser for the whole family (owner, 2026-12-21), in this repository | done (2026-12-22): §4.1g–4.1j, 4.1m; adopted by Cartouche. Its gaps are C12 |
| C10 | WebP, in place of `image-webp` in Cartouche | done (2026-12-22): §4.1k; adopted by Cartouche |
| C11 | Cartouche's small formats: QOI, PNM, TGA, BMP, ICO | done (2026-12-23): §4.1l; Cartouche is taking them |
| C12 | What SVG text and paint still lack: the scripts of India and South-East Asia (done 2026-12-23: §4.1j); then gradients round a point in fonts, feature variations, JPEGs in four inks (done 2026-12-23). CFF2 waits: none of 630 fonts looked at has it | done but for CFF2 (owner's order for C12 to C14, 2026-12-23) |
| C13 | Smaller formats: the preview in camera raw files (done 2026-12-24: §4.1n), PSD's merged picture (done: §4.1o), XCF (done: §4.1p), Radiance HDR (done: §4.1q), OpenEXR (done: §4.1r), DDS (done: §4.1s) | done |
| C14 | AVIF (done 2026-12-24: §4.1u), then JPEG XL (done 2026-12-24: §4.1v), then HEIC, each a crate of its own that an app can leave out | after C13. HEVC, inside HEIC, is patented: a crate apart, and last |
| C15 | Films for a player (owner, 2026-12-26): AV1, MP4, MPEG-1 and 2, H.264, HEVC (done 2026-12-27), then MKV, WebM (done) and Ogg with VP9 and VP8 (done), AVI with MPEG-4 part 2, ASF with VC-1 (done), Theora and Flash (done 2026-12-29), and what else files call for. Their sound so far: AAC, layers I to III, AC-3, E-AC-3, Opus, PCM, FLAC, ALAC, Vorbis, DTS with DTS Express, TrueHD, WMA and AMR (done) | under way |
| C16 | Sound that is not in those yet, and files of sound alone (owner, 2026-12-27), in this order. With MKV: PCM of every kind (discs' and A-law and µ-law too), FLAC, ALAC, Vorbis, DTS and TrueHD (MLP). Then files of sound: WAV (RF64, W64), AIFF, CAF, AU, FLAC, Ogg, and MP3, AAC, AC-3 and DTS by themselves (done). With AVI: ADPCM (Microsoft's, IMA's). With ASF: WMA (1, 2, Pro, Lossless, Voice). Then the rarer ones: AMR (phones; done), WavPack, TTA and Monkey's Audio (done), Speex, Flash's (Nellymoser and its ADPCM; done), Musepack, DSD, xHE-AAC, GSM, and RealAudio's | under way; each a crate of its own that an app can leave out |
| C17 | For Mainsheet's EPUB (asked 2026-12-28), done: what `Levels` and `order` of paranoid-unicode cost at worst (`LEVELS_WORK`, `ORDER_WORK`; no text is dearer than others any more); paranoid-svg for a drawing inside a chapter (`Elements`), pictures from the caller (`Pictures`), entities off (`Limits::max_entities`); from Mainsheet: where lines break and names compared without case, WOFF and WOFF2 | after C16, but for what Mainsheet needs sooner |
