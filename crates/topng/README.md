# paranoid-topng

Writes PNG files (the W3C's third edition of 2025), whole or row by row, of 1 to 16 bits. What they are read with is [`paranoid-png`](../png/README.md). No
dependencies from outside, no `unsafe` code.

```rust
use paranoid_topng::{Effort, Facts, Form, Picture, Pixels, Samples, Writer, encode};

// A whole picture, in the smallest form that has all of it.
let picture = Picture { width, height, channels: 4, samples: Samples::Eight(&samples) };
let file = encode(&picture, &Facts::default(), Effort::Normal)?;

// A picture of a film, row by row, with 16 bits, and what its colours are: BT.2020 with PQ.
let form = Form { width, height, pixels: Pixels::Rgb, depth: 16 };
let facts = Facts { cicp: Some([9, 16, 0, 1]), ..Facts::default() };
let mut writer = Writer::new(&form, &facts, Effort::Fast, &mut file)?;
for row in rows {
    writer.row(Samples::Sixteen(row), &mut file)?;
}
writer.finish(&mut file)?;
```

`file` can be emptied into a real one after any row. `Facts` also has ICC profiles, sRGB, gamma, chromaticities, the screen that colours were made on and how bright they are
(`mDCV`, `cLLI`), density, EXIF and XMP.

## Decisions

- **A crate of its own.** *Why:* a program that only reads pictures should have nothing in it that writes them.
- **`encode` chooses the form, and loses nothing.** 16 bits that say no more than 8, opacity where all is opaque, and colours that are all grey are left out, and up to 256
  colours are a palette, of as few bits as they need. Colours of pixels that cannot be seen are kept too. *Why:* it makes drawings much smaller, and nobody can forget it.
- **With an ICC profile colours stay colours and grey stays grey.** *Why:* a profile is for one of them, and the standard forbids it for the other.
- **`Writer` writes the form that it is told,** and refuses what it cannot tell: samples of too many bits, and numbers without a colour. *Why:* cutting them off would be a
  picture that is not what was given.
- **Each row is told in the way whose bytes are nearest to 0,** as the standard advises (12.7), and as they are if they are numbers of colours or have fewer than 8 bits. With `Effort::Fast` one of
  the five ways, the average, is not tried.
- **Of a profile and sRGB only the profile is written.** *Why:* the standard allows one of them. All others can be there together: readers take the first that they know.
- **XMP is not made smaller.** *Why:* programs look for it in files without reading PNG.
- **No limits of its own.** *Why:* what is written was the caller's already. Work and memory follow from it: `Writer` keeps seven rows at the most and some 400 KiB, and can be left after any row.
- **Not in it:** animations (APNG), interlacing, text other than XMP, and fewer colours than there are.
- **Tests:** random pictures of few colours and many, read again by `paranoid-png` and by `FFmpeg`, which also has nothing to say against any; every form row by row; what is told of them and its
  order; what is refused. Fuzzed by reading again.

A photograph of 1600 × 1200 takes 2,093,521, 1,975,647 and 1,917,427 bytes with the three efforts, in 0.11, 0.43 and 2.2 seconds; `FFmpeg`'s with its best settings is
1,920,616. A drawing of 1280 × 720 takes 92,065, 91,822 and 90,556, and 90,965. (Measured while the computer did other work.)
