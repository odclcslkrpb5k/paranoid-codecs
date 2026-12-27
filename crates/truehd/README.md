# paranoid-truehd

Dolby TrueHD, the sound without loss of Blu-rays and of films made of them, and MLP, that of DVDs with sound alone, for streams that nobody vouches
for, held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new()?;
decoder.push(bytes)?;                           // cut anywhere
while let Some(frame) = decoder.frame() {       // its samples, rate, speakers' places, and where in the bytes it began
    play(frame.places, frame.samples);
}
```

One to eight channels, 44,100 to 192,000 samples a second, 16 to 24 bits.

## Decisions

- **All channels are decoded, always.** *Why:* a stream has a part for two speakers and others that make six and eight of them. A player that has
  two speakers mixes what it is given, as with any other sound. The part for two alone would be quicker, and can be asked for when someone needs it.
- **The stream's own check is handed on:** `Frame::was_right`. It tells whether all since the last start was what was recorded, to the
  last bit. *Why:* no other format of a film's sound can say that, and a player can show it. It is no error if it says no: the sound is played.
- **An access unit that is not what it was is silent, and so are those after it until the next start,** which comes every 128 units (about a tenth
  of a second) at the latest. *Why:* each sample is foretold by those before it, so what follows damage can be noise as loud as can be.
- **Which parts are needed is settled at each start, before any of them is decoded.** *Why:* parts can share channels, and the one that is not
  needed would get in the way. `FFmpeg` 8.0.1 settles it with what it knows of the unit before, so that the first unit of a stream whose parts
  overlap in one way is not right there. We differ from it in that.
- **The table of noise was measured, not copied.** *Why:* no description of the format that is open to all has it. A stream that has nothing but
  noise, and begins at another place of the table each time, was played by `FFmpeg`, and the 256 numbers were read out of the sound.
  `noise_is_what_is_played` does that again each time.
- **No text is copied, and none could be cited:** Dolby's open description says how parts are told apart, not what is in them. The code was written
  after reading how `FFmpeg` 8.0.1 decodes (LGPL), in our own words and structure.
- **There are no limits to set.** *Why:* an access unit has at most 8 KB and 160 samples of 8 channels, and there is never more than one at a time.
- **Not in it:** the fourth part of a stream (Dolby Atmos: where in the room sounds are). The channels that it is laid over are heard, whole.
  Its format is not open. Channels of MLP that have another rate than the first two are refused; no decoder we know has them.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), to the last bit, on 150 streams that the tests make by lot, which say anything that one can, as no
  encoder does: every way of storing numbers, up to 6 steps of putting channels together, both kinds of noise, 1 to 4 parts that share channels or
  do not.
- **What `FFmpeg`'s encoder was given comes back,** of both formats, and each check in its streams says so too.
- **On 4 real streams** (from `FFmpeg`'s own tests; 2026-12-27; not part of the tests, as they come without a licence to pass them on), one with Atmos:
  all are the same to the last bit, and each of the 1122 checks in them agrees.
- **Not against another decoder:** streams that are damaged. The fuzz target reads them.
