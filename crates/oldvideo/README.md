# paranoid-oldvideo

Six codecs of the first films on home computers, for untrusted files, held to the Paranoid standard: Cinepak, Microsoft Video 1, Microsoft RLE, and `QuickTime`'s
Animation, Video ("road pizza") and Graphics. The crate has no `unsafe` code and no panic sites of its own. It charges all work before doing it. Its only
dependency is `paranoid-reel` from this workspace.

A film, any picture of it in any order:

```rust
use paranoid_oldvideo::{Limits, Run, Setup};

let setup = Setup::of_windows(strf)?;                    // AVI; `Setup::of_quicktime(stsd, form)` for MOV
let mut run = Run::new(Limits::default(), &setup)?;
let said = run.push(sample(0))?;                         // for each: reads it, and draws nothing
let picture = run.picture(which, |i| sample(i), &stop)?; // any of them; `stop` may be set by another thread
```

Pictures are red, green, blue and how opaque each pixel is, a byte each. With `paranoid-film`, what `Setup` reads is `Track::setup(*b"strf")` or
`Track::setup(*b"stsd")`. Where an AVI film changes its palette (`Film::repaints`), or a MOV film goes to another description (`Sample::form`), the new colours are
given with `Run::set_palette` before the next sample.

| | bits of a pixel | names |
|---|---|---|
| Cinepak | 24, and 8 with a palette or of grey | `cvid` |
| Microsoft Video 1 | 8, 16 | `CRAM`, `MSVC`, `WHAM` |
| Microsoft RLE | 4, 8 | compression 1 and 2 of BMP |
| Animation | 1, 2, 4, 8, 16, 24, 32 | `rle ` |
| Video | 16 | `rpza` |
| Graphics | 8 | `smc ` |

## Decisions

- **Written after public descriptions:** "Cinepak (CVID) stream format for AVI and QT" (Dr. Tim Ferguson, 2001), and those of Mike Melanson and Roberto Togni for the
  others. `FFmpeg`'s decoders were read for how they behave where those are silent, and nothing was copied.
- **Whether a film can be entered at a sample is found out,** not taken from the file: files say so of samples that need the ones before, or say it of none. `push`
  reads each sample to its end with nothing to draw on, and counts whether every pixel would be drawn. Cinepak must also use no entry of a book that the sample did
  not set. That takes a fifth of the time of drawing it, or less for most.
- **Pictures are kept as they are stored,** with numbers of colours where there is a palette. So the palette may change without a new picture, as in such films it does.
- **How opaque pixels are** is given as Animation of 32 bits stores it. All others are opaque. Whether it is to be used the codec does not say.
- **Damage:** what comes before it is drawn, and the rest is as in the picture before. `Said::sound` and `Picture::complete` are false from there up to the next
  sample that needs nothing before it. An empty sample is the same picture again.
- **Cinepak:** a strip whose top is 0 begins where the one above it ends, as Ferguson's text says of the later ones. At most 32 strips are read (programs for it make 3). A
  picture that is not a multiple of 4 wide or high is drawn in whole squares, and cut.
- **Video 1** leaves what is over at the right and lower edge black where sides are no multiples of 4. No film at hand has that.
- **RLE** of a size that is just that of a picture that is not packed is one: some films have such ones among the others.
- **Not done:** RLE of 16, 24 and 32 bits, of which no film was found.
- **No threads:** the slowest of 48 films, 720 by 480 pixels of 32 bits, takes 3 milliseconds a picture.
- **Limits:** a side of 2^14, 200 MP for all that is held at once, and work. A picture needs one before it, so two at a time.
- **Checked against** `FFmpeg` 8.0.1 with 48 real films, the first 100 pictures of each: all the same to the last bit (2026-12-31), but for
  - a film of Animation whose palette changes, where `FFmpeg` gives all pictures the last palette;
  - a pixel in a film of RLE whose number is past the palette's end: here black, there transparent;
  - a film of Cinepak that is damaged, whose samples end too early: `FFmpeg` leaves such pictures out, and here they are drawn as far as they go;
  - the last picture of a film that is cut off in its midst.
