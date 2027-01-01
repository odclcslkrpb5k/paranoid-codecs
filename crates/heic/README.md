# paranoid-heic

HEIC pictures, as phones make them, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of
its own. It charges all work before doing it. It depends on `paranoid-hevc`, which reads the frames, and `paranoid-heif`, which reads
the boxes and makes the picture, both of this workspace.

```rust
use paranoid_heic::{Frames, Limits, Way, decode, decode_light, decode_metered, metadata, probe, profile};

let info = probe(&bytes, Limits::default())?;          // size as shown, depth, grey, alpha, colours, whether it is HDR
let image = decode(&bytes, Limits::default())?;        // image.raster: grey or RGB, straight alpha last; image.missing
let icc = profile(&bytes, Limits::default())?;         // if there is one, decode gives colours as they are stored
let notes = metadata(&bytes, Limits::default())?;      // Exif and XMP, as they are stored
let image = decode_metered(&bytes, Way::Stored, Limits::default(), &mut work)?;   // never made sRGB
let (light, missing) =  decode_light(&bytes, Limits::default())?;                 // as floats: 1 is the white of a page
let mut film = Frames::new(&bytes, Way::default(), Limits::default())?;           // film.next_frame()?: image and milliseconds
```

With the `threads` feature, `decode_metered_threads` is `decode_metered` on as many threads as are asked for, and so is `Frames::on_threads`.

It reads frames and grids of them, with alpha; 8 to 12 bits; every layout of colours. It cuts, turns and mirrors a picture as the
file says, so an Exif orientation is not to be applied again.

HEVC is covered by patents in many countries, and this crate's licence gives no right to any of them. No other crate here depends on
this one: a program that is not to have HEVC in it leaves it out, and still has AVIF.

## Decisions

- **Colours, HDR, alpha, grids, damage, `missing` and threads** are as in `paranoid-avif`, whose README says how: it is the same code.
- **Exif and XMP are given as they are stored** (`metadata`), from where Exif's TIFF header begins. They are of the picture shown if the file says so, or says
  nothing. *Why:* `paranoid-utils` keeps them in the files it makes. What Exif says of turns is not applied: the file says that by itself.
- **Not used:** gain maps (what a phone's HDR is made of: the picture without it is shown, as it is on screens that have no more light),
  depth, thumbnails and sound.
- **Films: `Frames`,** one picture at a time, as in `paranoid-avif`. They come in the order in which they are shown, which is not that in which they are
  stored: the file's tables say it, so that no more has to be read than what a picture needs. Pictures that the film says are not to be
  shown are left out, and those before the first that are made of what is not there. Checked against `heif-dec` on films `heif-enc`
  makes as the tests run, of pictures that are made of those before them, of those after them too, and of none.
- **Pictures made of others:** one as it is (`iden`), to be cut and turned again, and some laid over each other (`iovl`), with the alpha
  each has, on the colour the file says, which may be none. Each is given its colours, cut and turned first, so that it does not matter
  how its colours are stored. Three may be made of each other. Pictures whose colours mean something else than those of the first
  are laid there as they are, and `missing.left_out` says so. A grid of such pictures is refused. If the main picture is of a
  kind that is not known, the first frame of the file is shown, and `missing.left_out` says so.
- **These checked against** libheif 1.21.2 (2026-12-26): three files of other libraries' tests, three of Nokia's, and six more of those with
  such a picture made the main one. All are within 3, but at the edges of each frame with fewer colours, where libheif is wrong. In two
  things it differs: of a picture that begins before the first column and row of the whole it shows another part (C019; ours is the
  frame's own samples), and it takes alpha of some levels only (16 to 235) as if it were of all, so that nothing is ever all there.
- **Settings are read from what is said of a frame (`hvcC`) and from the frame itself,** whichever kind of item it is said to be.
- **Colours with more or fewer bits than light** are brought to as many before they are mixed.
- **Checked against** libheif 1.21.2 (`tests/conformance.rs`): within 1 of 255, or 2 where it rounds twice. At the outermost samples of pictures
  with fewer colours both ways it is wrong by up to 69, measured against the original; ours is held to that there. On 2026-12-25 also on
  the 63 files of Nokia's HEIF conformance suite: of the 50 that open 47 are within 2 inside the edges, two libheif refuses and of one it shows another
  item; 11 are films, one is made of other frames, and one has no HEVC picture.
- **Photos of phones and cameras** (2026-12-25, files of public test collections, not in this repository): iPhone 7 Plus to 13 Pro Max, Samsung,
  Nokia, Canon and Sony, up to 200 megapixels. All are within 2 of libheif inside the edges, but for those of a Sony A7 IV.
- **Colours said of a grid's frames only** are not used: what the frames themselves say is. Files of a Sony A7 IV say of them that samples are
  of some levels only, where they are of all. libheif goes by that, and is 18 from the small JPEG the camera put in one of them, and ours 4 (means of 255).
