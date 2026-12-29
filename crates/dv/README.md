# paranoid-dv

DV, the video and sound of tapes (SMPTE 314M, and IEC 61834 for what camcorders for the home do otherwise), for files that nobody vouches for. Held to
the Paranoid standard: no dependencies but `paranoid-dct`, no `unsafe` code, no panics.

```rust
let info = info(first_bytes)?;          // how large each frame is, and what the camera wrote of it
let picture = picture(frame)?;          // planes of 8 bits, as they are stored
let sound = sound(frame)?;              // every channel of it, if there is any
```

It has DV and DVCAM of camcorders, DVCPRO, and DVCPRO50, of 25 and of 30 pictures a second.

## Decisions

- **Functions, and no decoder to keep.** *Why:* a frame has always the same size and stands for itself.
- **No limits and no meter.** *Why:* there are five sizes of frames, the largest of 288,000 bytes and 720 by 576 pixels. All frames of a size cost about the
  same, a few milliseconds at the most, so there is nothing to stop either.
- **What the camera wrote is handed on:** time code, and when it was recorded, by its own clock and without a place, as it knew none.
  Years from 70 to 94 are no date: the first camcorders of the kind are of 1995, and `FFmpeg` writes 1970 where it knows none.
- **A block that says it is damaged is shown all the same**, and `Picture::complete` is false. *Why:* a recorder that could not read its tape puts the
  block of the frame before there and says so: that is the best there is.
- **Four codes in the printed standard lack a digit** (table 25 of SMPTE 314M). They are known by the lengths that table 24 tells: with these the codes are
  complete and none begins another, which is checked when this is compiled.
- **Sound of 12 bits is made 16 bits** as the standard says, which is exact. Channels of the two halves of a tape are given side by side.
- **Louder high tones (`is_emphasized`) are told, and not undone.** Tapes for the home say it in another place than SMPTE 314M does; which it is, the frame's head tells.
- **Films call it by many names:** `dvc `, `dvcp`, `dvpp`, `dv5n`, `dv5p` in MP4 and MOV, and `dvsd`, `dv25`, `dv50` and more in AVI. Frames say themselves what
  they are, so all of these can be given to it.
- **Not in it:** DVCPRO HD (SMPTE 370M).

## How it was tested

Against `FFmpeg` 8.0.1 (in the image), on films by its encoder of all five kinds: samples of the picture may differ by a little, as the transform is another
and it rounds elsewhere, and not to one side; both are as near to what was encoded. Sound is the same to the last bit.
