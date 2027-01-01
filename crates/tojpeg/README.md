# paranoid-tojpeg

Writes JPEG files (ITU-T T.81), grey or coloured, baseline or progressive. What they are read with is [`paranoid-jpeg`](../jpeg/README.md). No dependencies from
outside, no `unsafe` code.

```rust
use paranoid_tojpeg::{Colours, Facts, Picture, Ways, encode};

let picture = Picture { width, height, channels: 3, samples: &samples };
let ways = Ways { quality: 90, colours: Colours::Full, ..Ways::default() };
let file = encode(&picture, &ways, &Facts { exif, ..Facts::default() })?;
```

`encode_planes` takes light and colours as films have them, and makes a picture of Motion JPEG:

```rust
let planes = Planes { width, height, planes: &[light, blue, red], colours: Colours::HalfAcross, is_full: false };
let sample = encode_planes(&planes, &Ways { is_progressive: false, ..Ways::default() }, &Facts::default())?;
```

## Decisions

- **Motion JPEG is made here, and not in a crate of its own.** *Why:* each of its pictures is a JPEG. Planes are taken as they are, so that nothing is turned into other colours twice.
  Where black is 16 and not 0, a comment says so (`CS=ITU601`), as other programs write and read it.

- **A crate of its own.** *Why:* a program that only reads pictures should have nothing in it that writes them.
- **Quality is what other programs call so:** the standard's own tables (K.1 and K.2), made finer or rougher as libjpeg does. *Why:* people know what 85 looks like. No table has a
  number above 255, which only some readers take. *Why:* it only matters below quality 25, where the picture is better for it.
- **Codes are always made for the picture,** in a second pass over its numbers. *Why:* it makes files some percent smaller, and the numbers are in memory anyway.
- **Progressive unless told otherwise,** in the ten passes that libjpeg's programs have. *Why:* mostly smaller, and something is seen early. Tiny pictures are smaller without.
- **Half the colours unless told otherwise** (4:2:0), as cameras have it. For drawings and text take `Colours::Full`: red letters are blurred else.
- **Samples to waves with fractions of 32 bits.** *Why:* eight are done at once with what every processor has. All machines make the same file, as nothing in it is left to the compiler.
- **Pixels that are not opaque are refused,** rather than put on some colour that nobody asked for.
- **The whole picture at once.** *Why:* codes that fit it, and all passes but one, need all of it. Memory: its samples, and two bytes for each sample that is stored.
- **Not in it:** arithmetic codes, 12 bits, CMYK, pieces that can be begun anew (restart markers), choosing the numbers so that they take fewer bits (as `mozjpeg` does), and turning or
  cutting a file without reading it anew.
- **Tests:** pictures of all sizes in all ways, read again by `paranoid-jpeg` and by libjpeg's `djpeg`, which has nothing to warn of; both kinds of file have to be the same picture, and as
  near to what was given as `cjpeg`'s, with at most 3 in a hundred more bytes. Fuzzed by reading again.

Against libjpeg-turbo's `cjpeg -optimize`, on a photograph of 1600 × 1200 and a drawing of 1280 × 720. How near they come is the PSNR in dB, where more is better:

| | paranoid-tojpeg | cjpeg |
|---|---|---|
| photograph, 85, 4:2:0, baseline | 191,701 bytes, 43.44 | 193,626 bytes, 43.45 |
| photograph, 85, 4:2:0, progressive | 188,560 bytes, 43.44 | 190,246 bytes, 43.45 |
| photograph, 95, 4:4:4, progressive | 473,839 bytes, 47.98 | 481,129 bytes, 47.97 |
| drawing, 85, 4:2:0, progressive | 47,299 bytes, 31.21 | 47,366 bytes, 31.21 |
| drawing, 95, 4:4:4, progressive | 105,727 bytes, 49.30 | 106,047 bytes, 49.32 |

The photograph takes some 0.03 seconds as baseline and 0.08 as progressive; `cjpeg`, which has machine code for it, takes 0.02 and 0.04.
