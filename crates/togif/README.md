# paranoid-togif

Writes GIF files (`GIF89a`), still or moving. What they are read with is [`paranoid-gif`](../gif/README.md). No dependencies, no `unsafe` code.

```rust
use paranoid_togif::{Picture, Ways, Writer, encode};

// A picture.
let picture = Picture { width, height, channels: 4, samples: &samples };
let file = encode(&picture, Ways::default())?;

// A film that goes round for ever, 25 pictures a second.
let mut writer = Writer::new(width, height, Some(0), Ways::default())?;
for samples in film {
    writer.picture(&Picture { width, height, channels: 3, samples }, 4, &mut file)?;
}
writer.finish(&mut file)?;
```

## Decisions

- **A crate of its own.** *Why:* a program that only reads pictures should have nothing in it that writes them.
- **Up to 256 colours are kept as they are.** Only if there are more in what is new of a picture are some chosen: the colours are parted again and again where that helps most, and each of the chosen ones is then moved to
  the middle of those that are nearest to it, four times.
- **Each picture has its own colours,** unless it has the same as the first. *Why:* films change, and 768 bytes are little beside a picture.
- **What lies between is mixed of dots** (Floyd and Steinberg), unless told otherwise. *Why:* slopes have steps without them.
- **Only the box that is new is written, and what did not change in it is clear.** It is compared by what was given, and not by the colours that were chosen. *Why:* what stands still does not flicker, and files are smaller.
- **A picture is written when the next one is known.** *Why:* GIF says with each picture what is done away after it, which is needed if the next one is clear where this one was not. It is written whole then. The same picture
  again only makes the last one's time longer.
- **Less than half opaque is clear.** GIF has nothing between.
- **Not in it:** colours of the whole film for all pictures, showing the lines in another order (interlacing), text, and making it smaller by changing pixels a little (as `gifsicle`'s `--lossy` does).
- **Tests:** films made by lot, with pictures that change in places, grow and lose pixels, read again by `paranoid-gif` and by `FFmpeg`; codes of each length and full tables; and how near slopes come. Fuzzed by reading again.

Against `FFmpeg` 8.0.1 (`palettegen` and `paletteuse` with colours for each picture, and the same kind of dots). How near they come is the PSNR in dB, where more is better: of each pixel, and from afar, where 4 by 4
pixels are taken together:

| | paranoid-togif | `FFmpeg` |
|---|---|---|
| photograph, 1600 × 1200 | 1,255,987 bytes, 36.1 and 47.3 | 1,162,215 bytes, 38.2 and 42.2 |
| drawn film, 30 pictures of 320 × 240 | 215,037 bytes, 47.5 and 61.5 | 280,239 bytes, 43.7 and 53.5 |
| film of a photograph, 20 pictures of 400 × 300 | 1,942,146 bytes, 37.7 and 49.4 | 1,948,677 bytes, 38.5 and 44.5 |
