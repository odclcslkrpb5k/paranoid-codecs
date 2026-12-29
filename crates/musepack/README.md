# paranoid-musepack

Musepack (`.mpc`), versions 7 and 8, for one ear or two, for files that nobody vouches for. Held to the Paranoid standard: no `unsafe` code, no panics, and
nothing but `paranoid-mpa` to depend on, whose filter and codes it shares.

```rust
let mut decoder = Decoder::new(track.setup(*b"priv")?)?;    // as paranoid-film gives it
decoder.begin(until_the_next_packet);                       // how many samples this packet has
while let Some(frame) = decoder.next(packet) {              // 1152 of each channel at a time
    play(decoder.info().rate, decoder.info().channels, frame.samples);
}
```

All of both versions is there: noise where only its loudness is told, channels as sum and difference, all rates, and packets of up to 16,384 frames.

## Decisions

- **A frame at a time, and not a packet.** *Why:* a packet of version 8 may have 19 million samples and say so in a few bytes. The decoder never needs more
  room than for one frame, and a player can stop after any.
- **The noise is the same as in Musepack's own program,** from the start of a file. *Why:* then whole files can be compared, noise and all.
- **As that program does it, also where its table has a gap.** Of the ways to take 16 of 32 things its table lacks one number, and its encoder has the same
  table: with the number that belongs there, files that it wrote would be read wrongly.
- **`FFmpeg` is no judge of version 8.** *Why:* of files made by lot it hears another sound than Musepack's own program in some, down to nothing in
  common. Of version 7 both hear the same, and the tests ask it there. For version 8 they have the sum of what we heard when it was the same as in that program.
- **Numbers with a point, and no limit at 1.** *Why:* the format has none; a player that makes it softer loses nothing.
- **What cannot be read is silent or fades out, as long as it would have been,** and `is_damaged` says so. *Why:* all that follows would be too early otherwise.
- **Older versions than 7 are refused,** those before 2001. None was found to try.

## After a jump

Begin with `land`, `LEAD_SEVEN` or `LEAD_EIGHT` packets before what is to be heard. Version 7 tells how loud a band is as a difference from the frame
before, so a band is silent until its level is told by itself, and that takes up to 32 frames, 0.8 seconds. Packets of version 8 need nothing of the ones
before them but the end of their sound. Noise is another noise then, as loud as it was.

## How it was tested

With Musepack's own program (r475): ten files of its encoder, of five qualities, four rates and for one ear, two of `FFmpeg`'s test suite, of versions 7
and 8, and 20 made by lot of all that a file can say. All agree to 129 dB or more, which is the rounding of numbers with a point. The tests make such
files by lot, land in them, cut them off and begin anew. A fuzz target reads any bytes.
