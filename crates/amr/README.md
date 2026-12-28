# paranoid-amr

Sound of mobile telephones (AMR, narrow and wide: 3GPP TS 26.090 and 26.190, the wide one also ITU-T G.722.2), as .amr, 3GP and MP4 files have it,
for files that nobody vouches for. Held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(track.codec)?;    // `samr` (narrow, 8000 a second) or `sawb` (wide, 16000)
let frame = decoder.frame(packet)?;              // one channel, 16 bits; 20 ms for each frame of the packet
```

All modes are there (4.75 to 12.2 kbit/s, and 6.6 to 23.85), the noise for when nobody speaks, and what the standards propose for frames that are
damaged or lost.

## Decisions

- **As the standards say, step by step, on numbers of 16 and 32 bits.** *Why:* they give each step in C, so that there is one right result, and a
  test can ask for it.
- **Judged by 3GPP's own programs, not by a library.** *Why:* FFmpeg's decoders are written with floating point numbers and are only near;
  opencore-amr, which most free programs use, differs from the standard where sound is too loud, and does not do what frames that say "as at the
  beginning" ask for. We measured both kinds of streams.
- **Those programs are not in the build image**, and neither are 3GPP's streams: their licence does not let us pass them on. The tests have the sums
  of sounds of streams that they make themselves by lot, which 3GPP's programs read to the same bits. *Why not a library as well:* a judge that is
  known to be wrong would need a list of exceptions.
- **A frame that is cut, or of a kind that nobody knows, is made from what came before**, as one that was lost on its way; `is_damaged` says so.
  *Why:* that is what the standards made that step for, and a gap would move all that follows.
- **What a sender marks as damaged is read as such**, and `is_damaged` says so. *Why:* its bits may still be of use, and the standard says for which.
- **A packet has at most a minute of sound.** *Why:* a frame that says "nothing" is one byte, and makes 640. There is no meter otherwise: the work is
  the same for each frame.

## After a jump

Begin anywhere (`reset`), `LEAD` frames before what is to be heard: each frame is read by itself, but sound is taken from what came before. Of real speech, after 160 ms the difference from
sound without a jump is mostly 30 dB below it, and it goes on becoming less.

## How it was tested

Against the reference programs of 3GPP TS 26.073 and 26.173, by hand: all 573 narrow and 221 wide streams of TS 26.074 and 26.174 that have a sound to
compare with, and 120 streams by lot (modes that change, noise, frames that are damaged and lost) are the same to the last bit. The tests pin 56 more of
that kind, which `written` in `tests/sound.rs` writes for the same comparison. A fuzz target reads any bytes.
